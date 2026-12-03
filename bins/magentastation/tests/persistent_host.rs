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
        Self::start_options(initialized, false, 3000)
    }

    fn start_options(initialized: bool, tls: bool, init_timeout_ms: u64) -> Self {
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

#[test]
fn tls_listener_requires_certificate_trust_and_uses_the_same_authenticated_api() {
    let fixture = Fixture::start_options(true, true, 3000);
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
            json!({"type":"hello","version":1,"token":TOKEN,"roles":["management"]}).to_string(),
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
    assert_eq!(configuration["document"]["device"]["backend"], "None");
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
        document["codeplug"]["contacts"].as_array_mut().unwrap().push(json!({
            "id":format!("load-contact-{index}"),"name":format!("Offline load contact {index}"),"order":index,
            "callsign":null,"target":{"kind":"issi","issi":1000002+index}
        }));
    }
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
        workers.push(thread::spawn(move || {
            let mut reader = Client::connect(port, &["management"], TOKEN);
            let deadline = Instant::now() + Duration::from_secs(15);
            let mut reads = 0;
            while running.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < deadline {
                assert!(
                    reader.ok("config.read", json!({}))["document"]["codeplug"]["contacts"]
                        .as_array()
                        .unwrap()
                        .len()
                        > 500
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
    for (token, oversized) in [("wrong-token", false), (TOKEN, true)] {
        let stream = TcpStream::connect(("127.0.0.1", fixture.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut request = format!("ws://127.0.0.1:{}/ms", fixture.port).into_client_request().unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", "magentastation-host-v1".parse().unwrap());
        let (mut socket, _) = tungstenite::client(request, stream).unwrap();
        let mut text = json!({"type":"hello","version":1,"token":token,"roles":["management"]}).to_string();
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
