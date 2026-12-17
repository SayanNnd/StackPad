use super::{AddressError, local_origin, public_preview_url};
#[test]
fn local_origin_accepts_loopback_ipv4_root() {
    for input in ["http://127.0.0.1:5173", "http://127.0.0.1:5173/"] {
        let origin = local_origin(input).expect("valid local origin");
        assert_eq!(origin.first_candidate().to_string(), "127.0.0.1:5173");
        assert_eq!(origin.to_string(), "127.0.0.1:5173");
        assert_eq!(origin.ipv4_fallback(), None);
    }
}

#[test]
fn local_origin_accepts_explicit_localhost_and_ipv6_loopback() {
    let localhost = local_origin("http://localhost:5173").unwrap();
    assert_eq!(localhost.first_candidate().to_string(), "[::1]:5173");
    assert_eq!(
        localhost.ipv4_fallback().unwrap().to_string(),
        "127.0.0.1:5173"
    );
    assert_eq!(localhost.to_string(), "localhost:5173");

    let ipv6 = local_origin("http://[::1]:5173").unwrap();
    assert_eq!(ipv6.first_candidate().to_string(), "[::1]:5173");
    assert_eq!(ipv6.ipv4_fallback(), None);
    assert_eq!(ipv6.to_string(), "[::1]:5173");
}

#[test]
fn local_origin_rejects_invalid_addresses() {
    for input in [
        "",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "http://127.0.0.1:65536",
        "http://localhost.evil:5173",
        "http://LOCALHOST:5173",
        "http://127.0.0.1:5173/extra/",
        "http://[::ffff:127.0.0.1]:5173",
        "http://[::1%25eth0]:5173",
        "http://127.0.0.2:5173",
        "https://127.0.0.1:5173",
        "http://127.0.0.1:5173/path",
        "http://127.0.0.1:5173?x",
        "http://127.0.0.1:5173#x",
        "http://user@127.0.0.1:5173",
        " http://127.0.0.1:5173",
        "http://127.0.0.1:5173\n",
    ] {
        assert_eq!(
            local_origin(input),
            Err(AddressError::LocalOrigin),
            "{input:?}"
        );
    }
}

#[test]
fn public_preview_url_accepts_one_provider_label() {
    for input in [
        "https://preview.trycloudflare.com",
        "https://preview.trycloudflare.com/",
        "https://a-1.trycloudflare.com",
        &format!("https://{}.trycloudflare.com", "a".repeat(63)),
    ] {
        assert_eq!(public_preview_url(input), Ok(input));
    }
}

#[test]
fn public_preview_url_accepts_one_tunnelmole_label() {
    for input in [
        "https://preview.tunnelmole.net",
        "https://preview.tunnelmole.net/",
        "https://a-1.tunnelmole.net",
    ] {
        assert_eq!(public_preview_url(input), Ok(input));
    }
}

#[test]
fn public_preview_url_rejects_invalid_urls() {
    for input in [
        "http://preview.trycloudflare.com",
        "https://trycloudflare.com",
        "https://a.b.trycloudflare.com",
        "https://preview.trycloudflare.com.evil.test",
        "https://eviltrycloudflare.com",
        "https://-bad.trycloudflare.com",
        "https://bad-.trycloudflare.com",
        &format!("https://{}.trycloudflare.com", "a".repeat(64)),
        "https://UPPER.trycloudflare.com",
        "https://é.trycloudflare.com",
        "https://user@preview.trycloudflare.com",
        "https://preview.trycloudflare.com:443",
        "https://preview.trycloudflare.com/path",
        "https://preview.trycloudflare.com?x",
        "https://preview.trycloudflare.com#x",
        " https://preview.trycloudflare.com",
        "https://preview.trycloudflare.com\n",
        "http://preview.tunnelmole.net",
        "https://tunnelmole.net",
        "https://a.b.tunnelmole.net",
        "https://preview.tunnelmole.net.evil.test",
        "https://eviltunnelmole.net",
        "https://-bad.tunnelmole.net",
        "https://bad-.tunnelmole.net",
        "https://UPPER.tunnelmole.net",
        "https://user@preview.tunnelmole.net",
        "https://preview.tunnelmole.net:443",
        "https://preview.tunnelmole.net/path",
        "https://preview.tunnelmole.net?x",
        "https://preview.tunnelmole.net#x",
        " https://preview.tunnelmole.net",
        "https://preview.tunnelmole.net\n",
    ] {
        assert_eq!(
            public_preview_url(input),
            Err(AddressError::PublicPreviewUrl),
            "{input:?}"
        );
    }
}
