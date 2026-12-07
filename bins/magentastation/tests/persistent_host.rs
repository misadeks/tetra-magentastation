use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tetra_station::{StationDocument, Store, TargetProfile, import_legacy};
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

struct Fixture {
    child: Child,
    directory: PathBuf,
    port: u16,
    document: StationDocument,
    token: String,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

impl Fixture {
    fn start(initialized: bool) -> Self {
        Self::start_options(initialized, false, 3000)
    }

    fn start_options(initialized: bool, tls: bool, init_timeout_ms: u64) -> Self {
        Self::start_configured(initialized, tls, init_timeout_ms, true, |_| {})
    }

    fn start_configured(initialized: bool, tls: bool, init_timeout_ms: u64, device: bool, edit: impl FnOnce(&mut StationDocument)) -> Self {
        Self::start_prepared(initialized, tls, init_timeout_ms, device, edit, |_| {})
    }

    fn start_prepared(
        initialized: bool,
        tls: bool,
        init_timeout_ms: u64,
        device: bool,
        edit: impl FnOnce(&mut StationDocument),
        prepare: impl FnOnce(&Path),
    ) -> Self {
        let directory = std::env::temp_dir().join(format!("magentastation-host-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        fs::create_dir(directory.join("backups")).unwrap();
        let mut document = import_legacy(
            r#"
config_version = "0.7"
stack_mode = "Ms"
[phy_io]
backend = "None"
[duplex_table]
overrides = [[7, 9400000]]
[net_info]
mcc = 901
mnc = 9999
[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []
[[contact]]
name = "Original"
issi = 1000002
"#,
        )
        .unwrap()
        .document;
        edit(&mut document);
        if initialized {
            drop(
                Store::initialize(
                    &directory.join("station.sqlite"),
                    &directory.join("station.binding"),
                    &document,
                    &TargetProfile::default(),
                )
                .unwrap(),
            );
        }
        let token = format!("offline-test-{}", uuid::Uuid::new_v4());
        fs::write(directory.join("token"), &token).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let tls_section = if tls {
            let rcgen::CertifiedKey { cert, key_pair } =
                rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()]).unwrap();
            fs::write(directory.join("certificate.pem"), cert.pem()).unwrap();
            fs::write(directory.join("private-key.pem"), key_pair.serialize_pem()).unwrap();
            "[management.tls]\ncertificate_file = \"certificate.pem\"\nprivate_key_file = \"private-key.pem\"\n"
        } else {
            ""
        };
        let scheme = if tls { "https" } else { "http" };
        let device_section = if device { "[device]\nbackend = \"None\"" } else { "" };
        fs::write(
            directory.join("config.toml"),
            format!(
                r#"
schema_version = 1
{device_section}
[storage]
database = "station.sqlite"
binding = "station.binding"
[management]
bind = "127.0.0.1"
port = {port}
editor_enabled = true
served_authorities = ["127.0.0.1:{port}"]
allowed_origins = ["{scheme}://127.0.0.1:{port}"]
token_file = "token"
{tls_section}
[recovery]
backup_directory = "backups"
[supervisor]
max_fault_restarts = 2
restart_delay_ms = 25
init_timeout_ms = {init_timeout_ms}
"#
            ),
        )
        .unwrap();
        prepare(&directory);
        let child = Command::new(env!("CARGO_BIN_EXE_magentastation"))
            .arg(directory.join("config.toml"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut fixture = Self {
            child,
            directory,
            port,
            document,
            token,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            assert!(fixture.child.try_wait().unwrap().is_none(), "host exited before management bind");
            assert!(Instant::now() < deadline, "host listener did not start");
            thread::sleep(Duration::from_millis(10));
        }
        fixture
    }
    fn connect(&self, roles: &[&str]) -> Client {
        Client::connect(self.port, roles, &self.token)
    }
    fn restart_host(&mut self) {
        self.stop_host();
        self.child = Command::new(env!("CARGO_BIN_EXE_magentastation"))
            .arg(self.directory.join("config.toml"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "restarted host exited before management bind"
            );
            assert!(Instant::now() < deadline, "restarted host listener did not start");
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn stop_host(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().unwrap();
            self.child.wait().unwrap();
        }
    }
    fn http(&self, path: &str, authority: &str, origin: Option<&str>) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n").unwrap();
        if let Some(origin) = origin {
            write!(stream, "Origin: {origin}\r\n").unwrap();
        }
        write!(stream, "\r\n").unwrap();
        let mut result = String::new();
        stream.read_to_string(&mut result).unwrap();
        result
    }
}

struct Client {
    socket: WebSocket<TcpStream>,
    session: String,
    id: u32,
    welcome: Value,
}
impl Client {
    fn connect(port: u16, roles: &[&str], token: &str) -> Self {
        Self::connect_hello(port, json!({"type":"hello","version":1,"token":token,"roles":roles}))
    }
    fn connect_hello(port: u16, hello: Value) -> Self {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut request = format!("ws://127.0.0.1:{port}/ms").into_client_request().unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", "magentastation-host-v1".parse().unwrap());
        request
            .headers_mut()
            .insert("origin", format!("http://127.0.0.1:{port}").parse().unwrap());
        let (mut socket, _) = tungstenite::client(request, stream).unwrap();
        socket.send(Message::Text(hello.to_string())).unwrap();
        let welcome = Self::read(&mut socket);
        assert_eq!(welcome["type"], "welcome");
        let session = welcome["session"].as_str().unwrap().to_owned();
        assert_eq!(Self::read(&mut socket)["type"], "snapshot");
        Self {
            socket,
            session,
            id: 0,
            welcome,
        }
    }
    fn read<S: Read + Write>(socket: &mut WebSocket<S>) -> Value {
        loop {
            match socket.read().unwrap() {
                Message::Text(text) => return serde_json::from_str(&text).unwrap(),
                Message::Ping(_) | Message::Pong(_) => socket.flush().unwrap(),
                other => panic!("unexpected frame {other:?}"),
            }
        }
    }
    fn call(&mut self, op: &str, args: Value) -> Value {
        self.id += 1;
        let id = self.id.to_string();
        self.socket
            .send(Message::Text(
                json!({"type":"request","session":self.session,"id":id,"op":op,"args":args}).to_string(),
            ))
            .unwrap();
        loop {
            let frame = Self::read(&mut self.socket);
            if frame["type"] == "response" && frame["id"] == id {
                return frame;
            }
        }
    }
    fn ok(&mut self, op: &str, args: Value) -> Value {
        let response = self.call(op, args);
        assert!(response.get("error").is_none(), "{op}: {response}");
        response["result"].clone()
    }
    fn ready(&mut self) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = self.ok("host.status", json!({}));
            if status["engine"]["state"] == "ready" {
                return status;
            }
            assert!(Instant::now() < deadline, "engine did not initialize: {status}");
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn stopped(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.ok("host.status", json!({}))["engine"]["state"] != "stopped" {
            assert!(Instant::now() < deadline, "engine did not stop");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn radio_authentication_keys_are_host_only_and_bad_provisioning_keeps_management_available() {
    for (length, binding) in [
        (Some(16), 1000001),
        (Some(15), 1000001),
        (Some(17), 1000001),
        (None, 1000001),
        (Some(16), 1000002),
    ] {
        let fixture = Fixture::start_prepared(
            true,
            false,
            3000,
            true,
            |_| {},
            |directory| {
                if let Some(length) = length {
                    fs::write(directory.join("radio-auth.key"), vec![0x35; length]).unwrap();
                }
                let path = directory.join("config.toml");
                let mut config = fs::read_to_string(&path).unwrap();
                config.push_str(&format!(
                    "\n[radio_authentication]\nkey_file=\"radio-auth.key\"\nissi={binding}\nmcc=901\nmnc=9999\n"
                ));
                fs::write(path, config).unwrap();
            },
        );
        let mut client = fixture.connect(&["management"]);
        if length == Some(16) && binding == 1000001 {
            client.ready();
        } else {
            let deadline = Instant::now() + Duration::from_secs(10);
            while client.ok("host.status", json!({}))["engine"]["state"] != "fault" {
                assert!(Instant::now() < deadline, "invalid authentication configuration did not fault");
                thread::sleep(Duration::from_millis(20));
            }
        }
        let saved = client.ok("config.read", json!({}));
        assert!(!saved.to_string().contains("radio-auth.key"));
        assert!(!saved["document"].to_string().contains("radio_authentication"));
        assert_eq!(client.ok("host.status", json!({}))["storage"]["state"], "ready");
    }
}

fn prepare_radio_key(directory: &Path, insecure: bool, initialize: bool) {
    if initialize {
        tetra_station::radio_key::initialize_disabled(&directory.join("radio-auth.key")).unwrap();
    }
    let path = directory.join("config.toml");
    let mut config = fs::read_to_string(&path).unwrap();
    config.push_str(&format!(
        "\n[radio_authentication]\nkey_file=\"radio-auth.key\"\nissi=1000001\nmcc=901\nmnc=9999\nallow_insecure_provisioning={insecure}\n"
    ));
    fs::write(path, config).unwrap();
}

#[test]
fn key_provisioning_blocks_http_by_default_and_requires_explicit_private_link_acknowledgement() {
    for insecure in [false, true] {
        let fixture = Fixture::start_prepared(
            true,
            false,
            3000,
            true,
            |_| {},
            |directory| prepare_radio_key(directory, insecure, true),
        );
        let mut client = fixture.connect(&["management"]);
        client.ready();
        let status = client.ok("radio.key.status", json!({}));
        assert_eq!(status["commissioning_allowed"], insecure);
        assert!(!status.to_string().contains("radio-auth.key"));
        let args = json!({"scope":status["scope"],"operation_id":uuid::Uuid::new_v4(),"key":"0123456789abcdef0123456789abcdef"});
        let rejected = client.call("radio.key.import", args.clone());
        assert_eq!(
            rejected["error"]["code"],
            if insecure { "confirmation_required" } else { "forbidden" }
        );
        let mut controller = fixture.connect(&["controller"]);
        assert_eq!(controller.call("radio.key.status", json!({}))["error"]["code"], "forbidden");
        client.ok("engine.stop", json!({"allow_disruption":false}));
        client.stopped();
        if insecure {
            let mut acknowledged = args.clone();
            acknowledged["acknowledge_insecure_provisioning"] = json!(true);
            let saved = client.ok("radio.key.import", acknowledged);
            assert!(saved["saved"].as_bool().unwrap());
            assert!(!saved.to_string().contains("0123456789abcdef"));
            assert_eq!(saved["metadata"]["enabled"], false);
        }
        assert_eq!(client.ok("host.status", json!({}))["storage"]["state"], "ready");
        assert!(
            !client
                .ok("maintenance.export", json!({"format":"station_json"}))
                .to_string()
                .contains("0123456789abcdef")
        );
    }
}

#[test]
fn disabled_key_preparation_is_explicit_offline_and_never_overwrites_existing_storage() {
    let mut fixture = Fixture::start_prepared(
        true,
        false,
        3000,
        true,
        |_| {},
        |directory| prepare_radio_key(directory, false, false),
    );
    let initialize = || {
        Command::new(env!("CARGO_BIN_EXE_magentastation"))
            .args(["--initialize-radio-key-store"])
            .arg(fixture.directory.join("config.toml"))
            .output()
            .unwrap()
    };
    let rejected = initialize();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("stop the host"));
    assert!(!fixture.directory.join("radio-auth.key").exists());
    fixture.stop_host();
    let prepared = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--initialize-radio-key-store")
        .arg(fixture.directory.join("config.toml"))
        .output()
        .unwrap();
    assert!(prepared.status.success(), "{}", String::from_utf8_lossy(&prepared.stderr));
    let metadata: Value = serde_json::from_slice(&prepared.stdout).unwrap();
    assert_eq!(metadata["configured"], false);
    assert_eq!(metadata["enabled"], false);
    let original = fs::read(fixture.directory.join("radio-auth.key")).unwrap();
    let repeat = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--initialize-radio-key-store")
        .arg(fixture.directory.join("config.toml"))
        .output()
        .unwrap();
    assert!(!repeat.status.success());
    assert_eq!(fs::read(fixture.directory.join("radio-auth.key")).unwrap(), original);
    fixture.restart_host();
    fixture.connect(&["management"]).ready();
}

#[test]
fn explicit_unauthenticated_access_keeps_roles_leases_and_header_checks() {
    let fixture = Fixture::start_prepared(
        true,
        false,
        3000,
        true,
        |_| {},
        |directory| {
            let path = directory.join("config.toml");
            let config = fs::read_to_string(&path).unwrap();
            fs::write(path, config.replace("token_file = \"token\"", "allow_unauthenticated = true")).unwrap();
        },
    );
    let authority = format!("127.0.0.1:{}", fixture.port);
    let response = fixture.http("/health", &authority, None);
    let health: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(health["authentication_required"], false);
    assert!(fixture.http("/health", "wrong.invalid", None).starts_with("HTTP/1.1 403"));
    assert!(
        fixture
            .http("/health", &authority, Some("http://wrong.invalid"))
            .starts_with("HTTP/1.1 403")
    );
    let mut editor = Client::connect_hello(fixture.port, json!({"type":"hello","version":1,"roles":["management"]}));
    editor.ready();
    editor.ok("config.read", json!({}));
    assert_eq!(editor.call("radio.acquire", json!({}))["error"]["code"], "forbidden");
    let mut controller = Client::connect_hello(
        fixture.port,
        json!({"type":"hello","version":1,"token":null,"roles":["controller"]}),
    );
    controller.ok("radio.acquire", json!({}));
    assert_eq!(controller.call("config.read", json!({}))["error"]["code"], "forbidden");
    let mut second = Client::connect_hello(fixture.port, json!({"type":"hello","version":1,"roles":["controller"]}));
    assert_eq!(second.call("radio.acquire", json!({}))["error"]["code"], "busy");
}

#[test]
fn documented_host_handshake_and_command_examples_work_with_the_real_server() {
    let fixture = Fixture::start(true);
    fixture.connect(&["management"]).ready();
    let document = include_str!("../../../docs/MMI_PROTOCOL.md").replace("\r\n", "\n");
    let example = |name| -> Value {
        let marker = format!("<!-- host:{name} -->");
        let block = document
            .split_once(&marker)
            .unwrap()
            .1
            .trim_start()
            .strip_prefix("```json\n")
            .unwrap()
            .split_once("\n```")
            .unwrap()
            .0;
        serde_json::from_str(block).unwrap()
    };
    let stream = TcpStream::connect(("127.0.0.1", fixture.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut request = format!("ws://127.0.0.1:{}/ms", fixture.port).into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", "magentastation-host-v1".parse().unwrap());
    let (mut socket, _) = tungstenite::client(request, stream).unwrap();
    let mut hello = example("hello");
    hello["token"] = json!(fixture.token);
    socket.send(Message::Text(hello.to_string())).unwrap();
    let welcome = Client::read(&mut socket);
    let documented = example("welcome");
    assert_eq!(
        welcome.as_object().unwrap().keys().collect::<Vec<_>>(),
        documented.as_object().unwrap().keys().collect::<Vec<_>>()
    );
    for (field, expected) in documented["capabilities"].as_object().unwrap() {
        assert_eq!(&welcome["capabilities"][field], expected, "capability {field}");
    }
    let snapshot = Client::read(&mut socket);
    assert_eq!(snapshot["type"], "snapshot");
    assert_eq!(snapshot["sequence"], 0);
    let mut read = example("status");
    read["session"] = welcome["session"].clone();
    socket.send(Message::Text(read.to_string())).unwrap();
    loop {
        let frame = Client::read(&mut socket);
        if frame["type"] == "response" && frame["id"] == read["id"] {
            assert!(frame.get("error").is_none(), "{frame}");
            assert_eq!(frame["result"]["engine"]["state"], "ready");
            break;
        }
    }
    let mut command = example("command");
    command["session"] = welcome["session"].clone();
    command["args"]["lease"] = welcome["controller"]["lease"].clone();
    command["args"]["engine_generation"] = welcome["controller"]["engine_generation"].clone();
    socket.send(Message::Text(command.to_string())).unwrap();
    let mut command_id = None;
    let mut outcome = None;
    loop {
        let frame = Client::read(&mut socket);
        if frame["type"] == "response" && frame["id"] == command["id"] {
            assert!(frame.get("error").is_none(), "{frame}");
            assert_eq!(frame["result"]["state"], "queued");
            command_id = Some(frame["result"]["command_id"].clone());
        } else if frame["event"] == "radio.response" {
            outcome = Some(frame["payload"].clone());
        }
        if let Some(outcome) = &outcome
            && command_id.as_ref() == Some(&outcome["command_id"])
        {
            assert_eq!(outcome["lease"], welcome["controller"]["lease"]);
            let _: tetra_entities::net_control::ControlResponse = serde_json::from_value(outcome["payload"].clone()).unwrap();
            break;
        }
    }
}

#[test]
fn missing_host_hardware_keeps_drafts_and_history_available_but_blocks_save_and_radio() {
    let fixture = Fixture::start_configured(true, false, 3000, false, |_| {});
    let mut editor = fixture.connect(&["management"]);
    let bootstrap = editor.ok("host.bootstrap", json!({}));
    let asset = fixture.http("/contacts.js", &format!("127.0.0.1:{}", fixture.port), None);
    assert!(asset.starts_with("HTTP/1.1 200"));
    assert!(asset.ends_with(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/contacts.js"))));
    assert_eq!(bootstrap["hardware"]["configured"], false);
    assert!(bootstrap["hardware"]["device"].is_null());
    let configuration = editor.ok("config.read", json!({}));
    assert_eq!(configuration["document"]["schema_version"], 2);
    assert!(configuration["document"].get("device").is_none());
    let status = editor.ok("host.status", json!({}));
    assert_eq!(status["hardware"], bootstrap["hardware"]);
    assert_eq!(status["engine"]["generation"], 0);
    assert!(status["engine"]["active"].is_null() && status["engine"]["applying"].is_null());
    assert_eq!(editor.call("engine.start", json!({}))["error"]["code"], "engine_unavailable");
    let validation = editor.ok("config.validate", json!({"document":configuration["document"]}));
    assert_eq!(validation["valid"], false);
    assert_eq!(validation["errors"][0]["path"], "$host.device");
    assert!(validation["restart_required"].is_null());
    editor.ok("history.sync", json!({}));
    let stage = editor.call(
        "config.stage",
        json!({"document":configuration["document"],"base_revision":configuration["revision"]}),
    );
    assert_eq!(stage["error"]["code"], "validation_failed");
}

#[test]
fn explicit_v1_imports_preserve_real_subscriber_and_never_adopt_imported_hardware() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    let before = editor.ok("config.read", json!({}));
    let hardware = editor.ok("host.bootstrap", json!({}))["hardware"].clone();
    let mut old = before["document"].clone();
    old["schema_version"] = json!(1);
    old["device"] = json!({"backend":"None","soapysdr":null});
    old["codeplug"]["startup"].as_object_mut().unwrap().remove("choice");
    old["codeplug"]["duplex"] = json!({"7":9_400_000});
    old["codeplug"]["contacts"] = json!([{
        "id":"imported-contact","name":"Imported dispatch","order":0,"callsign":null,
        "target":{"kind":"issi","issi":1000002}
    }]);
    for network in old["codeplug"]["networks"].as_array_mut().unwrap() {
        network.as_object_mut().unwrap().remove("duplex");
    }
    assert_eq!(
        editor.call(
            "maintenance.import",
            json!({
                "format":"station_json","document":old,"base_revision":before["revision"]
            })
        )["error"]["code"],
        "invalid_request"
    );
    let full = editor.ok(
        "maintenance.import",
        json!({
            "format":"station_v1_json","document":old,"base_revision":before["revision"]
        }),
    );
    assert_eq!(full["document"]["schema_version"], 2);
    assert!(full["document"].get("device").is_none());
    assert_eq!(full["host_device"]["backend"], "None");
    assert_eq!(full["contacts"][0]["id"], "imported-contact");
    assert!(full["document"]["codeplug"].get("contacts").is_none());
    assert!(!full["import_warnings"].as_array().unwrap().is_empty());
    let portable = editor.ok(
        "maintenance.import",
        json!({
            "format":"codeplug_v1_json","document":{"schema_version":1,"codeplug":old["codeplug"]},
            "base_revision":before["revision"]
        }),
    );
    assert!(portable["host_device"].is_null());
    assert_eq!(portable["contacts"][0]["id"], "imported-contact");
    assert_eq!(portable["document"]["subscriber"], before["document"]["subscriber"]);
    assert_eq!(portable["document"]["codeplug"]["networks"][0]["duplex"]["7"], 9_400_000);
    assert_eq!(editor.ok("host.bootstrap", json!({}))["hardware"], hardware);
    assert_eq!(editor.ok("config.read", json!({}))["revision"], before["revision"]);
    assert!(editor.ok("contacts.list", json!({}))["contacts"].as_array().unwrap().is_empty());
    let export = editor.ok("maintenance.export", json!({"format":"codeplug_json"}));
    assert_eq!(export["document"]["schema_version"], 2);
    assert!(export["document"].get("subscriber").is_none());
    assert_eq!(
        editor.call("maintenance.export", json!({"format":"legacy_toml"}))["error"]["code"],
        "invalid_request"
    );
}

#[test]
fn offline_migration_preserves_station_data_and_public_json_from_supported_old_schemas() {
    for source_version in [1, 2] {
        let mut fixture = Fixture::start_prepared(
            false,
            false,
            3000,
            true,
            |_| {},
            |directory| seed_old_store(directory, source_version),
        );
        let binding = fs::read(fixture.directory.join("station.binding")).unwrap();
        let mut editor = fixture.connect(&["management"]);
        let refused = editor.call("config.read", json!({}));
        assert_eq!(refused["error"]["code"], "store_unavailable");
        assert!(refused["error"]["message"].as_str().unwrap().contains(&source_version.to_string()));
        let blocked = editor.ok("host.status", json!({}));
        assert!(blocked["storage"]["reason"].as_str().unwrap().contains(&source_version.to_string()));
        assert_eq!(blocked["engine"]["generation"], 0);
        assert!(blocked["engine"]["active"].is_null());
        assert_eq!(
            editor.call("store.initialize", json!({"document":fixture.document}))["error"]["code"],
            "resync_required",
            "an older database is not permission to initialize over it"
        );
        drop(editor);
        fixture.stop_host();
        let migration = Command::new(env!("CARGO_BIN_EXE_magentastation"))
            .arg("--migrate-store")
            .arg(fixture.directory.join("config.toml"))
            .output()
            .unwrap();
        assert!(migration.status.success(), "{}", String::from_utf8_lossy(&migration.stderr));
        assert_eq!(fs::read(fixture.directory.join("station.binding")).unwrap(), binding);
        let receipt_paths = fs::read_dir(&fixture.directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().ends_with(".backup.receipt.json"))
            .collect::<Vec<_>>();
        assert_eq!(receipt_paths.len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&receipt_paths[0]).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let receipt: Value = serde_json::from_slice(&fs::read(&receipt_paths[0]).unwrap()).unwrap();
        assert_eq!(receipt["schema_version"], 4);
        assert!(!receipt["warnings"].as_array().unwrap().is_empty());
        let backup =
            rusqlite::Connection::open_with_flags(receipt["backup"].as_str().unwrap(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(
            backup.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(),
            source_version
        );
        assert_eq!(
            backup
                .query_row("SELECT body FROM address_book WHERE id='old-contact'", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            old_contact().to_string()
        );
        drop(backup);
        let repeated = Command::new(env!("CARGO_BIN_EXE_magentastation"))
            .arg("--migrate-store")
            .arg(fixture.directory.join("config.toml"))
            .output()
            .unwrap();
        assert!(!repeated.status.success(), "a current store must not be migrated again");
        assert_eq!(
            fs::read_dir(&fixture.directory)
                .unwrap()
                .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().ends_with(".backup"))
                .count(),
            1
        );
        fixture.restart_host();
        let mut editor = fixture.connect(&["management"]);
        let ready = editor.ready();
        assert_eq!(ready["capabilities"]["document_schema"], 2);
        let saved = editor.ok("config.read", json!({}));
        assert_eq!(saved["revision"]["revision_id"], "old-saved");
        assert_eq!(saved["boot_selected"]["revision_id"], "old-boot");
        assert_eq!(saved["active"]["revision"]["revision_id"], "old-boot");
        assert_eq!(saved["document"]["codeplug"]["networks"][0]["name"], "Saved before migration");
        assert_eq!(editor.ok("contacts.get", json!({"id":"old-contact"}))["contact"], old_contact());
        assert_eq!(
            editor.ok("history.get", json!({"entity":"message","id":"old-message"}))["body"],
            old_message()
        );
        let operator = editor.ok("operator.read", json!({}));
        assert!(operator["state"]["selected_talkgroup"].is_null());
        assert_eq!(operator["state"]["selected_contact"], "old-contact");
        assert_eq!(operator["state"]["enabled_scanlists"], json!(["operations-scan"]));
        let mut edited = saved["document"].clone();
        edited["codeplug"]["networks"][0]["name"] = json!("Saved after migration");
        let stage = editor.ok("config.stage", json!({"document":edited,"base_revision":saved["revision"]}));
        let committed = editor.ok(
            "config.commit",
            json!({"stage_id":stage["stage_id"],"expected_revision":saved["revision"]}),
        );
        assert_ne!(committed["revision"], saved["revision"]);
        assert_eq!(
            editor.ok("config.apply", json!({"revision":committed["revision"]}))["state"],
            "active"
        );
        assert_eq!(
            editor.ok("host.status", json!({}))["engine"]["generation"],
            ready["engine"]["generation"]
        );
        assert_eq!(
            editor.call(
                "config.stage",
                json!({"document":saved["document"],"base_revision":saved["revision"]})
            )["error"]["code"],
            "conflict"
        );
        drop(editor);
        fixture.stop_host();
        let config_path = fixture.directory.join("config.toml");
        let mut config = tetra_station::bootstrap::HostConfig::load(&config_path).unwrap();
        config.radio_limits = Some(TargetProfile {
            min_frequency_hz: 430_000_000,
            max_frequency_hz: 439_000_000,
            ..Default::default()
        });
        fs::write(&config_path, toml::to_string(&config).unwrap()).unwrap();
        fixture.restart_host();
        let mut editor = fixture.connect(&["management"]);
        let preserved = editor.ok("config.read", json!({}));
        assert_eq!(preserved["revision"], committed["revision"]);
        assert_eq!(
            editor.ok("config.validate", json!({"document":preserved["document"]}))["valid"],
            false
        );
        assert_eq!(
            editor.call("config.apply", json!({"revision":preserved["revision"]}))["error"]["code"],
            "validation_failed"
        );
        let inhibited = editor.ok("host.status", json!({}));
        assert_eq!(inhibited["engine"]["generation"], 0);
        assert!(inhibited["engine"]["active"].is_null());
    }
}

fn old_contact() -> Value {
    json!({"id":"old-contact","name":"Kept from the address book","callsign":"DISP","target":{"kind":"issi","issi":1000002}})
}

fn old_message() -> Value {
    json!({
        "kind":"sds_tl","peer":1000002,"destination":1000001,"group":false,
        "mcc":901,"mnc":9999,"pid":130,"sds_reference":7,"report_status":null,
        "payload":[65],"bit_length":8,
        "observed":{"boot_id":"old-host","monotonic_ms":17,"utc_ms":null,"clock_quality":"unknown"}
    })
}

fn seed_old_store(directory: &Path, version: i64) {
    let database = rusqlite::Connection::open(directory.join("station.sqlite")).unwrap();
    database
        .execute_batch(include_str!("../../../crates/tetra-station/tests/fixtures/published_v2.sql"))
        .unwrap();
    let mut document: StationDocument = serde_json::from_str(include_str!("../../../example_config/codeplug.json")).unwrap();
    document.codeplug.startup.choice = serde_json::from_value(json!({
        "mode":"last_valid","fallback":{"talkgroup":"dispatch","folder":"operations","scanlist":"operations-scan"}
    }))
    .unwrap();
    let target = serde_json::to_string(&TargetProfile::default()).unwrap();
    database
        .execute("INSERT INTO identity VALUES(1,'old-store','old-epoch',0,'old-submissions')", [])
        .unwrap();
    database
        .execute(
            "INSERT INTO revisions VALUES('old-boot',1,NULL,2,?,?)",
            rusqlite::params![serde_json::to_string(&document).unwrap(), target],
        )
        .unwrap();
    document.codeplug.networks[0].name = Some("Saved before migration".into());
    database
        .execute(
            "INSERT INTO revisions VALUES('old-saved',2,'old-boot',2,?,?)",
            rusqlite::params![serde_json::to_string(&document).unwrap(), target],
        )
        .unwrap();
    database
        .execute("INSERT INTO station_head VALUES(1,'old-saved','old-boot','old-boot')", [])
        .unwrap();
    database
        .execute("INSERT INTO address_book VALUES('old-contact',7,?,0)", [old_contact().to_string()])
        .unwrap();
    database
        .execute("INSERT INTO journal VALUES(7,'contact','old-contact',7,'upsert')", [])
        .unwrap();
    database
        .execute(
            "INSERT INTO operator_state VALUES(1,4,?)",
            [json!({
                "selected_talkgroup":null,"selected_contact":"old-contact","selected_folder":"operations",
                "enabled_scanlists":["operations-scan"],"manual_talkgroups":[],"selection_mode":"automatic"
            })
            .to_string()],
        )
        .unwrap();
    database
        .execute("INSERT INTO journal VALUES(8,'operator','operator',4,'upsert')", [])
        .unwrap();
    database
        .execute(
            "INSERT INTO messages VALUES(1,'old-message',2,'incoming',?,1,0)",
            [old_message().to_string()],
        )
        .unwrap();
    database
        .execute("INSERT INTO journal VALUES(9,'message','old-message',2,'upsert')", [])
        .unwrap();
    if version == 1 {
        database
            .execute(
                "UPDATE operator_state SET body=json_set(body,'$.resume_on_cold_boot',json('true'))",
                [],
            )
            .unwrap();
        database.pragma_update(None, "foreign_keys", false).unwrap();
        database
            .execute_batch(include_str!("../../../crates/tetra-station/tests/fixtures/relational_v1.sql"))
            .unwrap();
    }
    fs::write(
        directory.join("station.binding"),
        json!({"store_id":"old-store","recovery_epoch":"old-epoch","state":"ready"}).to_string(),
    )
    .unwrap();
}

#[test]
fn unsupported_database_schema_keeps_management_available_without_replacing_data() {
    let mut original = Vec::new();
    let mut fixture = Fixture::start_prepared(
        true,
        false,
        3000,
        true,
        |_| {},
        |directory| {
            let database = rusqlite::Connection::open(directory.join("station.sqlite")).unwrap();
            database.pragma_update(None, "user_version", 999).unwrap();
            drop(database);
            original = fs::read(directory.join("station.sqlite")).unwrap();
        },
    );
    let mut editor = fixture.connect(&["management"]);
    let refused = editor.call("config.read", json!({}));
    assert_eq!(refused["error"]["code"], "store_unavailable");
    assert!(refused["error"]["message"].as_str().unwrap().contains("999"));
    let status = editor.ok("host.status", json!({}));
    assert_eq!(status["storage"]["state"], "unavailable");
    assert!(status["storage"]["reason"].as_str().unwrap().contains("999"));
    assert_eq!(status["engine"]["generation"], 0);
    assert!(status["engine"]["active"].is_null());
    editor.ok("host.bootstrap", json!({}));
    assert_eq!(
        editor.call("store.initialize", json!({"document":fixture.document}))["error"]["code"],
        "resync_required",
        "an unsupported database is not permission to initialize over it"
    );
    drop(editor);
    fixture.stop_host();
    assert_eq!(fs::read(fixture.directory.join("station.sqlite")).unwrap(), original);
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--migrate-store")
        .arg(fixture.directory.join("config.toml"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("999"));
    assert_eq!(fs::read(fixture.directory.join("station.sqlite")).unwrap(), original);
    assert!(
        !fs::read_dir(&fixture.directory)
            .unwrap()
            .any(|entry| entry.unwrap().file_name().to_string_lossy().contains(".backup"))
    );
}

#[test]
fn offline_migration_refuses_a_live_host_without_stopping_management() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--migrate-store")
        .arg(fixture.directory.join("config.toml"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("listener is live"));
    editor.ok("config.read", json!({}));
    assert!(
        !fs::read_dir(&fixture.directory)
            .unwrap()
            .any(|entry| entry.unwrap().file_name().to_string_lossy().contains(".backup"))
    );
}

#[test]
fn startup_home_live_intent_metadata_and_cold_last_use_their_own_policies() {
    let mut fixture = Fixture::start_configured(true, false, 3000, true, |document| {
        let cp = &mut document.codeplug;
        cp.folders = serde_json::from_value(json!([{"id":"folder","name":"Folder","order":0}])).unwrap();
        cp.talkgroups = serde_json::from_value(json!([
            {"id":"a","name":"A","order":0,"gssi":101,"folder":"folder","class_of_usage_hint":null},
            {"id":"b","name":"B","order":1,"gssi":102,"folder":"folder","class_of_usage_hint":null},
            {"id":"c","name":"C","order":2,"gssi":103,"folder":"folder","class_of_usage_hint":null}
        ]))
        .unwrap();
        cp.scanlists = serde_json::from_value(json!([
            {"id":"listen-a","name":"Listen A","order":0,"talkgroups":["a"]},
            {"id":"listen-b","name":"Listen B","order":1,"talkgroups":["b"]}
        ]))
        .unwrap();
        cp.startup.choice = serde_json::from_value(json!({
            "mode":"programmed","home":{"talkgroup":"a","folder":"folder","scanlist":"listen-a"}
        }))
        .unwrap();
    });
    let mut editor = fixture.connect(&["management"]);
    let initial = editor.ready();
    let first = editor.ok("operator.read", json!({}));
    assert_eq!(first["state"]["selected_talkgroup"], "a");
    assert_eq!(first["state"]["manual_talkgroups"], json!(["a"]));
    assert_eq!(first["state"]["enabled_scanlists"], json!(["listen-a"]));
    let live_state = json!({
        "selected_talkgroup":"b","selected_contact":null,"selected_folder":"folder",
        "enabled_scanlists":["listen-b"],"manual_talkgroups":[],"selection_mode":"automatic"
    });
    let admitted = editor.ok("operator.update", json!({"expected_version":first["version"],"state":live_state}));
    assert_eq!(admitted["radio_admission"]["state"], "accepted");
    assert_eq!(admitted["radio_admission"]["network_affiliation_confirmed"], false);
    let before = editor.ok("config.read", json!({}));
    let mut edited = before["document"].clone();
    edited["codeplug"]["networks"][0]["name"] = json!("Metadata after live selection");
    edited["codeplug"]["startup"]["choice"] = json!({
        "mode":"programmed","home":{"talkgroup":"c","folder":"folder","scanlist":null}
    });
    let stage = editor.ok("config.stage", json!({"document":edited,"base_revision":before["revision"]}));
    assert_eq!(stage["restart_required"], false);
    let saved = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":before["revision"]}),
    );
    assert_eq!(editor.ok("config.apply", json!({"revision":saved["revision"]}))["state"], "active");
    let metadata = editor.ok("host.status", json!({}));
    assert_eq!(metadata["engine"]["generation"], initial["engine"]["generation"]);
    assert_eq!(metadata["engine"]["process_id"], initial["engine"]["process_id"]);
    assert_eq!(metadata["engine"]["active"]["engine_loaded_revision"], before["revision"]);
    assert_eq!(editor.ok("operator.read", json!({}))["state"], live_state);
    editor.ok("engine.stop", json!({}));
    let deadline = Instant::now() + Duration::from_secs(8);
    while editor.ok("host.status", json!({}))["engine"]["state"] != "stopped" {
        assert!(Instant::now() < deadline, "engine stop deadline");
        thread::sleep(Duration::from_millis(10));
    }
    editor.ok("engine.start", json!({}));
    editor.ready();
    assert_eq!(editor.ok("operator.read", json!({}))["state"], live_state);
    edited["codeplug"]["startup"]["choice"] = json!({
        "mode":"last_valid","fallback":{"talkgroup":"c","folder":"folder","scanlist":null}
    });
    let stage = editor.ok("config.stage", json!({"document":edited,"base_revision":saved["revision"]}));
    let last = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":saved["revision"]}),
    );
    assert_eq!(editor.ok("config.apply", json!({"revision":last["revision"]}))["state"], "active");
    drop(editor);
    fixture.restart_host();
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    assert_eq!(editor.ok("operator.read", json!({}))["state"], live_state);
    let active = editor.ok("config.read", json!({}));
    let mut future = active["document"].clone();
    future["codeplug"]["talkgroups"]
        .as_array_mut()
        .unwrap()
        .retain(|group| group["id"] != "b");
    future["codeplug"]["scanlists"]
        .as_array_mut()
        .unwrap()
        .retain(|list| list["id"] != "listen-b");
    let stage = editor.ok("config.stage", json!({"document":future,"base_revision":active["revision"]}));
    let saved = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":active["revision"]}),
    );
    editor.ok("config.select_startup", json!({"revision":saved["revision"]}));
    drop(editor);
    fixture.restart_host();
    let mut editor = fixture.connect(&["management"]);
    let fallback = editor.ready();
    assert!(
        fallback["engine"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap().contains("explicit programmed fallback selected"))
    );
    assert_eq!(editor.ok("operator.read", json!({}))["state"]["selected_talkgroup"], "c");
}

#[test]
fn shared_contacts_have_own_versions_notifications_and_survive_programming_rollback() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    let initial = editor.ready();
    let original = editor.ok("config.read", json!({}));
    let first = editor.ok("contacts.list", json!({}));
    assert!(first["contacts"].as_array().unwrap().is_empty());
    let mut observer = fixture.connect(&["management"]);
    let mut contact = json!({"id":"dispatch","name":"Dispatch","callsign":"DISP","target":{"kind":"issi","issi":1000002}});
    let saved = editor.ok(
        "contacts.save",
        json!({"scope":first["scope"],"expected_version":0,"contact":contact}),
    );
    assert!(saved["version"].as_u64().unwrap() > 0);
    assert!(saved["route_error"].is_null());
    let event = loop {
        let frame = Client::read(&mut observer.socket);
        if frame["event"] == "contacts.changed" {
            break frame;
        }
    };
    assert_eq!(event["payload"]["scope"], first["scope"]);
    assert_eq!(event["payload"]["id"], "dispatch");
    assert_eq!(event["payload"]["version"], saved["version"]);
    assert_eq!(editor.ok("config.read", json!({}))["revision"], original["revision"]);
    assert_eq!(
        editor.ok("host.status", json!({}))["engine"]["generation"],
        initial["engine"]["generation"]
    );
    contact["name"] = json!("Renamed dispatch");
    let updated = observer.ok(
        "contacts.save",
        json!({"scope":first["scope"],"expected_version":saved["version"],"contact":contact}),
    );
    assert!(updated["version"].as_u64().unwrap() > saved["version"].as_u64().unwrap());
    assert_eq!(
        editor.call(
            "contacts.save",
            json!({"scope":first["scope"],"expected_version":saved["version"],"contact":contact})
        )["error"]["code"],
        "conflict"
    );
    let mut stale = first["scope"].clone();
    stale["recovery_epoch"] = json!("old-restore");
    assert_eq!(
        editor.call(
            "contacts.delete",
            json!({"scope":stale,"id":"dispatch","expected_version":updated["version"]})
        )["error"]["code"],
        "resync_required"
    );
    let mut programming = original["document"].clone();
    programming["codeplug"]["networks"][0]["name"] = json!("Program label");
    let stage = editor.ok("config.stage", json!({"document":programming,"base_revision":original["revision"]}));
    let program = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":original["revision"]}),
    );
    editor.ok("config.apply", json!({"revision":program["revision"]}));
    editor.ready();
    editor.ok("config.apply", json!({"revision":original["revision"]}));
    editor.ready();
    assert_eq!(
        editor.ok("contacts.get", json!({"id":"dispatch"}))["contact"]["name"],
        "Renamed dispatch"
    );
    let operator = editor.ok("operator.read", json!({}));
    let mut selection = operator["state"].clone();
    selection["selected_contact"] = json!("dispatch");
    let selected = editor.ok("operator.update", json!({"expected_version":operator["version"],"state":selection}));
    let deleted = editor.ok(
        "contacts.delete",
        json!({"scope":first["scope"],"id":"dispatch","expected_version":updated["version"]}),
    );
    assert!(deleted["version"].as_u64().unwrap() > updated["version"].as_u64().unwrap());
    assert_eq!(deleted["deleted"], true);
    let cleared = editor.ok("operator.read", json!({}));
    assert!(cleared["state"]["selected_contact"].is_null());
    assert!(cleared["version"].as_u64().unwrap() > selected["version"].as_u64().unwrap());
    assert_eq!(editor.call("contacts.get", json!({"id":"dispatch"}))["error"]["code"], "not_found");
    let recreated = editor.ok(
        "contacts.save",
        json!({"scope":first["scope"],"expected_version":0,"contact":contact}),
    );
    assert!(recreated["version"].as_u64().unwrap() > deleted["version"].as_u64().unwrap());
    assert_eq!(
        editor.call(
            "contacts.save",
            json!({
                "scope":first["scope"],"expected_version":updated["version"],"contact":contact
            })
        )["error"]["code"],
        "conflict"
    );
    assert_eq!(
        editor.ok("host.status", json!({}))["engine"]["generation"],
        initial["engine"]["generation"]
    );
}

#[test]
fn external_contact_keeps_its_gateway_reference_when_programming_changes() {
    let fixture = Fixture::start_configured(true, false, 3000, true, |document| {
        document.codeplug.gateways = serde_json::from_value(json!([{
            "id":"phone-gateway","name":"Phone gateway","order":0,"gateway_issi":1000010,"prefix":null
        }]))
        .unwrap();
    });
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    let original = editor.ok("config.read", json!({}));
    let scope = editor.ok("contacts.list", json!({}))["scope"].clone();
    let contact = json!({"id":"phone","name":"Phone contact","callsign":null,
        "target":{"kind":"external","gateway":"phone-gateway","number":"12345"}});
    let contact_saved = editor.ok("contacts.save", json!({"scope":scope,"expected_version":0,"contact":contact}));
    let operator = editor.ok("operator.read", json!({}));
    let mut selected = operator["state"].clone();
    selected["selected_contact"] = json!("phone");
    editor.ok("operator.update", json!({"expected_version":operator["version"],"state":selected}));
    let mut programming = original["document"].clone();
    programming["codeplug"]["gateways"] = json!([]);
    let stage = editor.ok("config.stage", json!({"document":programming,"base_revision":original["revision"]}));
    let saved = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":original["revision"]}),
    );
    editor.ok("config.apply", json!({"revision":saved["revision"]}));
    editor.ready();
    let unavailable = editor.ok("contacts.get", json!({"id":"phone"}));
    assert_eq!(unavailable["version"], contact_saved["version"]);
    assert_eq!(unavailable["contact"]["target"]["gateway"], "phone-gateway");
    assert_eq!(unavailable["route_error"]["code"], "route_unavailable");
    assert_eq!(
        editor.call(
            "contacts.save",
            json!({"scope":scope,"expected_version":contact_saved["version"],"contact":contact})
        )["error"]["code"],
        "validation_failed"
    );
    let unchanged = editor.ok("operator.read", json!({}));
    editor.ok(
        "operator.update",
        json!({"expected_version":unchanged["version"],"state":unchanged["state"]}),
    );
    editor.ok("config.apply", json!({"revision":original["revision"]}));
    editor.ready();
    assert!(editor.ok("contacts.get", json!({"id":"phone"}))["route_error"].is_null());
    assert_eq!(
        editor.ok("contacts.get", json!({"id":"phone"}))["version"],
        contact_saved["version"]
    );
}

#[test]
fn host_survives_apply_and_enforces_cas_separate_lease_and_metadata_fast_path() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    let first = editor.ready();
    assert_eq!(first["engine"]["backend"], "None");
    let generation = first["engine"]["generation"].clone();
    let native = fixture.connect(&["management", "controller"]);
    assert!(native.welcome["controller"]["lease"].as_u64().unwrap() > 0);
    let mut second = fixture.connect(&["management"]);
    assert_eq!(second.ok("host.status", json!({}))["controller"]["held"], true);
    let base = editor.ok("config.read", json!({}));
    let mut doc = base["document"].clone();
    doc["codeplug"]["networks"][0]["name"] = json!("Renamed");
    let a = editor.ok("config.stage", json!({"document":doc,"base_revision":base["revision"]}));
    let b = second.ok("config.stage", json!({"document":doc,"base_revision":base["revision"]}));
    let saved = editor.ok(
        "config.commit",
        json!({"stage_id":a["stage_id"],"expected_revision":base["revision"]}),
    );
    assert_eq!(
        second.call(
            "config.commit",
            json!({"stage_id":b["stage_id"],"expected_revision":base["revision"]})
        )["error"]["code"],
        "conflict"
    );
    let pending = editor.ok("config.read", json!({}));
    assert_eq!(pending["document"]["codeplug"]["networks"][0]["name"], "Renamed");
    assert_eq!(pending["boot_selected"], base["boot_selected"]);
    assert_ne!(saved["revision"], base["revision"]);
    let applied = editor.ok("config.apply", json!({"revision":saved["revision"],"allow_disruption":false}));
    assert_eq!(
        applied["state"], "active",
        "label-only Apply must publish metadata without stopping RF"
    );
    assert_eq!(editor.ready()["engine"]["generation"], generation);
    assert_eq!(editor.ok("host.status", json!({}))["controller"]["held"], true);
    let mut changed = saved["document"].clone();
    changed["subscriber"]["issi"] = json!(1000003);
    let stage = editor.ok("config.stage", json!({"document":changed,"base_revision":saved["revision"]}));
    let saved2 = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":saved["revision"]}),
    );
    editor.ok("config.apply", json!({"revision":saved2["revision"],"allow_disruption":false}));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = editor.ok("host.status", json!({}));
        if status["engine"]["state"] == "ready" && status["engine"]["generation"] != generation {
            assert_eq!(status["engine"]["runtime"]["own_issi"], 1000003);
            assert_eq!(status["controller"]["held"], false);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "radio replacement failed while management remained connected: {status}"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(second.ok("config.read", json!({}))["revision"], saved2["revision"]);
    assert!(
        fixture
            .http("/health", &format!("127.0.0.1:{}", fixture.port), None)
            .starts_with("HTTP/1.1 200")
    );
}

#[test]
fn rejected_backups_preserve_live_storage_and_do_not_stop_the_engine() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    let generation = editor.ready()["engine"]["generation"].clone();
    let original = editor.ok("config.read", json!({}));
    let backup = editor.ok("maintenance.backup", json!({}));
    let path = fixture
        .directory
        .join("backups")
        .join(format!("{}.sqlite", backup["id"].as_str().unwrap()));
    let database = rusqlite::Connection::open(&path).unwrap();
    database
        .execute_batch(
            "DROP INDEX read_report_queue; DROP INDEX attempt_report_reference;
         DROP TABLE read_reports; DROP TABLE sds_reference_guards;
         ALTER TABLE messages DROP COLUMN delivery_report_request;
         ALTER TABLE attempts DROP COLUMN remote_peer;
         ALTER TABLE attempts DROP COLUMN remote_protocol; PRAGMA user_version=3;",
        )
        .unwrap();
    drop(database);
    let corrupt = uuid::Uuid::new_v4().to_string();
    fs::write(
        fixture.directory.join("backups").join(format!("{corrupt}.sqlite")),
        b"not a database",
    )
    .unwrap();
    for id in [backup["id"].as_str().unwrap().to_owned(), corrupt, uuid::Uuid::new_v4().to_string()] {
        let rejected = editor.call("maintenance.restore", json!({"id":id,"allow_disruption":true}));
        assert_eq!(rejected["error"]["code"], "invalid_request", "{rejected}");
        assert_eq!(editor.ok("config.read", json!({}))["revision"], original["revision"]);
        let status = editor.ok("host.status", json!({}));
        assert_eq!(status["storage"]["state"], "ready");
        assert_eq!(status["engine"]["state"], "ready");
        assert_eq!(status["engine"]["generation"], generation);
    }
    editor.ok("engine.stop", json!({"allow_disruption":false}));
    let deadline = Instant::now() + Duration::from_secs(5);
    while editor.ok("host.status", json!({}))["engine"]["state"] != "stopped" {
        assert!(Instant::now() < deadline, "offline engine did not stop");
        thread::sleep(Duration::from_millis(10));
    }
    let rejected = editor.call("maintenance.restore", json!({"id":backup["id"],"allow_disruption":false}));
    assert_eq!(rejected["error"]["code"], "invalid_request");
    assert_eq!(editor.ok("config.read", json!({}))["revision"], original["revision"]);
    assert_eq!(editor.ok("host.status", json!({}))["storage"]["state"], "ready");
}

#[test]
fn durable_outbox_cancellation_history_and_backup_restore_use_station_custody() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    editor.ok("engine.stop", json!({"allow_disruption":false}));
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let status = editor.ok("host.status", json!({}));
        if status["engine"]["state"] == "stopped" {
            break;
        }
        assert!(Instant::now() < deadline, "engine failed to stop: {status}");
        thread::sleep(Duration::from_millis(10));
    }
    let sync = editor.ok("history.sync", json!({}));
    let submission = json!({
        "submission_key":{"epoch":sync["submission_epoch"],"key":"station-owned-1"},
        "destination":1000002,"group":false,"pid":130,"payload":[0,65],"bit_length":16
    });
    let admitted = editor.ok("messages.submit", submission.clone());
    assert_eq!(admitted["outbox"]["state"], "queued");
    assert_eq!(editor.ok("messages.submit", submission)["id"], admitted["id"]);
    let reported = editor.ok(
        "messages.submit",
        json!({
            "submission_key":{"epoch":sync["submission_epoch"],"key":"requested-report"},
            "destination":1000002,"pid":130,"payload":[0,65],"bit_length":16,
            "delivery_report_request":"ReceivedAndConsumed"
        }),
    );
    assert_eq!(reported["body"]["delivery_report_request"], "ReceivedAndConsumed");
    assert_eq!(reported["outbox"]["state"], "queued");
    drop(editor);
    let mut second = fixture.connect(&["management"]);
    let record = second.ok("history.get", json!({"entity":"message","id":admitted["id"]}));
    assert_eq!(
        record["outbox"]["state"], "queued",
        "MMI disconnect must not cancel an accepted station job"
    );
    let cancelled = second.ok("messages.cancel", json!({"id":record["id"]}));
    assert_eq!(cancelled["outbox"]["state"], "cancelled");
    let unread = second.ok(
        "history.read",
        json!({"id":record["id"],"expected_version":cancelled["version"],"is_read":false}),
    );
    assert_eq!(unread["is_read"], false);
    assert_eq!(
        second.call(
            "history.delete",
            json!({"entity":"message","id":record["id"],"expected_version":cancelled["version"]})
        )["error"]["code"],
        "conflict"
    );
    let page = second.ok("history.page", json!({"entity":"message","limit":1}));
    assert_eq!(page["records"].as_array().unwrap().len(), 1);
    let backup = second.ok("maintenance.backup", json!({}));
    assert!(backup["bytes"].as_u64().unwrap() > 0);
    let before = second.ok("config.read", json!({}));
    let restored = second.ok("maintenance.restore", json!({"id":backup["id"],"allow_disruption":false}));
    assert_eq!(restored["requires_engine_start"], true);
    assert_ne!(before["revision"]["recovery_epoch"], restored["heads"]["saved"]["recovery_epoch"]);
    assert_eq!(
        second.call("history.changes", json!({"cursor":sync["head"]}))["error"]["code"],
        "resync_required"
    );
    assert_eq!(
        second.ok("history.get", json!({"entity":"message","id":record["id"]}))["is_read"],
        false
    );
}

#[test]
fn host_diagnostics_explicit_init_and_authority_origin_gates() {
    let fixture = Fixture::start(false);
    let mut editor = fixture.connect(&["management"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = editor.ok("host.status", json!({}));
        if status["storage"]["state"] == "unavailable" && status["storage"]["reason"] != "storage opening" {
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !fixture.directory.join("station.sqlite").exists(),
        "opening missing storage must not create an identity"
    );
    assert_eq!(editor.call("config.read", json!({}))["error"]["code"], "store_unavailable");
    editor.ok("store.initialize", json!({"document":fixture.document}));
    editor.ok("engine.start", json!({}));
    editor.ready();
    let health = editor.ok("host.health", json!({}));
    assert!(health["measurements"]["rx_sync"]["value"].is_null());
    assert!(
        health["measurements"]["rx_sync"]["reason"]
            .as_str()
            .unwrap()
            .contains("measurement")
    );
    let authority = format!("127.0.0.1:{}", fixture.port);
    assert!(
        fixture
            .http("/", "attacker.invalid", Some(&format!("http://{authority}")))
            .starts_with("HTTP/1.1 403")
    );
    assert!(
        fixture
            .http("/", &authority, Some("http://attacker.invalid"))
            .starts_with("HTTP/1.1 403")
    );
    for path in ["/", "/styles.css", "/app.js", "/api.js", "/model.js", "/magentastation.svg"] {
        assert!(fixture.http(path, &authority, None).starts_with("HTTP/1.1 200"), "{path}");
    }
}

#[test]
fn tls_listener_requires_certificate_trust_and_uses_the_same_authenticated_api() {
    let fixture = Fixture::start_prepared(
        true,
        true,
        3000,
        true,
        |_| {},
        |directory| prepare_radio_key(directory, false, true),
    );
    let certificate = fs::read(fixture.directory.join("certificate.pem")).unwrap();
    let certificate = rustls_pemfile::certs(&mut &certificate[..]).next().unwrap().unwrap();
    let connect = |trusted: bool| {
        let mut roots = rustls::RootCertStore::empty();
        if trusted {
            roots.add(certificate.clone()).unwrap();
        }
        let config = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let stream = TcpStream::connect(("127.0.0.1", fixture.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        let tls = rustls::StreamOwned::new(
            rustls::ClientConnection::new(std::sync::Arc::new(config), "127.0.0.1".try_into().unwrap()).unwrap(),
            stream,
        );
        let mut request = format!("wss://127.0.0.1:{}/ms", fixture.port).into_client_request().unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", "magentastation-host-v1".parse().unwrap());
        request
            .headers_mut()
            .insert("origin", format!("https://127.0.0.1:{}", fixture.port).parse().unwrap());
        tungstenite::client(request, tls).map_err(Box::new)
    };
    assert!(
        connect(false).is_err(),
        "an unenrolled certificate must not silently become trusted"
    );
    let (mut socket, _) = connect(true).unwrap();
    socket
        .send(Message::Text(
            json!({"type":"hello","version":1,"token":fixture.token,"roles":["management"]}).to_string(),
        ))
        .unwrap();
    let welcome = Client::read(&mut socket);
    assert_eq!(welcome["type"], "welcome");
    let session = welcome["session"].clone();
    assert_eq!(Client::read(&mut socket)["type"], "snapshot");
    socket
        .send(Message::Text(
            json!({"type":"request","session":session,"id":"1","op":"host.health","args":{}}).to_string(),
        ))
        .unwrap();
    loop {
        let frame = Client::read(&mut socket);
        if frame["type"] == "response" && frame["id"] == "1" {
            assert!(frame["result"]["measurements"]["disk_free_bytes"]["value"].as_u64().unwrap() > 0);
            assert!(frame["result"]["measurements"]["rss_bytes"]["value"].as_u64().unwrap() > 0);
            assert!(frame["result"]["measurements"]["rx_sync"]["value"].is_null());
            break;
        }
    }
    let mut id = 1u64;
    let mut call = |op: &str, args: Value| {
        id += 1;
        let request_id = id.to_string();
        socket
            .send(Message::Text(
                json!({"type":"request","session":session,"id":request_id,"op":op,"args":args}).to_string(),
            ))
            .unwrap();
        loop {
            let frame = Client::read(&mut socket);
            if frame["type"] == "response" && frame["id"] == request_id {
                break frame;
            }
        }
    };
    let status = call("radio.key.status", json!({}))["result"].clone();
    assert_eq!(status["secure_commissioning"], true);
    let operation = uuid::Uuid::new_v4();
    let args = json!({"scope":status["scope"],"operation_id":operation});
    assert_eq!(call("radio.key.generate", args.clone())["error"]["code"], "busy");
    assert!(call("engine.stop", json!({"allow_disruption":false})).get("error").is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    while call("host.status", json!({}))["result"]["engine"]["state"] != "stopped" {
        assert!(Instant::now() < deadline, "TLS test engine did not stop");
        thread::sleep(Duration::from_millis(10));
    }
    let generated = call("radio.key.generate", args.clone());
    let key = generated["result"]["generated_key"].as_str().unwrap();
    assert_eq!(key.len(), 32);
    assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(generated["result"]["metadata"]["enabled"], false);
    let replay = call("radio.key.generate", args);
    assert_eq!(replay["result"]["replayed"], true);
    assert!(replay["result"]["generated_key"].is_null());
    assert!(!call("radio.key.status", json!({})).to_string().contains(key));
    let current = call("radio.key.status", json!({}))["result"].clone();
    let mut enable = json!({"scope":current["scope"],"operation_id":uuid::Uuid::new_v4(),"enabled":true});
    assert_eq!(
        call("radio.key.set_enabled", enable.clone())["error"]["code"],
        "confirmation_required"
    );
    enable["acknowledge_network_key"] = json!(true);
    assert_eq!(call("radio.key.set_enabled", enable)["result"]["metadata"]["enabled"], true);
    assert_eq!(
        call(
            "radio.key.generate",
            json!({"scope":current["scope"],"operation_id":uuid::Uuid::new_v4(),"acknowledge_replacement":true})
        )["error"]["code"],
        "conflict"
    );
    assert!(!call("config.read", json!({})).to_string().contains(key));
    assert_eq!(call("host.status", json!({}))["result"]["engine"]["state"], "stopped");
    fs::write(fixture.directory.join("radio-auth.key"), b"damaged").unwrap();
    assert_eq!(call("radio.key.status", json!({}))["error"]["code"], "key_store_invalid");
    assert_eq!(call("host.status", json!({}))["result"]["storage"]["state"], "ready");
}

#[test]
fn failed_initialization_is_bounded_and_does_not_close_management() {
    let fixture = Fixture::start_options(true, false, 1);
    let mut editor = fixture.connect(&["management"]);
    let deadline = Instant::now() + Duration::from_secs(8);
    let failed = loop {
        let status = editor.ok("host.status", json!({}));
        if status["engine"]["state"] == "fault" && status["engine"]["applying"].is_null() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "initialization deadline failed to inhibit engine: {status}"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert!(failed["engine"]["active"].is_null());
    assert!(!failed["engine"]["reason"].as_str().unwrap().is_empty());
    let generation = failed["engine"]["generation"].clone();
    thread::sleep(Duration::from_millis(250));
    assert_eq!(
        editor.ok("host.status", json!({}))["engine"]["generation"],
        generation,
        "fault retry budget must be finite"
    );
    let configuration = editor.ok("config.read", json!({}));
    assert!(configuration["document"].get("device").is_none());
    assert_eq!(editor.ok("host.bootstrap", json!({}))["hardware"]["device"]["backend"], "None");
    editor.ok("config.select_startup", json!({"revision":configuration["revision"]}));
    let retry = editor.ok(
        "config.apply",
        json!({"revision":configuration["revision"],"allow_disruption":false}),
    );
    assert_eq!(
        retry["state"], "applying",
        "terminal initialization failure must release exact durable Apply custody"
    );
}

fn kill_engine(pid: u32) {
    #[cfg(windows)]
    assert!(
        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("Stop-Process -Id {pid} -Force")
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status()
            .unwrap()
            .success()
    );
    #[cfg(unix)]
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
}

#[test]
fn fault_restart_keeps_boot_target_and_current_intent_but_not_controller_lease() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    let initial = editor.ready();
    assert_eq!(initial["engine"]["backend"], "None");
    let native = fixture.connect(&["management", "controller"]);
    assert!(native.welcome["controller"]["lease"].as_u64().unwrap() > 0);
    let operator = editor.ok("operator.read", json!({}));
    let mut state = operator["state"].clone();
    state["selection_mode"] = json!("manual");
    editor.ok("operator.update", json!({"expected_version":operator["version"],"state":state}));
    let base = editor.ok("config.read", json!({}));
    let mut document = base["document"].clone();
    document["subscriber"]["issi"] = json!(1000099);
    let stage = editor.ok("config.stage", json!({"base_revision":base["revision"],"document":document}));
    let saved = editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":base["revision"]}),
    );
    assert_ne!(saved["revision"], base["boot_selected"]);
    kill_engine(initial["engine"]["process_id"].as_u64().unwrap() as u32);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = editor.ok("host.status", json!({}));
        if status["engine"]["state"] == "ready" && status["engine"]["generation"] != initial["engine"]["generation"] {
            assert_eq!(
                status["engine"]["runtime"]["own_issi"], 1000001,
                "a pending Save must not retarget a fault restart"
            );
            assert_eq!(status["engine"]["runtime"]["selection_mode_manual"], true);
            assert_eq!(status["controller"]["held"], false);
            assert_eq!(status["engine"]["active"]["revision"], base["boot_selected"]);
            break;
        }
        assert!(Instant::now() < deadline, "offline fault restart did not complete: {status}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn station_owned_outgoing_job_gets_real_rejection_without_an_mmi() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    let sync = editor.ok("history.sync", json!({}));
    let message = editor.ok(
        "messages.submit",
        json!({
            "submission_key":{"epoch":sync["submission_epoch"],"key":"no-mmi-dispatch"},
            "destination":1000002,"pid":130,"payload":[0,66],"bit_length":16
        }),
    );
    drop(editor);
    thread::sleep(Duration::from_millis(100));
    let mut reader = fixture.connect(&["management"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let record = reader.ok("history.get", json!({"entity":"message","id":message["id"]}));
        if record["outbox"]["state"] == "admission_rejected" {
            assert_eq!(record["body"]["kind"], "sds_tl");
            let attempts = reader.ok("messages.attempts", json!({"id":message["id"]}));
            assert_eq!(attempts["attempts"][0]["evidence"]["local_admission"], false);
            assert!(
                attempts["attempts"][0]["evidence"]["local_result"].is_null(),
                "queue rejection is not a bearer transfer result"
            );
            assert!(attempts["attempts"][0]["evidence"]["remote_report"].is_null());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "offline engine must provide an honest admission result: {record}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn native_controller_survives_more_than_4096_management_polls() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    let mut native = fixture.connect(&["controller"]);
    assert!(native.welcome["controller"]["lease"].as_u64().unwrap() > 0);
    for _ in 0..4100 {
        assert_eq!(native.ok("host.status", json!({}))["controller"]["held"], true);
    }
    assert_eq!(native.ok("host.health", json!({}))["engine"]["backend"], "None");
    native.ok("radio.release", json!({}));
    assert_eq!(editor.ok("host.status", json!({}))["controller"]["held"], false);
}

#[test]
fn native_control_latency_is_measured_while_management_reads_a_large_saved_document() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    let status = editor.ready();
    let config = editor.ok("config.read", json!({}));
    let mut document = config["document"].clone();
    for index in 0..500 {
        document["codeplug"]["folders"].as_array_mut().unwrap().push(json!({
            "id":format!("load-folder-{index}"),
            "name":format!("Offline management-load folder with a longer label to preserve the size of the full configuration reads under test {index}"),
            "order":index
        }));
    }
    assert!(
        serde_json::to_vec(&document).unwrap().len() >= 80_000,
        "keep management read load at least as large as before"
    );
    let stage = editor.ok("config.stage", json!({"document":document,"base_revision":config["revision"]}));
    editor.ok(
        "config.commit",
        json!({"stage_id":stage["stage_id"],"expected_revision":config["revision"]}),
    );
    let mut native = fixture.connect(&["controller"]);
    let lease = native.welcome["controller"]["lease"].clone();
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut workers = Vec::new();
    for _ in 0..2 {
        let running = running.clone();
        let port = fixture.port;
        let token = fixture.token.clone();
        workers.push(thread::spawn(move || {
            let mut reader = Client::connect(port, &["management"], &token);
            let deadline = Instant::now() + Duration::from_secs(15);
            let mut reads = 0;
            while running.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < deadline {
                assert!(
                    reader.ok("config.read", json!({}))["document"]["codeplug"]["folders"]
                        .as_array()
                        .unwrap()
                        .len()
                        == 500
                );
                reads += 1;
            }
            reads
        }));
    }
    let mut observations = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        let queued = native.ok(
            "radio.command",
            json!({
                "engine_generation":status["engine"]["generation"],"lease":lease,
                "payload":{"Management":{"GetState":{"handle":0}}}
            }),
        );
        loop {
            let event = Client::read(&mut native.socket);
            if event["event"] == "radio.response" && event["payload"]["command_id"] == queued["command_id"] {
                assert_eq!(event["payload"]["payload"]["Management"]["State"]["state"]["own_issi"], 1000001);
                observations.push(start.elapsed());
                break;
            }
        }
    }
    running.store(false, std::sync::atomic::Ordering::Release);
    let reads = workers.into_iter().map(|worker| worker.join().unwrap()).sum::<u64>();
    observations.sort();
    let maximum = *observations.last().unwrap();
    eprintln!(
        "offline control under {reads} large management reads: n={}, p95={:?}, max={maximum:?}",
        observations.len(),
        observations[28]
    );
    assert!(reads > 0);
    assert!(
        maximum < Duration::from_millis(500),
        "management work held the independent control lane: {maximum:?}"
    );
}

#[test]
fn unfinished_fragment_flood_does_not_hold_other_host_sessions() {
    let fixture = Fixture::start(true);
    let mut flooding = fixture.connect(&["management"]);
    flooding.ready();
    flooding.socket.get_mut().write_all(&[0x01, 0x80, 1, 2, 3, 4]).unwrap();
    let mut raw = flooding.socket.get_ref().try_clone().unwrap();
    raw.set_write_timeout(Some(Duration::from_millis(100))).unwrap();
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flood = running.clone();
    let writer = thread::spawn(move || {
        let bytes = [0x00, 0x80, 1, 2, 3, 4].repeat(1024);
        while flood.load(std::sync::atomic::Ordering::Acquire) {
            if raw.write_all(&bytes).is_err() {
                break;
            }
        }
        let _ = raw.shutdown(std::net::Shutdown::Both);
    });
    thread::sleep(Duration::from_millis(30));
    let start = Instant::now();
    let mut other = fixture.connect(&["management"]);
    let status = other.ok("host.status", json!({}));
    let elapsed = start.elapsed();
    running.store(false, std::sync::atomic::Ordering::Release);
    writer.join().unwrap();
    assert_eq!(status["engine"]["backend"], "None");
    assert!(
        elapsed < Duration::from_millis(500),
        "fragment parser monopolized the host: {elapsed:?}"
    );
}

#[test]
fn rejected_credentials_roles_and_oversized_hello_do_not_gain_authority() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    assert_eq!(editor.call("radio.acquire", json!({}))["error"]["code"], "forbidden");
    for (token, oversized) in [(Some("wrong-token"), false), (None, false), (Some(fixture.token.as_str()), true)] {
        let stream = TcpStream::connect(("127.0.0.1", fixture.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut request = format!("ws://127.0.0.1:{}/ms", fixture.port).into_client_request().unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", "magentastation-host-v1".parse().unwrap());
        let (mut socket, _) = tungstenite::client(request, stream).unwrap();
        let mut hello = json!({"type":"hello","version":1,"roles":["management"]});
        if let Some(token) = token {
            hello["token"] = json!(token);
        }
        let mut text = hello.to_string();
        if oversized {
            text.push_str(&" ".repeat((1 << 20) + 1));
        }
        let _ = socket.send(Message::Text(text));
        assert!(!matches!(socket.read(),Ok(Message::Text(text))if serde_json::from_str::<Value>(&text).unwrap()["type"]=="welcome"));
    }
    let mut controller = fixture.connect(&["controller"]);
    assert_eq!(controller.call("config.read", json!({}))["error"]["code"], "forbidden");
    assert_eq!(editor.ok("host.status", json!({}))["engine"]["backend"], "None");
}

#[test]
fn repeated_controller_revocation_does_not_exhaust_engine_pending_handles() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    for _ in 0..132 {
        let mut controller = fixture.connect(&["controller"]);
        let deadline = Instant::now() + Duration::from_secs(3);
        let ownership = loop {
            let response = controller.call("radio.acquire", json!({}));
            if response.get("error").is_none() {
                break response["result"].clone();
            }
            assert!(
                Instant::now() < deadline,
                "old lease was not revoked: {response}; {}",
                editor.ok("host.status", json!({}))
            );
            thread::sleep(Duration::from_millis(1));
        };
        controller.id += 1;
        controller
            .socket
            .send(Message::Text(
                json!({
                    "type":"request","session":controller.session,"id":controller.id.to_string(),"op":"radio.command",
                    "args":{"engine_generation":ownership["engine_generation"],"lease":ownership["lease"],
                        "payload":{"Management":{"GetState":{"handle":0}}}}
                })
                .to_string(),
            ))
            .unwrap();
        let _ = controller.socket.get_mut().shutdown(std::net::Shutdown::Both);
    }
    let mut controller = fixture.connect(&["controller"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let ownership = loop {
        let response = controller.call("radio.acquire", json!({}));
        if response.get("error").is_none() {
            break response["result"].clone();
        }
        assert!(Instant::now() < deadline, "fresh controller could not recover: {response}");
        thread::sleep(Duration::from_millis(2));
    };
    let queued = controller.ok(
        "radio.command",
        json!({
            "engine_generation":ownership["engine_generation"],"lease":ownership["lease"],
            "payload":{"Management":{"GetState":{"handle":0}}}
        }),
    );
    loop {
        let event = Client::read(&mut controller.socket);
        if event["event"] == "radio.response" && event["payload"]["command_id"] == queued["command_id"] {
            assert!(event["payload"].get("error").is_none(), "{event}");
            assert_eq!(event["payload"]["payload"]["Management"]["State"]["state"]["own_issi"], 1000001);
            break;
        }
    }
    assert_eq!(editor.ok("host.status", json!({}))["engine"]["generation"], 1);
}

#[test]
fn unanswered_heartbeat_revokes_only_the_idle_controller() {
    let fixture = Fixture::start(true);
    let mut editor = fixture.connect(&["management"]);
    editor.ready();
    let _idle_controller = fixture.connect(&["controller"]);
    assert_eq!(editor.ok("host.status", json!({}))["controller"]["held"], true);
    let deadline = Instant::now() + Duration::from_secs(23);
    loop {
        let status = editor.ok("host.status", json!({}));
        if status["controller"]["held"] == false {
            assert_eq!(status["engine"]["state"], "ready");
            break;
        }
        assert!(Instant::now() < deadline, "unanswered ping retained RF ownership: {status}");
        thread::sleep(Duration::from_millis(100));
    }
}
