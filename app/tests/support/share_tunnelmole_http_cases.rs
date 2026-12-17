use super::{ForwardedRequest, make_client, reply};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::time::Duration;

fn request(url: &str, headers: Value) -> ForwardedRequest {
    serde_json::from_value(json!({
        "requestId": "case-1",
        "url": url,
        "method": "POST",
        "headers": headers,
        "body": STANDARD.encode("request-marker")
    }))
    .expect("parse forwarded request")
}

fn response_headers(value: &Value) -> &Value {
    value.get("headers").expect("response headers")
}

fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set bounded read timeout");
    let mut bytes = Vec::new();
    let mut chunk = [0; 1024];
    loop {
        let count = stream.read(&mut chunk).expect("read proxy request");
        assert_ne!(count, 0, "proxy closed before request completed");
        bytes.extend_from_slice(&chunk[..count]);
        let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&bytes[..end]);
        let length = headers
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().expect("content length"))
            })
            .unwrap_or(0);
        if bytes.len() >= end + 4 + length {
            return bytes;
        }
    }
}

fn fixture(response: &'static [u8]) -> (SocketAddrV4, std::thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind localhost fixture");
    listener
        .set_nonblocking(false)
        .expect("blocking fixture listener");
    let address = match listener.local_addr().expect("fixture address") {
        std::net::SocketAddr::V4(address) => address,
        _ => unreachable!(),
    };
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept local proxy request");
        let received = read_request(&mut stream);
        stream.write_all(response).expect("write fixture response");
        received
    });
    (address, worker)
}

#[test]
fn relays_path_body_and_host_while_stripping_hop_by_hop_headers() {
    let (relay, worker) = fixture(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\nKeep-Alive: timeout=5\r\nProxy-Authenticate: Basic realm=local\r\nTE: trailers\r\nX-Reply: response-marker\r\n\r\nok");
    let result = reply(
        &make_client().expect("client"),
        relay,
        "validated.local:4321",
        request(
            "/relay/path?case=marker",
            json!({
                "Host": "untrusted.invalid",
                "Connection": ["x-do-not-forward"],
                "X-Do-Not-Forward": "secret-marker",
                "Keep-Alive": "timeout=5",
                "Proxy-Authenticate": "Basic realm=local",
                "TE": "trailers",
                "X-Request": "request-marker"
            }),
        ),
    );
    let received = worker.join().expect("fixture worker");
    let headers_end = received
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("headers");
    let headers = String::from_utf8_lossy(&received[..headers_end]).to_ascii_lowercase();
    assert!(
        headers.starts_with("post /relay/path?case=marker http/1.1\r\n"),
        "{headers}"
    );
    assert!(
        headers.contains("host: validated.local:4321\r\n"),
        "{headers}"
    );
    assert!(
        headers.contains("x-request: request-marker\r\n"),
        "{headers}"
    );
    for forbidden in [
        "x-do-not-forward:",
        "keep-alive:",
        "proxy-authenticate:",
        "te:",
    ] {
        assert!(
            !headers.contains(forbidden),
            "unexpected {forbidden} in {headers}"
        );
    }
    assert!(received.ends_with(b"request-marker"));
    let response = response_headers(&result);
    assert_eq!(response["x-reply"], "response-marker");
    for forbidden in ["keep-alive", "proxy-authenticate", "te"] {
        assert!(
            response.get(forbidden).is_none(),
            "response retained {forbidden}"
        );
    }
    assert_eq!(
        STANDARD
            .decode(result["body"].as_str().expect("body"))
            .expect("decode body"),
        b"ok"
    );
}

#[test]
fn rejects_network_and_absolute_paths_without_connecting() {
    for path in ["//localhost/forbidden", "http://localhost/forbidden"] {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind localhost fixture");
        let relay = match listener.local_addr().expect("fixture address") {
            std::net::SocketAddr::V4(address) => address,
            _ => unreachable!(),
        };
        let result = reply(
            &make_client().expect("client"),
            relay,
            "validated.local",
            request(path, json!({})),
        );
        assert_eq!(result["statusCode"], 400, "path {path}");
        assert!(listener.set_nonblocking(true).is_ok());
        assert!(
            listener.accept().is_err(),
            "invalid path connected to fixture: {path}"
        );
    }
}
