use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tetra_station::{StationDocument, Store, TargetProfile, import_legacy};
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

const TOKEN: &str = "offline-test-credential-not-a-real-secret";

struct Fixture {
    child: Child,
    directory: PathBuf,
    port: u16,
    document: StationDocument,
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
        let directory = std::env::temp_dir().join(format!("magentastation-host-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        fs::create_dir(directory.join("backups")).unwrap();
        let document = import_legacy(
            r#"
config_version = "0.7"
stack_mode = "Ms"
[phy_io]
backend = "None"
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
        fs::write(directory.join("token"), TOKEN).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        fs::write(
            directory.join("config.toml"),
            format!(
                r#"
schema_version = 1
[storage]
database = "station.sqlite"
binding = "station.binding"
[management]
bind = "127.0.0.1"
port = {port}
editor_enabled = true
served_authorities = ["127.0.0.1:{port}"]
allowed_origins = ["http://127.0.0.1:{port}"]
token_file = "token"
[recovery]
backup_directory = "backups"
[supervisor]
max_fault_restarts = 2
restart_delay_ms = 25
init_timeout_ms = 3000
"#
            ),
        )
        .unwrap();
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
        Client::connect(self.port, roles, TOKEN)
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
        socket
            .send(Message::Text(
                json!({"type":"hello","version":1,"token":token,"roles":roles}).to_string(),
            ))
            .unwrap();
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
    fn read(socket: &mut WebSocket<TcpStream>) -> Value {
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
    doc["codeplug"]["contacts"][0]["name"] = json!("Renamed");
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
    assert_eq!(pending["document"]["codeplug"]["contacts"][0]["name"], "Renamed");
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
    assert_eq!(
        editor.call(
            "messages.submit",
            json!({
                "submission_key":{"epoch":sync["submission_epoch"],"key":"unsupported-report"},
                "destination":1000002,"pid":130,"payload":[0,65],"bit_length":16,
                "delivery_report_request":"ReceivedAndConsumed"
            })
        )["error"]["code"],
        "unsupported"
    );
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
