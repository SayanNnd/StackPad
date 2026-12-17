#![allow(dead_code)]

use std::{io::Read, net::SocketAddrV4};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::blocking::Client;
use reqwest::header::{
    CONNECTION, CONTENT_LENGTH, HOST, HeaderMap, HeaderName, HeaderValue, TRANSFER_ENCODING,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

const MAX_BODY: usize = 8 * 1024 * 1024;
const BAD_REQUEST: &str = "Invalid forwarded request";
const BAD_GATEWAY: &str = "Local service unavailable";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ForwardedRequest {
    pub(super) request_id: String,
    pub(super) url: String,
    pub(super) method: String,
    headers: std::collections::HashMap<String, Value>,
    body: String,
}

pub(super) fn make_client() -> Result<Client, crate::sharing::TunnelFailure> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|_| crate::sharing::TunnelFailure::SetupUnavailable)
}

pub(super) fn reply(
    client: &Client,
    relay: SocketAddrV4,
    host: &str,
    request: ForwardedRequest,
) -> Value {
    let invalid = || json!({"type":"forwardedResponse","requestId":request.request_id,"url":request.url,"statusCode":400,"headers":{},"body":STANDARD.encode(BAD_REQUEST)});
    let failed = || json!({"type":"forwardedResponse","requestId":request.request_id,"url":request.url,"statusCode":502,"headers":{},"body":STANDARD.encode(BAD_GATEWAY)});
    let path = request.url.as_str();
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains(['\\', '#'])
        || path.chars().any(char::is_control)
    {
        return invalid();
    }
    let method = match reqwest::Method::from_bytes(request.method.as_bytes()) {
        Ok(m)
            if m != reqwest::Method::CONNECT
                && m != reqwest::Method::TRACE
                && !m.as_str().starts_with("PRI") =>
        {
            m
        }
        _ => return invalid(),
    };
    if request.body.len() > MAX_BODY.div_ceil(3) * 4 {
        return invalid();
    }
    let body = match STANDARD.decode(&request.body) {
        Ok(b) if b.len() <= MAX_BODY => b,
        _ => return invalid(),
    };
    let mut headers = HeaderMap::new();
    let mut nominated = Vec::new();
    for (key, value) in &request.headers {
        let Ok(name) = HeaderName::from_bytes(key.as_bytes()) else {
            return invalid();
        };
        let values: Vec<&Value> = value
            .as_array()
            .map(|v| v.iter().collect())
            .unwrap_or_else(|| vec![value]);
        for value in values {
            let Some(value) = value.as_str().and_then(|v| HeaderValue::from_str(v).ok()) else {
                return invalid();
            };
            headers.append(name.clone(), value);
        }
    }
    nominated.extend(
        headers
            .get_all(CONNECTION)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .filter_map(|value| HeaderName::from_bytes(value.trim().as_bytes()).ok()),
    );
    if headers.contains_key("upgrade") || nominated.iter().any(|n| n == "upgrade") {
        return invalid();
    }
    strip_hop_headers(&mut headers, &nominated);
    let url = format!("http://{relay}{path}");
    let result = (|| {
        let response = client
            .request(method, url)
            .headers(headers)
            .header(HOST, host)
            .body(body)
            .send()
            .ok()?;
        let status = response.status().as_u16();
        let mut out_headers = Map::new();
        let response_headers = response.headers();
        let nominated: Vec<HeaderName> = response_headers
            .get_all(CONNECTION)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .filter_map(|v| HeaderName::from_bytes(v.trim().as_bytes()).ok())
            .collect();
        let drop_names = hop_header_names(&nominated);
        for name in response_headers.keys() {
            if drop_names.contains(name) {
                continue;
            }
            let vals: Vec<String> = response_headers
                .get_all(name)
                .iter()
                .filter_map(|v| v.to_str().ok().map(str::to_owned))
                .collect();
            if !vals.is_empty() {
                out_headers.insert(
                    name.as_str().to_owned(),
                    if vals.len() == 1 {
                        json!(vals[0])
                    } else {
                        json!(vals)
                    },
                );
            }
        }
        let mut bytes = Vec::new();
        response
            .take((MAX_BODY + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > MAX_BODY {
            return None;
        }
        Some(
            json!({"type":"forwardedResponse","requestId":request.request_id,"url":request.url,"statusCode":status,"headers":out_headers,"body":STANDARD.encode(bytes)}),
        )
    })();
    result.unwrap_or_else(failed)
}

fn strip_hop_headers(headers: &mut HeaderMap, nominated: &[HeaderName]) {
    for name in hop_header_names(nominated) {
        headers.remove(name);
    }
}

fn hop_header_names(nominated: &[HeaderName]) -> Vec<HeaderName> {
    let mut names = vec![
        HOST,
        CONNECTION,
        CONTENT_LENGTH,
        TRANSFER_ENCODING,
        HeaderName::from_static("keep-alive"),
        HeaderName::from_static("proxy-authenticate"),
        HeaderName::from_static("proxy-authorization"),
        HeaderName::from_static("te"),
        HeaderName::from_static("trailer"),
        HeaderName::from_static("upgrade"),
    ];
    names.extend_from_slice(nominated);
    names
}

#[cfg(test)]
#[path = "../../../../tests/support/share_tunnelmole_http_cases.rs"]
mod tests;
