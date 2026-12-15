use super::{TunnelFailure, verify_public_addresses};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const PUBLIC_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(104, 16, 1, 1));
const PUBLIC_V6: IpAddr = IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 1));

#[test]
fn accepts_public_ipv4() {
    assert_eq!(verify_public_addresses([PUBLIC_V4]), Ok(()));
}

#[test]
fn accepts_public_ipv6() {
    assert_eq!(verify_public_addresses([PUBLIC_V6]), Ok(()));
}

#[test]
fn accepts_mixed_public_address_families() {
    assert_eq!(verify_public_addresses([PUBLIC_V4, PUBLIC_V6]), Ok(()));
}

#[test]
fn rejects_empty_answers() {
    assert_eq!(
        verify_public_addresses([]),
        Err(TunnelFailure::InvalidEndpoint)
    );
}

#[test]
fn accepts_exactly_32_records() {
    assert_eq!(verify_public_addresses([PUBLIC_V4; 32]), Ok(()));
}

#[test]
fn rejects_lazy_repeated_answers_at_record_33() {
    let mut consumed = 0;
    let answers = std::iter::repeat_with(|| {
        consumed += 1;
        assert!(consumed <= 33, "read past the 33rd record");
        PUBLIC_V4
    });

    assert_eq!(
        verify_public_addresses(answers),
        Err(TunnelFailure::InvalidEndpoint)
    );
    assert_eq!(consumed, 33);
}

#[test]
fn rejects_mixed_public_and_local_answers_without_exposing_addresses() {
    let local_v4 = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let local_v6 = IpAddr::V6(Ipv6Addr::LOCALHOST);
    for answers in [
        [PUBLIC_V4, local_v4],
        [local_v4, PUBLIC_V4],
        [PUBLIC_V4, local_v6],
        [PUBLIC_V6, local_v4],
    ] {
        let failure = verify_public_addresses(answers).unwrap_err();
        assert_eq!(failure, TunnelFailure::InvalidEndpoint);
        assert_eq!(failure.code(), "share_invalid_endpoint");
    }
}

#[test]
fn rejects_non_public_ipv4() {
    for input in [
        "0.0.0.0",         // unspecified
        "0.255.255.255",   // 0/8
        "10.1.2.3",        // private
        "172.31.255.254",  // private
        "192.168.1.2",     // private
        "127.255.0.1",     // loopback
        "169.254.1.2",     // link-local
        "100.127.255.254", // carrier-grade NAT
        "198.19.255.254",  // benchmarking
        "192.0.2.1",       // documentation
        "198.51.100.1",    // documentation
        "203.0.113.1",     // documentation
        "192.0.0.1",       // IETF protocol assignments
        "240.0.0.1",       // reserved
        "224.0.0.1",       // multicast
        "255.255.255.255", // broadcast
    ] {
        let address = input.parse::<IpAddr>().unwrap();
        assert_eq!(
            verify_public_addresses([address]),
            Err(TunnelFailure::InvalidEndpoint),
            "{input}"
        );
    }
}

#[test]
fn rejects_non_public_ipv6() {
    for input in [
        "::",                // unspecified
        "::1",               // loopback
        "::ffff:104.16.1.1", // IPv4-mapped public
        "::ffff:127.0.0.1",  // IPv4-mapped loopback
        "fe80::1",           // link-local
        "fc00::1",           // unique local
        "fd00::1",           // unique local
        "ff0e::1",           // multicast
        "2001:db8::1",       // documentation
        "3fff::1",           // documentation
        "3fff:fff::1",       // documentation, upper end of /20
        "2002:6810:101::1",  // 6to4 transition
        "100::1",            // discard-only, outside global unicast
        "4000::1",           // outside global unicast
    ] {
        let address = input.parse::<IpAddr>().unwrap();
        assert_eq!(
            verify_public_addresses([address]),
            Err(TunnelFailure::InvalidEndpoint),
            "{input}"
        );
    }
}
