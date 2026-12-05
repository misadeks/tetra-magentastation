use super::{
    ipc,
    service::{ApiError, ApiResult, MAX_MESSAGE_BYTES, PROTOCOL, Peer, Role, Service},
};
use crossbeam_channel::{Receiver, bounded};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tetra_station::bootstrap::{HostConfig, ManagementConfig};
use tungstenite::{
    Message, WebSocket,
    handshake::server::{ErrorResponse, Request, Response},
    protocol::WebSocketConfig,
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CONNECTIONS: usize = 16;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    token: String,
    roles: HashSet<Role>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialFile {
    credentials: Vec<Credential>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ClientFrame {
    Hello {
        version: u16,
        token: Option<String>,
        roles: HashSet<Role>,
    },
    Request {
        session: String,
        id: String,
        op: String,
        #[serde(default = "empty_args")]
        args: Value,
    },
    Speech {
        session: String,
        engine_generation: u64,
        lease: u64,
        payload: tetra_entities::net_control::ControlCommand,
    },
}

fn empty_args() -> Value {
    json!({})
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>),
}

struct Transport {
    stream: Stream,
    prefix: io::Cursor<Vec<u8>>,
    read_deadline: Instant,
    polling: bool,
}

impl Transport {
    fn tcp(&self) -> &TcpStream {
        match &self.stream {
            Stream::Plain(tcp) => tcp,
            Stream::Tls(tls) => &tls.sock,
        }
    }

    fn poll(&mut self, duration: Duration) {
        self.read_deadline = Instant::now() + duration;
        self.polling = true;
    }
}

impl Read for Transport {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.prefix.position() < self.prefix.get_ref().len() as u64 {
            return self.prefix.read(bytes);
        }
        let remaining = self
            .read_deadline
            .checked_duration_since(Instant::now())
            .filter(|value| !value.is_zero())
            .ok_or_else(|| {
                io::Error::new(
                    if self.polling {
                        io::ErrorKind::WouldBlock
                    } else {
                        io::ErrorKind::TimedOut
                    },
                    "read work deadline",
                )
            })?;
        self.tcp().set_read_timeout(Some(remaining))?;
        let result = match &mut self.stream {
            Stream::Plain(tcp) => tcp.read(bytes),
            Stream::Tls(tls) => tls.read(bytes),
        };
        match result {
            Err(error) if self.polling && matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {
                Err(io::Error::new(io::ErrorKind::WouldBlock, "read poll complete"))
            }
            other => other,
        }
    }
}

impl Write for Transport {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match &mut self.stream {
            Stream::Plain(tcp) => tcp.write(bytes),
            Stream::Tls(tls) => tls.write(bytes),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match &mut self.stream {
            Stream::Plain(tcp) => tcp.flush(),
            Stream::Tls(tls) => tls.flush(),
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.tcp().shutdown(Shutdown::Both);
    }
}

fn tls_config(config: &ManagementConfig) -> Result<Option<Arc<rustls::ServerConfig>>, String> {
    let Some(tls) = &config.tls else {
        return Ok(None);
    };
    let certificate = std::fs::read(&tls.certificate_file).map_err(|e| format!("cannot read TLS certificate: {e}"))?;
    let key = std::fs::read(&tls.private_key_file).map_err(|e| format!("cannot read TLS key: {e}"))?;
    if certificate.len() > 256 * 1024 || key.len() > 64 * 1024 {
        return Err("TLS material exceeds limit".into());
    }
    let certs = rustls_pemfile::certs(&mut &certificate[..])
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let key = rustls_pemfile::private_key(&mut &key[..])
        .map_err(|e| e.to_string())?
        .ok_or("no private key in TLS file")?;
    let provider = rustls::crypto::ring::default_provider();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|_| "TLS certificate and key are invalid or mismatched")?;
    Ok(Some(Arc::new(tls)))
}

fn credentials(config: &ManagementConfig) -> Result<Option<Vec<Credential>>, String> {
    if config.allow_unauthenticated {
        return Ok(None);
    }
    let Some(path) = &config.token_file else {
        return Err("management.token_file is required; provision a protected credential file explicitly".into());
    };
    let contents = std::fs::read_to_string(path).map_err(|e| format!("cannot load host authentication: {e}"))?;
    if contents.len() > 16 * 1024 {
        return Err("authentication file exceeds limit".into());
    }
    let text = contents.trim();
    let credentials = if text.starts_with('{') {
        serde_json::from_str::<CredentialFile>(text)
            .map_err(|_| "invalid credential file (expected token or credentials JSON)")?
            .credentials
    } else {
        vec![Credential {
            token: text.into(),
            roles: HashSet::from([Role::Management, Role::Controller]),
        }]
    };
    if credentials.is_empty()
        || credentials.len() > 16
        || credentials
            .iter()
            .any(|entry| entry.token.len() < 24 || entry.token.len() > 512 || entry.roles.is_empty())
    {
        return Err("host credentials require 24..512-byte tokens, explicit roles, and at most 16 entries".into());
    }
    Ok(Some(credentials))
}

fn same_secret(a: &str, b: &str) -> bool {
    let mut different = a.len() ^ b.len();
    for (a, b) in a.bytes().zip(b.bytes()) {
        different |= usize::from(a ^ b);
    }
    different == 0
}

pub struct Server {
    listener: TcpListener,
    config: Arc<ManagementConfig>,
    credentials: Arc<Option<Vec<Credential>>>,
    tls: Option<Arc<rustls::ServerConfig>>,
    discovery: super::discovery::Discovery,
    service: Service,
    running: Arc<AtomicBool>,
}

impl Server {
    pub fn bind(config: &HostConfig, service: Service, running: Arc<AtomicBool>) -> Result<Self, String> {
        config.validate().map_err(|error| error.to_string())?;
        if config.management.allow_unauthenticated {
            tracing::warn!("Unauthenticated management enabled: anyone who can reach this listener can manage and control the station");
        }
        let tls = tls_config(&config.management)?;
        let credentials = credentials(&config.management)?;
        let listener =
            TcpListener::bind((config.management.bind, config.management.port)).map_err(|e| format!("management bind failed: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let discovery = super::discovery::Discovery::start(
            &config.management,
            listener.local_addr().map_err(|e| e.to_string())?,
            &service.lifetime,
            service.discovery.clone(),
        );
        Ok(Self {
            listener,
            config: Arc::new(config.management.clone()),
            credentials: Arc::new(credentials),
            tls,
            discovery,
            service,
            running,
        })
    }

    pub fn run(mut self) -> Result<(), String> {
        let count = Arc::new(AtomicUsize::new(0));
        let mut threads = Vec::new();
        while self.running.load(Ordering::Acquire) {
            self.discovery.poll();
            for _ in 0..MAX_CONNECTIONS {
                let (tcp, _) = match self.listener.accept() {
                    Ok(pair) => pair,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) => return Err(error.to_string()),
                };
                if count.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                    drop(tcp);
                    continue;
                }
                tcp.set_nonblocking(false).map_err(|e| e.to_string())?;
                tcp.set_nodelay(true).map_err(|e| e.to_string())?;
                tcp.set_write_timeout(Some(Duration::from_millis(250))).map_err(|e| e.to_string())?;
                let stream = if let Some(tls) = &self.tls {
                    Stream::Tls(Box::new(rustls::StreamOwned::new(
                        rustls::ServerConnection::new(tls.clone()).map_err(|e| e.to_string())?,
                        tcp,
                    )))
                } else {
                    Stream::Plain(tcp)
                };
                let transport = Transport {
                    stream,
                    prefix: io::Cursor::new(Vec::new()),
                    read_deadline: Instant::now() + HANDSHAKE_TIMEOUT,
                    polling: false,
                };
                let service = self.service.clone();
                let config = self.config.clone();
                let credentials = self.credentials.clone();
                let running = self.running.clone();
                let count = count.clone();
                count.fetch_add(1, Ordering::AcqRel);
                threads.push(thread::spawn(move || {
                    struct Count(Arc<AtomicUsize>);
                    impl Drop for Count {
                        fn drop(&mut self) {
                            self.0.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                    let _count = Count(count);
                    if let Err(error) = connection(transport, &config, credentials.as_deref(), service, running) {
                        tracing::debug!("management peer closed: {error}");
                    }
                }));
            }
            let mut active = Vec::new();
            for worker in threads.drain(..) {
                if worker.is_finished() {
                    let _ = worker.join();
                } else {
                    active.push(worker);
                }
            }
            threads = active;
            thread::sleep(Duration::from_millis(2));
        }
        self.service.revoke("host shutdown");
        for worker in threads {
            let _ = worker.join();
        }
        Ok(())
    }
}

fn validate_headers(config: &ManagementConfig, headers: &HashMap<String, String>) -> Result<(), String> {
    // Authority is checked first. Origin must never legitimize an untrusted Host.
    let authority = headers.get("host").ok_or("missing authority")?;
    if !config
        .served_authorities
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(authority))
    {
        return Err("unserved authority".into());
    }
    if let Some(origin) = headers.get("origin")
        && !config.allowed_origins.iter().any(|allowed| allowed == origin)
    {
        return Err("origin is not allowed".into());
    }
    Ok(())
}

fn http(stream: &mut Transport, status: &str, content_type: &str, body: &[u8]) -> Result<(), String> {
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\nReferrer-Policy: no-referrer\r\n\r\n",
        body.len()
    );
    stream
        .write_all(headers.as_bytes())
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())
}

fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/index.html")),
        ),
        "/styles.css" => (
            "text/css; charset=utf-8",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/styles.css")),
        ),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/app.js")),
        ),
        "/api.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/api.js")),
        ),
        "/model.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/model.js")),
        ),
        "/contacts.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/contacts.js")),
        ),
        "/magentastation.svg" => (
            "image/svg+xml",
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../contrib/logo/magentastation.svg")),
        ),
        _ => return None,
    })
}

fn connection(
    mut stream: Transport,
    config: &ManagementConfig,
    credentials: Option<&[Credential]>,
    service: Service,
    running: Arc<AtomicBool>,
) -> Result<(), String> {
    let mut header = Vec::new();
    loop {
        let mut byte = [0];
        if stream.read(&mut byte).map_err(|e| e.to_string())? == 0 {
            return Err("HTTP peer disconnected".into());
        }
        header.push(byte[0]);
        if header.len() > 8192 {
            return http(&mut stream, "431 Request Header Fields Too Large", "text/plain", b"header limit");
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = std::str::from_utf8(&header).map_err(|_| "invalid HTTP encoding")?;
    let mut lines = text.split("\r\n");
    let request = lines.next().ok_or("missing HTTP request")?.split(' ').collect::<Vec<_>>();
    if request.len() != 3 || request[0] != "GET" || request[2] != "HTTP/1.1" {
        return http(&mut stream, "400 Bad Request", "text/plain", b"GET HTTP/1.1 required");
    }
    let path = request[1].to_owned();
    let mut headers = HashMap::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            return http(&mut stream, "400 Bad Request", "text/plain", b"invalid header");
        };
        if name.trim() != name || headers.insert(name.to_ascii_lowercase(), value.trim().to_owned()).is_some() {
            return http(&mut stream, "400 Bad Request", "text/plain", b"duplicate or invalid header");
        }
    }
    if validate_headers(config, &headers).is_err() {
        return http(&mut stream, "403 Forbidden", "text/plain", b"authority or origin rejected");
    }
    if path == "/health" {
        let body = serde_json::to_vec(&json!({
            "service":"magentastation-host",
            "alive":true,
            "authentication_required":credentials.is_some()
        }))
        .map_err(|error| error.to_string())?;
        return http(&mut stream, "200 OK", "application/json", &body);
    }
    if path != "/ms" {
        if config.editor_enabled
            && let Some((kind, body)) = asset(&path)
        {
            return http(&mut stream, "200 OK", kind, body);
        }
        return http(&mut stream, "404 Not Found", "text/plain", b"not found");
    }
    let protocol = headers
        .get("sec-websocket-protocol")
        .is_some_and(|p| p.split(',').any(|p| p.trim() == PROTOCOL));
    if !protocol {
        return http(
            &mut stream,
            "426 Upgrade Required",
            "text/plain",
            b"magentastation-host-v1 required",
        );
    }
    stream.prefix = io::Cursor::new(header);
    #[allow(clippy::result_large_err)]
    fn accept(_request: &Request, mut response: Response) -> Result<Response, ErrorResponse> {
        response.headers_mut().insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        Ok(response)
    }
    let websocket_config = WebSocketConfig {
        max_message_size: Some(MAX_MESSAGE_BYTES),
        max_frame_size: Some(MAX_MESSAGE_BYTES),
        write_buffer_size: 0,
        max_write_buffer_size: MAX_MESSAGE_BYTES * 2,
        ..Default::default()
    };
    let mut socket = tungstenite::accept_hdr_with_config(stream, accept, Some(websocket_config)).map_err(|_| "WebSocket upgrade failed")?;
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let (roles, requested) = loop {
        if Instant::now() >= deadline {
            return Err("hello deadline expired".into());
        }
        socket.get_mut().poll(Duration::from_millis(2));
        match socket.read() {
            Ok(Message::Text(text)) => {
                let hello = serde_json::from_str::<ClientFrame>(&text).map_err(|_| "invalid hello")?;
                let ClientFrame::Hello {
                    version: 1,
                    token,
                    roles: requested,
                } = hello
                else {
                    return Err("versioned hello required".into());
                };
                let roles = match credentials {
                    Some(credentials) => {
                        let token = token.ok_or("authentication token required")?;
                        let entry = credentials
                            .iter()
                            .find(|entry| same_secret(&entry.token, &token))
                            .ok_or("authentication rejected")?;
                        requested.intersection(&entry.roles).copied().collect::<HashSet<_>>()
                    }
                    None => requested.clone(),
                };
                if roles.is_empty() {
                    return Err("no authorized requested roles".into());
                }
                break (roles, requested);
            }
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => {
                socket.flush().map_err(|e| e.to_string())?;
            }
            Err(tungstenite::Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(1)),
            _ => return Err("hello rejected".into()),
        }
    };
    let session = uuid::Uuid::new_v4().to_string();
    let (output_tx, output) = bounded(256);
    let (speech_tx, speech) = bounded(2);
    let closed = Arc::new(AtomicBool::new(false));
    service
        .add(session.clone(), Peer::new(roles.clone(), output_tx, speech_tx, closed.clone()))
        .map_err(|e| e.message)?;
    struct SessionGuard(Service, String);
    impl Drop for SessionGuard {
        fn drop(&mut self) {
            self.0.remove(&self.1);
        }
    }
    let _guard = SessionGuard(service.clone(), session.clone());
    let lease = if requested.contains(&Role::Controller) && roles.contains(&Role::Controller) {
        service.acquire(&session).ok()
    } else {
        None
    };
    send(
        &mut socket,
        &json!({
            "type":"welcome","version":1,"session":session,"host_lifetime":service.lifetime,"roles":roles,
            "controller":lease,"capabilities":service.capabilities(),"max_message_bytes":MAX_MESSAGE_BYTES,
            "heartbeat_seconds":5,"timeout_seconds":15
        }),
    )?;
    send(&mut socket, &service.bootstrap(&session).map_err(|error| error.message)?)?;
    let mut pending = Vec::<(String, Receiver<ApiResult>)>::new();
    let mut last_id = 0u64;
    let mut ping_at = Instant::now();
    let mut outstanding: Option<(Vec<u8>, Instant)> = None;
    while running.load(Ordering::Acquire) && !closed.load(Ordering::Acquire) {
        if outstanding
            .as_ref()
            .is_some_and(|(_, sent)| sent.elapsed() > Duration::from_secs(15))
        {
            return Err("heartbeat expired".into());
        }
        if outstanding.is_none() && ping_at.elapsed() >= Duration::from_secs(5) {
            let token = ipc::monotonic_ms().to_be_bytes().to_vec();
            socket.send(Message::Ping(token.clone())).map_err(|e| e.to_string())?;
            outstanding = Some((token, Instant::now()));
            ping_at = Instant::now();
        }
        socket.get_mut().poll(Duration::from_millis(2));
        match socket.read() {
            Ok(Message::Text(text)) => match serde_json::from_str::<ClientFrame>(&text) {
                Ok(ClientFrame::Request {
                    session: owner,
                    id,
                    op,
                    args,
                }) if owner == session && id.len() <= 20 && !id.is_empty() && op.len() <= 80 && args.is_object() => {
                    let next = id
                        .parse::<u64>()
                        .ok()
                        .filter(|next| *next > last_id && id == next.to_string())
                        .ok_or("request IDs must be strictly increasing canonical decimal u64 strings")?;
                    last_id = next;
                    if pending.len() >= 8 {
                        response(&mut socket, &id, Err(ApiError::new("busy", "per-session request limit")))?;
                    } else {
                        match service.request(session.clone(), op, args) {
                            Ok(result) => pending.push((id, result)),
                            Err(error) => response(&mut socket, &id, Err(error))?,
                        }
                    }
                }
                Ok(ClientFrame::Speech {
                    session: owner,
                    engine_generation,
                    lease,
                    payload,
                }) if owner == session => {
                    if let Err(error) = service.speech(&session, engine_generation, lease, payload) {
                        send(&mut socket, &json!({"type":"error","code":error.code,"message":error.message}))?;
                    }
                }
                _ => return Err("invalid or stale session frame".into()),
            },
            Ok(Message::Ping(_)) => {
                socket.flush().map_err(|e| e.to_string())?;
            }
            Ok(Message::Pong(token)) => {
                if outstanding.as_ref().is_some_and(|(expected, _)| expected == &token) {
                    outstanding = None;
                }
            }
            Err(tungstenite::Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
            Ok(Message::Close(_)) => break,
            _ => return Err("invalid WebSocket frame".into()),
        }
        let mut waiting = Vec::new();
        for (id, result) in pending.drain(..) {
            match result.try_recv() {
                Ok(result) => response(&mut socket, &id, result)?,
                Err(crossbeam_channel::TryRecvError::Empty) => waiting.push((id, result)),
                Err(_) => response(&mut socket, &id, Err(ApiError::new("internal", "management worker stopped")))?,
            }
        }
        pending = waiting;
        for value in output.try_iter().take(64) {
            send(&mut socket, &value)?;
        }
        for (created, value) in speech.try_iter().take(2) {
            if ipc::fresh(created) {
                send(&mut socket, &value)?;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    let _ = socket.close(None);
    Ok(())
}

fn send(socket: &mut WebSocket<Transport>, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    if text.len() > MAX_MESSAGE_BYTES {
        return Err("response exceeds negotiated message bound".into());
    }
    socket.send(Message::Text(text)).map_err(|e| e.to_string())
}

fn response(socket: &mut WebSocket<Transport>, id: &str, result: ApiResult) -> Result<(), String> {
    send(
        socket,
        &match result {
            Ok(result) => json!({"type":"response","id":id,"result":result}),
            Err(error) => json!({"type":"response","id":id,"error":error}),
        },
    )
}
