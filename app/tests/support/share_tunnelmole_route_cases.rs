use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::Duration,
};

use super::{RouteProof, Worker, route_request};
use crate::sharing::{
    ActiveTunnel, TunnelFailure,
    provider::tunnelmole::{ActiveTunnelMole, EndpointLookup},
    relay::OriginRelay,
};

const TIMEOUT: Duration = Duration::from_secs(2);
const MARKER: &str = "route-proof-marker";

fn worker(alive: bool) -> Worker {
    let (_endpoint_tx, endpoint) = mpsc::sync_channel(1);
    Worker {
        endpoint,
        stop: Arc::new(AtomicBool::new(false)),
        allow: Arc::new(AtomicBool::new(false)),
        alive: Arc::new(AtomicBool::new(alive)),
        socket: Arc::new(std::sync::Mutex::new(None)),
        thread: None,
        route: RouteProof {
            path: "/synthetic-path".to_owned(),
            marker: "synthetic-marker".to_owned(),
            result: None,
            started: false,
        },
    }
}

fn tunnel(live: bool, alive: bool, deadline: std::time::Instant) -> ActiveTunnelMole {
    ActiveTunnelMole {
        worker: worker(alive),
        relay: OriginRelay::bind(Box::new(|_| true)).unwrap(),
        lookup: EndpointLookup::default(),
        endpoint: None,
        live,
        candidate: "127.0.0.1:1".parse().unwrap(),
        fallback: None,
        probe: None,
        probe_deadline: None,
        deadline,
        belongs: Arc::new(|_| true),
    }
}

fn response_server(response: String) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request).unwrap();
        stream.write_all(response.as_bytes()).unwrap();
    });
    (format!("http://{address}/proof"), server)
}

fn status_body(status: &str, headers: &str, body: &[u8]) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        String::from_utf8_lossy(body)
    )
}

fn check(url: String) -> bool {
    let (tx, rx) = mpsc::channel();
    route_request(url, MARKER.to_owned(), TIMEOUT, tx);
    rx.recv_timeout(TIMEOUT).expect("route result is bounded")
}

#[test]
fn accepts_only_200_with_exact_expected_bytes() {
    let (url, server) = response_server(status_body("200 OK", "", MARKER.as_bytes()));
    assert!(check(url));
    server.join().unwrap();
}

#[test]
fn rejects_a_different_marker() {
    let (url, server) = response_server(status_body("200 OK", "", b"wrong-marker"));
    assert!(!check(url));
    server.join().unwrap();
}

#[test]
fn rejects_extra_suffix_and_oversized_body() {
    for body in [
        format!("{MARKER}x").into_bytes(),
        format!("{MARKER}{}", "x".repeat(16 * 1024)).into_bytes(),
    ] {
        let (url, server) = response_server(status_body("200 OK", "", &body));
        assert!(!check(url));
        server.join().unwrap();
    }
}

#[test]
fn rejects_redirect_without_connecting_to_its_target() {
    let target = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    target.set_nonblocking(true).unwrap();
    let target_address = target.local_addr().unwrap();
    let redirect = format!("Location: http://{target_address}/proof\r\n");
    let (url, server) = response_server(status_body("302 Found", &redirect, MARKER.as_bytes()));

    assert!(!check(url));
    server.join().unwrap();
    assert!(
        matches!(target.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

#[test]
fn successful_route_proof_stays_true_while_origin_proof_is_pending() {
    let (proof_tx, proof_rx) = mpsc::channel();
    proof_tx.send(true).unwrap();
    let (_endpoint_tx, endpoint) = mpsc::sync_channel(1);
    let mut worker = Worker {
        endpoint,
        stop: Arc::new(AtomicBool::new(false)),
        allow: Arc::new(AtomicBool::new(false)),
        alive: Arc::new(AtomicBool::new(true)),
        socket: Arc::new(std::sync::Mutex::new(None)),
        thread: None,
        route: RouteProof {
            path: "/synthetic-path".to_owned(),
            marker: "synthetic-marker".to_owned(),
            result: Some(proof_rx),
            started: true,
        },
    };

    assert!(
        worker
            .check_public_route("https://example.invalid/", std::time::Instant::now())
            .unwrap()
    );
    assert!(
        worker
            .check_public_route("https://example.invalid/", std::time::Instant::now())
            .unwrap()
    );
}

#[test]
fn live_tunnel_with_live_worker_survives_expired_startup_deadline() {
    let mut tunnel = tunnel(true, true, std::time::Instant::now());
    assert_eq!(tunnel.poll(), Ok(None));
}

#[test]
fn pending_tunnel_fails_after_expired_startup_deadline() {
    let mut tunnel = tunnel(false, true, std::time::Instant::now());
    assert_eq!(tunnel.poll(), Err(TunnelFailure::StartupFailed));
}

#[test]
fn live_tunnel_fails_when_worker_is_dead() {
    let mut tunnel = tunnel(true, false, std::time::Instant::now());
    assert_eq!(tunnel.poll(), Err(TunnelFailure::StartupFailed));
}
