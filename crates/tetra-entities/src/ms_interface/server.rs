use std::{
    collections::HashMap,
    io,
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tetra_config::magentastation::CfgInterface;
use tetra_core::tetra_entities::TetraEntity;
use tungstenite::{
    Error, HandshakeError, Message, WebSocket,
    handshake::{
        MidHandshake,
        server::{ErrorResponse, Request, Response, ServerHandshake},
    },
    protocol::WebSocketConfig,
};

use super::*;
use crate::network::transports::websocket::{DeadlineStream, WebSocketTransport};
use crate::{
    management::MS_INTERFACE_SCHEMA_VERSION,
    net_control::{CommandDispatcher, worker::ControlWorker},
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_PEERS: usize = 8;
const READ_WORK_BUDGET: Duration = Duration::from_millis(2);
type Callback = Box<dyn FnOnce(&Request, Response) -> Result<Response, ErrorResponse> + Send>;
type Handshake = MidHandshake<ServerHandshake<DeadlineStream, Callback>>;

enum PendingSocket {
    Http(Handshake),
    Hello(WebSocket<DeadlineStream>),
}

struct Pending {
    socket: PendingSocket,
    deadline: Instant,
}

struct Controller {
    socket: WebSocket<DeadlineStream>,
    generation: u64,
    session: String,
    last_id: u32,
    ready: bool,
    last_ping: Instant,
    outstanding_ping: Option<(Vec<u8>, Instant)>,
    blocked_since: Option<Instant>,
    bootstrap_deadline: Instant,
}

pub struct InterfaceServer {
    listener: TcpListener,
    config: Arc<CfgInterface>,
    side: NetworkSide,
    dispatchers: HashMap<TetraEntity, CommandDispatcher>,
    running: Arc<AtomicBool>,
}

fn would_block(error: &Error) -> bool {
    matches!(error, Error::Io(error) if error.kind() == io::ErrorKind::WouldBlock)
}

fn same_secret(expected: &str, supplied: &str) -> bool {
    let mut different = expected.len() ^ supplied.len();
    for (a, b) in expected.bytes().zip(supplied.bytes()) {
        different |= usize::from(a ^ b);
    }
    different == 0
}

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig {
        max_message_size: Some(MAX_MESSAGE_BYTES),
        max_frame_size: Some(MAX_MESSAGE_BYTES),
        write_buffer_size: 0,
        max_write_buffer_size: MAX_MESSAGE_BYTES * 2,
        ..Default::default()
    }
}

#[allow(clippy::result_large_err)]
fn handshake(config: &CfgInterface, request: &Request, mut response: Response) -> Result<Response, ErrorResponse> {
    let valid_origin = match request.headers().get("origin") {
        None => true,
        Some(origin) => origin
            .to_str()
            .is_ok_and(|origin| config.allowed_origins.iter().any(|allowed| allowed == origin)),
    };
    let version = request
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|value| value.trim() == SUBPROTOCOL));
    if request.uri().path() != "/ms" || request.uri().query().is_some() || !valid_origin || !version {
        return Err(tungstenite::http::Response::builder()
            .status(403)
            .body(Some("interface handshake rejected".into()))
            .unwrap());
    }
    response
        .headers_mut()
        .insert("sec-websocket-protocol", SUBPROTOCOL.parse().unwrap());
    Ok(response)
}

impl InterfaceServer {
    pub fn bind(
        config: CfgInterface,
        side: NetworkSide,
        dispatchers: HashMap<TetraEntity, CommandDispatcher>,
        running: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        if !config.bind.is_loopback()
            || config
                .token
                .as_ref()
                .is_some_and(|s| s.as_ref() == tetra_config::magentastation::REDACTED_SECRET)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid interface bind or reserved token",
            ));
        }
        let listener = TcpListener::bind((config.bind, config.port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            config: Arc::new(config),
            side,
            dispatchers,
            running,
        })
    }

    pub fn run(self) -> io::Result<()> {
        let mut pending = Vec::new();
        let mut controller: Option<Controller> = None;
        let mut generation = 0u64;
        let mut shutdown = None;
        let mut shutdown_delivery_failed = false;
        loop {
            if controller.is_none() && self.side.gate.fault.load(Ordering::Acquire) {
                self.revoke();
            }
            if !self.running.load(Ordering::Acquire) {
                shutdown.get_or_insert_with(Instant::now);
            }
            if shutdown.is_none() {
                for _ in 0..MAX_PEERS {
                    match self.listener.accept() {
                        Ok((stream, _)) => {
                            if pending.len() + usize::from(controller.is_some()) >= MAX_PEERS {
                                drop(stream);
                                continue;
                            }
                            stream.set_nonblocking(true)?;
                            stream.set_nodelay(true)?;
                            let mut stream = DeadlineStream::for_server(stream);
                            stream.poll_for(READ_WORK_BUDGET);
                            let config = self.config.clone();
                            #[allow(clippy::result_large_err, reason = "tungstenite callback requires this concrete HTTP error type")]
                            let callback: Callback = Box::new(move |request, response| handshake(&config, request, response));
                            let result = tungstenite::accept_hdr_with_config(stream, callback, Some(websocket_config()));
                            let socket = match result {
                                Ok(socket) => PendingSocket::Hello(socket),
                                Err(HandshakeError::Interrupted(handshake)) => PendingSocket::Http(handshake),
                                Err(HandshakeError::Failure(_)) => continue,
                            };
                            pending.push(Pending {
                                socket,
                                deadline: Instant::now() + HANDSHAKE_TIMEOUT,
                            });
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error) => return Err(error),
                    }
                }
            }
            let mut retained = Vec::with_capacity(MAX_PEERS);
            for mut peer in pending.drain(..) {
                if Instant::now() >= peer.deadline {
                    continue;
                }
                if let PendingSocket::Http(mut http) = peer.socket {
                    http.get_mut().get_mut().poll_for(READ_WORK_BUDGET);
                    peer.socket = match http.handshake() {
                        Ok(socket) => PendingSocket::Hello(socket),
                        Err(HandshakeError::Interrupted(http)) => PendingSocket::Http(http),
                        Err(HandshakeError::Failure(_)) => continue,
                    };
                }
                let PendingSocket::Hello(ref mut socket) = peer.socket else {
                    retained.push(peer);
                    continue;
                };
                socket.get_mut().poll_for(READ_WORK_BUDGET);
                match socket.read() {
                    Ok(Message::Text(text)) => {
                        let hello = serde_json::from_str::<ClientFrame>(&text);
                        let authenticated = match hello {
                            Ok(ClientFrame::Hello { version: 1, schema, token }) if schema == MS_INTERFACE_SCHEMA_VERSION => {
                                self.config.token.as_ref().map_or(token.is_none(), |expected| {
                                    token.as_ref().is_some_and(|token| same_secret(expected.as_ref(), token))
                                })
                            }
                            _ => false,
                        };
                        if !authenticated {
                            reject(socket, "handshake_rejected");
                            continue;
                        }
                        if controller.is_some() {
                            reject(socket, "controller_busy");
                            continue;
                        }
                        let Ok(mut ownership) = self.side.gate.active.try_write() else {
                            reject(socket, "controller_busy");
                            continue;
                        };
                        if *ownership != 0 {
                            reject(socket, "controller_busy");
                            continue;
                        }
                        // Old responses/events are never replayed into the next connection.
                        self.drain_stale();
                        while self.side.output.try_recv().is_ok() {}
                        while self.side.speech.try_recv().is_ok() {}
                        generation = generation
                            .checked_add(1)
                            .ok_or_else(|| io::Error::other("session generation exhausted"))?;
                        let session = uuid::Uuid::new_v4().to_string();
                        self.side.gate.fault.store(false, Ordering::Release);
                        *ownership = generation;
                        drop(ownership);
                        if self.side.snapshots.try_send((generation, session.clone())).is_err() {
                            self.revoke();
                            reject(socket, "bootstrap_failed");
                            continue;
                        }
                        let PendingSocket::Hello(socket) = peer.socket else {
                            unreachable!()
                        };
                        let now = Instant::now();
                        let mut active = Controller {
                            socket,
                            generation,
                            session: session.clone(),
                            last_id: 0,
                            ready: false,
                            last_ping: now,
                            outstanding_ping: None,
                            blocked_since: None,
                            bootstrap_deadline: now + HANDSHAKE_TIMEOUT,
                        };
                        if active
                            .send(ServerFrame::Welcome {
                                version: 1,
                                schema: MS_INTERFACE_SCHEMA_VERSION.to_string(),
                                session,
                                max_message_bytes: MAX_MESSAGE_BYTES,
                                heartbeat_seconds: HEARTBEAT_SECONDS,
                                timeout_seconds: TIMEOUT_SECONDS,
                                speech_max_age_ms: SPEECH_MAX_AGE_MS,
                            })
                            .is_err()
                        {
                            self.revoke();
                        } else {
                            controller = Some(active);
                        }
                    }
                    Ok(_) => reject(socket, "hello_required"),
                    Err(error) if would_block(&error) => retained.push(peer),
                    Err(_) => {}
                }
            }
            pending = retained;
            if let Some(active) = controller.as_mut() {
                let result = self.service(active);
                if result.is_err() || self.side.gate.fault.load(Ordering::Acquire) {
                    if shutdown.is_some() || !self.running.load(Ordering::Acquire) {
                        shutdown_delivery_failed = true;
                    }
                    tracing::warn!(
                        "MS controller session ended: transport/protocol, heartbeat, or bounded output failure; reconnect requires a snapshot"
                    );
                    self.revoke();
                    if let Some(mut old) = controller.take() {
                        let _ = old.socket.close(None);
                    }
                }
            } else {
                self.drain_stale();
                while self.side.output.try_recv().is_ok() {}
                while self.side.speech.try_recv().is_ok() {}
            }
            let closed = self.dispatchers.values().all(CommandDispatcher::is_closed);
            if closed || shutdown.is_some_and(|start: Instant| start.elapsed() >= Duration::from_secs(2)) {
                self.revoke();
                if let Some(mut active) = controller.take() {
                    active
                        .socket
                        .flush()
                        .map_err(|_| io::Error::other("final interface response flush failed"))?;
                    let _ = active.socket.close(None);
                }
                return if shutdown_delivery_failed {
                    Err(io::Error::other("MS interface shutdown response delivery failed"))
                } else {
                    Ok(())
                };
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn revoke(&self) {
        // Revocation disables queued work immediately. Never wait here for an
        // in-flight entity command (e.g. configuration filesystem I/O).
        self.side.gate.fault.store(true, Ordering::Release);
        if let Ok(mut active) = self.side.gate.active.try_write() {
            *active = 0;
        }
    }

    fn drain_stale(&self) {
        for dispatcher in self.dispatchers.values() {
            while dispatcher.try_recv_session_response().is_some() {}
        }
    }

    fn service(&self, active: &mut Controller) -> Result<(), ()> {
        if !active.ready && Instant::now() >= active.bootstrap_deadline {
            return Err(());
        }
        // Fixed budgets keep command, response, event, speech and heartbeat work fair.
        for _ in 0..8 {
            match self.side.output.try_recv() {
                Ok(frame) => {
                    let session = match &frame {
                        ServerFrame::Snapshot { session, .. } | ServerFrame::Event { session, .. } => session,
                        _ => return Err(()),
                    };
                    if session != &active.session {
                        continue;
                    }
                    let snapshot = matches!(frame, ServerFrame::Snapshot { .. });
                    active.send(frame)?;
                    if snapshot {
                        active.ready = true;
                    }
                }
                Err(_) => break,
            }
        }
        for dispatcher in self.dispatchers.values() {
            for _ in 0..8 {
                let Some((generation, response)) = dispatcher.try_recv_session_response() else {
                    break;
                };
                if generation != active.generation {
                    continue;
                }
                let id = payload_handle(&serde_json::to_value(&response).map_err(|_| ())?).ok_or(())?;
                active.send(ServerFrame::Response {
                    session: active.session.clone(),
                    id,
                    payload: response,
                })?;
            }
        }
        if let Ok((created, speech)) = self.side.speech.try_recv()
            && created.elapsed() < Duration::from_millis(SPEECH_MAX_AGE_MS)
        {
            active.send(speech)?;
        }
        active.socket.get_mut().poll_for(READ_WORK_BUDGET);
        for _ in 0..8 {
            match active.socket.read() {
                Ok(Message::Pong(data)) => {
                    if active
                        .outstanding_ping
                        .as_ref()
                        .is_some_and(|(challenge, sent)| data == *challenge && sent.elapsed() < Duration::from_secs(TIMEOUT_SECONDS))
                    {
                        active.outstanding_ping = None;
                        active.last_ping = Instant::now();
                    }
                }
                Ok(Message::Ping(_)) => {}
                Ok(Message::Text(text)) if active.ready => {
                    let frame = serde_json::from_str::<ClientFrame>(&text).map_err(|_| ())?;
                    let (session, id, payload, speech) = match frame {
                        ClientFrame::Command { session, id, payload } => (session, id, payload, false),
                        ClientFrame::Speech { session, id, payload } => (session, id, payload, true),
                        _ => return Err(()),
                    };
                    if session != active.session || id <= active.last_id {
                        return Err(());
                    }
                    active.last_id = id;
                    if speech != matches!(payload, ControlCommand::MsUplinkSpeech { .. }) {
                        return Err(());
                    }
                    if speech {
                        let ControlCommand::MsUplinkSpeech { frame_bits, ref data, .. } = payload else {
                            unreachable!()
                        };
                        if frame_bits != 274 || data.len() != 274 || data.iter().any(|bit| *bit > 1) {
                            return Err(());
                        }
                    } else if payload_handle(&serde_json::to_value(&payload).map_err(|_| ())?) != Some(id)
                        || matches!(
                            payload,
                            ControlCommand::CommandA { .. } | ControlCommand::TestCmdB { .. } | ControlCommand::SendSds { .. }
                        )
                    {
                        return Err(());
                    }
                    let target = ControlWorker::<WebSocketTransport>::route_control_command(&payload);
                    let rejected = match self.dispatchers.get(&target) {
                        Some(dispatcher) => dispatcher
                            .try_send_session(payload, active.generation)
                            .err()
                            .map(|error| error.into_inner()),
                        None => Some(payload),
                    };
                    if let Some(payload) = rejected
                        && let Some(response) = payload.rejection("entity command queue full or closed")
                    {
                        active.send(ServerFrame::Response {
                            session: active.session.clone(),
                            id,
                            payload: response,
                        })?;
                    }
                }
                Ok(_) => return Err(()),
                Err(error) if would_block(&error) => break,
                Err(_) => return Err(()),
            }
        }
        if active
            .outstanding_ping
            .as_ref()
            .is_some_and(|(_, sent)| sent.elapsed() >= Duration::from_secs(TIMEOUT_SECONDS))
        {
            return Err(());
        }
        if active.outstanding_ping.is_none() && active.last_ping.elapsed() >= Duration::from_secs(HEARTBEAT_SECONDS) {
            let challenge = uuid::Uuid::new_v4().as_bytes().to_vec();
            let result = active.socket.send(Message::Ping(challenge.clone()));
            active.write_result(result)?;
            active.last_ping = Instant::now();
            active.outstanding_ping = Some((challenge, active.last_ping));
        }
        let result = active.socket.flush();
        active.write_result(result)
    }
}

impl Controller {
    fn send(&mut self, frame: ServerFrame) -> Result<(), ()> {
        let text = serde_json::to_string(&frame).map_err(|_| ())?;
        if text.len() > MAX_MESSAGE_BYTES {
            return Err(());
        }
        let result = self.socket.send(Message::Text(text));
        self.write_result(result)
    }

    fn write_result(&mut self, result: Result<(), Error>) -> Result<(), ()> {
        match result {
            Ok(()) => {
                self.blocked_since = None;
                Ok(())
            }
            Err(error) if would_block(&error) => {
                let start = self.blocked_since.get_or_insert_with(Instant::now);
                if start.elapsed() >= WRITE_TIMEOUT { Err(()) } else { Ok(()) }
            }
            Err(_) => Err(()),
        }
    }
}

fn payload_handle(value: &serde_json::Value) -> Option<u32> {
    let object = value.as_object()?;
    let (variant, payload) = object.iter().next()?;
    if object.len() != 1 {
        return None;
    }
    if variant == "Management" {
        return payload_handle(payload);
    }
    u32::try_from(payload.get("handle")?.as_u64()?).ok()
}

fn reject(socket: &mut WebSocket<DeadlineStream>, code: &'static str) {
    if let Ok(text) = serde_json::to_string(&ServerFrame::Error { code: code.to_string() }) {
        let _ = socket.send(Message::Text(text));
    }
    let _ = socket.close(None);
}
