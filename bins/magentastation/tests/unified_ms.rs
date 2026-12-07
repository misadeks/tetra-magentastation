use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

const TOKEN: &str = "offline-test-only-token-32-bytes-minimum";

struct Radio {
    child: Child,
    config: PathBuf,
    port: u16,
}

impl Drop for Radio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.config);
    }
}

impl Radio {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let config = std::env::temp_dir().join(format!("unified-ms-{}-{port}.toml", std::process::id()));
        fs::write(
            &config,
            format!(
                "config_version = \"0.7\"\nstack_mode = \"Ms\"\n\
             [phy_io]\nbackend = \"None\"\n[net_info]\nmcc = 901\nmnc = 9999\n\
             [ms]\nissi = 1000001\nattach_groups = []\n\
             [interface]\nport = {port}\ntoken = \"{TOKEN}\"\nallowed_origins = [\"https://operator.example\"]\n"
            ),
        )
        .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_magentastation"))
            .arg(&config)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut radio = Self { child, config, port };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            assert!(radio.child.try_wait().unwrap().is_none(), "radio exited at startup");
            assert!(Instant::now() < deadline, "listener did not start");
            thread::sleep(Duration::from_millis(10));
        }
        radio
    }

    fn socket(&self, origin: Option<&str>, protocol: &str) -> Result<WebSocket<TcpStream>, Box<tungstenite::Error>> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut request = format!("ws://127.0.0.1:{}/ms", self.port).into_client_request().unwrap();
        request.headers_mut().insert("sec-websocket-protocol", protocol.parse().unwrap());
        if let Some(origin) = origin {
            request.headers_mut().insert("origin", origin.parse().unwrap());
        }
        tungstenite::client(request, stream)
            .map(|(socket, response)| {
                assert_eq!(response.headers()["sec-websocket-protocol"], "magentastation-ms-v1");
                socket
            })
            .map_err(|error| match error {
                tungstenite::HandshakeError::Failure(error) => Box::new(error),
                _ => panic!("blocking handshake interrupted"),
            })
    }

    fn connect(&self) -> (WebSocket<TcpStream>, String, Value) {
        let mut socket = self.socket(None, "magentastation-ms-v1").unwrap();
        send(&mut socket, hello(Some(TOKEN)));
        let welcome = read(&mut socket);
        assert_eq!(welcome["type"], "welcome");
        assert_eq!(welcome["version"], 1);
        let session = welcome["session"].as_str().unwrap().to_string();
        let snapshot = read(&mut socket);
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["session"], session);
        assert_eq!(snapshot["state"]["registration_state"], "Idle");
        assert_eq!(snapshot["state"]["own_issi"], 1000001);
        assert_eq!(snapshot["calls"], json!([]));
        assert_eq!(snapshot["pending_originations"], 0);
        (socket, session, snapshot)
    }
}

fn hello(token: Option<&str>) -> Value {
    json!({"type":"hello","version":1,"schema":tetra_entities::management::MS_INTERFACE_SCHEMA_VERSION,"token":token})
}

fn send(socket: &mut WebSocket<TcpStream>, value: Value) {
    socket.send(Message::Text(value.to_string())).unwrap();
}

fn read(socket: &mut WebSocket<TcpStream>) -> Value {
    loop {
        match socket.read().unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => socket.flush().unwrap(),
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}

fn command(socket: &mut WebSocket<TcpStream>, session: &str, id: u32, payload: Value) -> Value {
    send(socket, json!({"type":"command","session":session,"id":id,"payload":payload}));
    let response = read(socket);
    assert_eq!(response["type"], "response");
    assert_eq!(response["session"], session);
    assert_eq!(response["id"], id);
    response["payload"].clone()
}

fn assert_closed(socket: &mut WebSocket<TcpStream>) {
    loop {
        match socket.read() {
            Ok(Message::Ping(_)) => {
                let _ = socket.flush();
            }
            Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => break,
            Err(tungstenite::Error::Protocol(tungstenite::error::ProtocolError::ResetWithoutClosingHandshake)) => break,
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionAborted
                ) =>
            {
                break;
            }
            other => panic!("expected prompt disconnect, got {other:?}"),
        }
    }
}

#[test]
fn offline_unified_bootstrap_management_reconnect_and_restart() {
    let mut radio = Radio::start();
    let (mut socket, session, first_snapshot) = radio.connect();
    let config = command(&mut socket, &session, 1, json!({"Management":{"GetConfig":{"handle":1}}}));
    let redacted = config["Management"]["Config"]["toml"].as_str().unwrap();
    assert!(!redacted.contains(TOKEN));
    assert!(redacted.contains("********"));
    let operational = format!("{redacted}\n[[contact]]\nname = \"offline contact\"\nissi = 123\n");
    let ack = command(
        &mut socket,
        &session,
        2,
        json!({"Management":{"SetConfig":{"handle":2,"toml":operational}}}),
    );
    assert_eq!(ack["Management"]["Ack"]["accepted"], true);
    assert_eq!(ack["Management"]["Ack"]["restart_required"], false);
    assert!(fs::read_to_string(&radio.config).unwrap().contains(TOKEN));
    send(
        &mut socket,
        json!({"type":"command","session":session,"id":3,"payload":{"Management":{"GetState":{"handle":3}}}}),
    );
    socket.close(None).unwrap();
    drop(socket);
    thread::sleep(Duration::from_millis(50));
    let (mut socket, replacement, snapshot) = radio.connect();
    assert_ne!(replacement, session);
    assert!(snapshot["sequence"].as_u64().unwrap() >= first_snapshot["sequence"].as_u64().unwrap());
    let state = command(&mut socket, &replacement, 1, json!({"Management":{"GetState":{"handle":1}}}));
    assert_eq!(state["Management"]["State"]["state"]["registration_state"], "Idle");
    let original = fs::read_to_string(&radio.config).unwrap();
    let staged = original.replace("issi = 1000001", "issi = 1000002");
    let ack = command(
        &mut socket,
        &replacement,
        2,
        json!({"Management":{"SetConfig":{"handle":2,"toml":staged}}}),
    );
    assert_eq!(ack["Management"]["Ack"]["restart_required"], true);
    let ack = command(&mut socket, &replacement, 3, json!({"Management":{"ApplyConfig":{"handle":3}}}));
    assert_eq!(ack["Management"]["Ack"]["accepted"], true, "final Ack must arrive before exit");
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = radio.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "ApplyConfig did not stop process");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(75));
}

#[test]
fn authentication_origin_negotiation_and_single_controller_are_enforced() {
    let radio = Radio::start();
    assert!(radio.socket(Some("https://evil.example"), "magentastation-ms-v1").is_err());
    assert!(radio.socket(None, "unsupported-v99").is_err());
    for frame in [
        hello(None),
        hello(Some("wrong")),
        json!({"type":"command","session":"not-owned","id":1,"payload":{"Management":{"StartCellScan":{"handle":1}}}}),
        json!({"type":"hello","version":2,"schema":tetra_entities::management::MS_INTERFACE_SCHEMA_VERSION,"token":TOKEN}),
        json!({"type":"hello","version":1,"schema":"wrong","token":TOKEN}),
    ] {
        let mut socket = radio.socket(None, "magentastation-ms-v1").unwrap();
        send(&mut socket, frame);
        assert_eq!(read(&mut socket)["type"], "error");
        assert_closed(&mut socket);
    }
    let (mut owner, session, _) = radio.connect();
    let mut second = radio.socket(Some("https://operator.example"), "magentastation-ms-v1").unwrap();
    send(&mut second, hello(Some(TOKEN)));
    assert_eq!(read(&mut second)["code"], "controller_busy");
    let state = command(&mut owner, &session, 1, json!({"Management":{"GetState":{"handle":1}}}));
    assert_eq!(state["Management"]["State"]["state"]["own_issi"], 1000001);
}

#[test]
fn session_mismatch_duplicate_ids_bad_payload_and_binary_frames_disconnect() {
    let radio = Radio::start();
    for mode in ["session", "replay", "handle", "unknown", "speech", "binary", "oversize"] {
        let (mut socket, session, _) = radio.connect();
        command(&mut socket, &session, 1, json!({"Management":{"GetState":{"handle":1}}}));
        match mode {
            "session" => send(
                &mut socket,
                json!({"type":"command","session":"old-session","id":2,"payload":{"Management":{"GetState":{"handle":2}}}}),
            ),
            "replay" => send(
                &mut socket,
                json!({"type":"command","session":session,"id":1,"payload":{"Management":{"GetState":{"handle":1}}}}),
            ),
            "handle" => send(
                &mut socket,
                json!({"type":"command","session":session,"id":2,"payload":{"Management":{"GetState":{"handle":3}}}}),
            ),
            "unknown" => send(
                &mut socket,
                json!({"type":"command","session":session,"id":2,"surprise":true,"payload":{"Management":{"GetState":{"handle":2}}}}),
            ),
            "speech" => send(
                &mut socket,
                json!({"type":"speech","session":session,"id":2,"payload":{"MsUplinkSpeech":{"call_identifier":1,"frame_bits":274,"data":[0]}}}),
            ),
            "binary" => socket.send(Message::Binary(vec![1, 2, 3])).unwrap(),
            "oversize" => {
                let _ = socket.send(Message::Text("x".repeat((1 << 20) + 1)));
            }
            _ => unreachable!(),
        }
        assert_closed(&mut socket);
        drop(socket);
        thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn stalled_handshakes_expire_without_reserving_controller_and_listener_stays_responsive() {
    let radio = Radio::start();
    let mut stalled_http = TcpStream::connect(("127.0.0.1", radio.port)).unwrap();
    stalled_http.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut stalled_hello = radio.socket(None, "magentastation-ms-v1").unwrap();
    let (mut owner, session, _) = radio.connect();
    thread::sleep(Duration::from_millis(2100));
    assert_eq!(
        std::io::Read::read(&mut stalled_http, &mut [0]).unwrap(),
        0,
        "HTTP handshake must have expired"
    );
    assert_closed(&mut stalled_hello);
    let state = command(&mut owner, &session, 1, json!({"Management":{"GetState":{"handle":1}}}));
    assert_eq!(state["Management"]["State"]["state"]["own_issi"], 1000001);
}

#[test]
fn heartbeat_loss_revokes_ownership_and_requires_a_new_snapshot() {
    let radio = Radio::start();
    let (mut socket, previous, _) = radio.connect();
    // Not reading means tungstenite cannot automatically answer any server Ping.
    thread::sleep(Duration::from_secs(21));
    assert_closed(&mut socket);
    let (_, session, _) = radio.connect();
    assert_ne!(session, previous);
}

#[test]
fn matching_pong_delayed_past_ping_interval_still_renews_liveness() {
    let radio = Radio::start();
    let (mut socket, session, _) = radio.connect();
    socket.get_mut().set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    assert!(matches!(socket.read().unwrap(), Message::Ping(_)));
    // Tungstenite queues the matching Pong, but does not flush it until we
    // read/write again. RTT 6 s is longer than the 5 s interval, below 15 s.
    thread::sleep(Duration::from_secs(6));
    socket.flush().unwrap();
    thread::sleep(Duration::from_secs(5));
    let state = command(&mut socket, &session, 1, json!({"Management":{"GetState":{"handle":1}}}));
    assert_eq!(state["Management"]["State"]["state"]["own_issi"], 1000001);
}

#[test]
fn slow_reader_is_disconnected_instead_of_losing_critical_responses() {
    let radio = Radio::start();
    let (mut socket, session, _) = radio.connect();
    let mut config = fs::read_to_string(&radio.config).unwrap();
    for id in 1..=1000 {
        config.push_str(&format!("\n[[contact]]\nname = \"contact-{id}-{}\"\nissi = {id}\n", "x".repeat(80)));
    }
    let response = command(
        &mut socket,
        &session,
        1,
        json!({"Management":{"SetConfig":{"handle":1,"toml":config}}}),
    );
    assert_eq!(response["Management"]["Ack"]["accepted"], true);
    for id in 2..=201 {
        let frame = json!({"type":"command","session":session,"id":id,"payload":{"Management":{"GetConfig":{"handle":id}}}});
        if socket.send(Message::Text(frame.to_string())).is_err() {
            break;
        }
    }
    // Each queued response is >100 KiB; the bounded output cannot retain them.
    thread::sleep(Duration::from_secs(2));
    let (_, replacement, _) = radio.connect();
    assert_ne!(replacement, session);
}
