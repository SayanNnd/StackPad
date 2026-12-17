#![allow(dead_code)]

use std::{
    io,
    net::{SocketAddrV4, TcpStream, ToSocketAddrs},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::json;
use tungstenite::{Message, client_tls_with_config};

use super::http_proxy::{self, ForwardedRequest};
use crate::sharing::TunnelFailure;

const SERVICE: &str = "service.tunnelmole.com";
const PORT: u16 = 8083;
const WSS: &str = "wss://service.tunnelmole.com:8083";
const LIMIT: usize = 12 * 1024 * 1024;

pub(super) struct Worker {
    endpoint: Receiver<Result<String, TunnelFailure>>,
    stop: Arc<AtomicBool>,
    allow: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    socket: Arc<std::sync::Mutex<Option<TcpStream>>>,
    thread: Option<JoinHandle<()>>,
    route: RouteProof,
}

struct RouteProof {
    path: String,
    marker: String,
    result: Option<Receiver<bool>>,
    started: bool,
}

impl Worker {
    pub(super) fn start(
        relay: SocketAddrV4,
        host: String,
        deadline: Instant,
    ) -> Result<Self, TunnelFailure> {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|_| TunnelFailure::SetupUnavailable)?;
        let id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(id);
        let id = id[..21].to_owned();
        let mut route_path = [0u8; 32];
        let mut route_marker = [0u8; 32];
        getrandom::fill(&mut route_path).map_err(|_| TunnelFailure::SetupUnavailable)?;
        getrandom::fill(&mut route_marker).map_err(|_| TunnelFailure::SetupUnavailable)?;
        let route = RouteProof {
            path: format!(
                "/_stackpad-{}",
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(route_path)
            ),
            marker: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(route_marker),
            result: None,
            started: false,
        };
        let (tx, endpoint) = mpsc::sync_channel(2);
        let stop = Arc::new(AtomicBool::new(false));
        let allow = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let socket = Arc::new(std::sync::Mutex::new(None));
        let (s, a, l, raw) = (stop.clone(), allow.clone(), alive.clone(), socket.clone());
        let proof_path = route.path.clone();
        let proof_marker = route.marker.clone();
        let thread = thread::Builder::new()
            .name("tunnelmole-wire".into())
            .spawn(move || {
                let result = run(
                    relay,
                    host,
                    deadline,
                    (id, proof_path, proof_marker),
                    &tx,
                    Controls {
                        stop: &s,
                        allow: &a,
                        socket: &raw,
                    },
                );
                if let Err(error) = result {
                    let _ = tx.send(Err(error));
                }
                l.store(false, Ordering::Release);
            })
            .map_err(|_| TunnelFailure::SetupUnavailable)?;
        Ok(Self {
            endpoint,
            stop,
            allow,
            alive,
            socket,
            thread: Some(thread),
            route,
        })
    }

    pub(super) fn take_endpoint(&self) -> Result<Option<String>, TunnelFailure> {
        match self.endpoint.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(TunnelFailure::StartupFailed),
        }
    }

    pub(super) fn allow_requests(&self) {
        self.allow.store(true, Ordering::Release);
    }

    pub(super) fn check_public_route(
        &mut self,
        validated_endpoint: &str,
        deadline: Instant,
    ) -> Result<bool, TunnelFailure> {
        if !self.route.started {
            self.route.started = true;
            let (tx, rx) = mpsc::channel();
            self.route.result = Some(rx);
            let url = format!(
                "{}{}",
                validated_endpoint.trim_end_matches('/'),
                self.route.path
            );
            let marker = self.route.marker.clone();
            let timeout = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(4));
            if thread::Builder::new()
                .name("tunnelmole-route-proof".into())
                .spawn(move || route_request(url, marker, timeout, tx))
                .is_err()
            {
                self.route.result = None;
                return Err(TunnelFailure::StartupFailed);
            }
        }
        let Some(result) = self.route.result.as_ref() else {
            return Ok(true);
        };
        match result.try_recv() {
            Ok(true) => {
                self.route.result = None;
                Ok(true)
            }
            Ok(false) | Err(TryRecvError::Disconnected) => Err(TunnelFailure::StartupFailed),
            Err(TryRecvError::Empty) => Ok(false),
        }
    }

    pub(super) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(guard) = self.socket.lock()
            && let Some(socket) = guard.as_ref()
        {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        // DNS lookup is synchronous in the worker; never make Drop wait for it.
        let _ = self.thread.take();
    }
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Incoming {
    #[serde(rename = "hostnameAssigned")]
    HostnameAssigned { hostname: String },
    #[serde(rename = "forwardedRequest")]
    ForwardedRequest(ForwardedRequest),
}

struct Controls<'a> {
    stop: &'a AtomicBool,
    allow: &'a AtomicBool,
    socket: &'a std::sync::Mutex<Option<TcpStream>>,
}

fn run(
    relay: SocketAddrV4,
    host: String,
    deadline: Instant,
    (id, route_path, route_marker): (String, String, String),
    tx: &mpsc::SyncSender<Result<String, TunnelFailure>>,
    controls: Controls<'_>,
) -> Result<(), TunnelFailure> {
    let Controls {
        stop,
        allow,
        socket: raw,
    } = controls;
    if stopped(stop, deadline) {
        return Err(TunnelFailure::StartupFailed);
    }
    let addresses = (SERVICE, PORT)
        .to_socket_addrs()
        .map_err(|_| TunnelFailure::StartupFailed)?;
    if stopped(stop, deadline) {
        return Err(TunnelFailure::StartupFailed);
    }
    let mut stream = None;
    for address in addresses {
        if stopped(stop, deadline) {
            return Err(TunnelFailure::StartupFailed);
        }
        if let Ok(s) =
            TcpStream::connect_timeout(&address, deadline.saturating_duration_since(Instant::now()))
        {
            stream = Some(s);
            break;
        }
    }
    let stream = stream.ok_or(TunnelFailure::StartupFailed)?;
    if stopped(stop, deadline) {
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return Err(TunnelFailure::StartupFailed);
    }
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|_| TunnelFailure::StartupFailed)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| TunnelFailure::StartupFailed)?;
    let cloned = stream
        .try_clone()
        .map_err(|_| TunnelFailure::StartupFailed)?;
    if let Ok(mut slot) = raw.lock() {
        *slot = Some(cloned);
    }
    if stopped(stop, deadline) {
        return Err(TunnelFailure::StartupFailed);
    }
    let mut config = tungstenite::protocol::WebSocketConfig::default();
    config.max_message_size = Some(LIMIT);
    config.max_frame_size = Some(LIMIT);
    let (mut ws, _) = client_tls_with_config(WSS, stream, Some(config), None)
        .map_err(|_| TunnelFailure::StartupFailed)?;
    if stopped(stop, deadline) {
        return Err(TunnelFailure::StartupFailed);
    }
    ws.send(Message::Text(json!({"type":"initialise","clientId":id,"connectionInfo":{"isCli":false,"isNpm":false,"nodeVersion":""}}).to_string().into())).map_err(|_| TunnelFailure::StartupFailed)?;
    let client = http_proxy::make_client()?;
    let mut assigned = false;
    loop {
        if stop.load(Ordering::Acquire) {
            let _ = ws.close(None);
            return Ok(());
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                let value: serde_json::Value =
                    serde_json::from_str(&text).map_err(|_| TunnelFailure::StartupFailed)?;
                let message: Incoming =
                    serde_json::from_value(value).map_err(|_| TunnelFailure::StartupFailed)?;
                match message {
                    Incoming::HostnameAssigned { hostname } => {
                        if assigned {
                            return Err(TunnelFailure::InvalidEndpoint);
                        }
                        assigned = true;
                        let url = validate_hostname(&hostname)?;
                        tx.send(Ok(url)).map_err(|_| TunnelFailure::StartupFailed)?;
                    }
                    Incoming::ForwardedRequest(request) => {
                        if assigned && request.method == "GET" && request.url == route_path {
                            let response = serde_json::json!({"type":"forwardedResponse","requestId":request.request_id,"url":request.url,"statusCode":200,"headers":{"cache-control":"no-store","content-type":"text/plain"},"body":base64::engine::general_purpose::STANDARD.encode(route_marker.as_bytes())});
                            if !stop.load(Ordering::Acquire) {
                                ws.send(Message::Text(response.to_string().into()))
                                    .map_err(|_| TunnelFailure::StartupFailed)?;
                            }
                        } else if assigned
                            && allow.load(Ordering::Acquire)
                            && !stop.load(Ordering::Acquire)
                        {
                            let response = http_proxy::reply(&client, relay, &host, request);
                            if !stop.load(Ordering::Acquire) {
                                ws.send(Message::Text(response.to_string().into()))
                                    .map_err(|_| TunnelFailure::StartupFailed)?;
                            }
                        }
                    }
                }
            }
            Ok(Message::Ping(data)) => ws
                .send(Message::Pong(data))
                .map_err(|_| TunnelFailure::StartupFailed)?,
            Ok(Message::Close(_)) => {
                return Err(TunnelFailure::StartupFailed);
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(tungstenite::Error::Io(_)) => {
                return Err(TunnelFailure::StartupFailed);
            }
            Err(tungstenite::Error::Protocol(_)) => {
                return Err(TunnelFailure::StartupFailed);
            }
            Err(_) => {
                return Err(TunnelFailure::StartupFailed);
            }
        }
    }
}

fn route_request(url: String, marker: String, timeout: Duration, tx: Sender<bool>) {
    use std::io::Read;
    let valid = (|| {
        if timeout.is_zero() {
            return None;
        }
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()
            .ok()?;
        let response = client.get(url).send().ok()?;
        if response.status() != reqwest::StatusCode::OK {
            return None;
        }
        let mut body = Vec::new();
        response
            .take((marker.len() + 1) as u64)
            .read_to_end(&mut body)
            .ok()?;
        Some(body == marker.as_bytes())
    })()
    .unwrap_or(false);
    let _ = tx.send(valid);
}

fn stopped(stop: &AtomicBool, deadline: Instant) -> bool {
    stop.load(Ordering::Acquire) || Instant::now() >= deadline
}

fn validate_hostname(value: &str) -> Result<String, TunnelFailure> {
    let hostname = value.strip_prefix("https://").unwrap_or(value);
    let hostname = hostname.strip_suffix('/').unwrap_or(hostname);
    if hostname.contains('/') || hostname.contains(['?', '#', '@', ':']) {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    let label = hostname
        .strip_suffix(".tunnelmole.net")
        .ok_or(TunnelFailure::InvalidEndpoint)?;
    if label.is_empty()
        || label.contains('.')
        || label.len() > 63
        || !(label.as_bytes()[0].is_ascii_lowercase() || label.as_bytes()[0].is_ascii_digit())
        || !(label.as_bytes()[label.len() - 1].is_ascii_lowercase()
            || label.as_bytes()[label.len() - 1].is_ascii_digit())
        || !label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    Ok(format!("https://{hostname}/"))
}

#[cfg(test)]
#[path = "../../../../tests/support/share_tunnelmole_route_cases.rs"]
mod route_cases;
