use super::super::super::lookup::LookupProof;
use super::{IpAddr, TunnelFailure, resolve_with};
use super::{WireOutcome, resolve_wire_with};
use std::net::{Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::NetworkManagement::Dns::{
    DNS_QUERY_NO_HOSTS_FILE, DNS_QUERY_NO_LOCAL_NAME, DNS_QUERY_NO_MULTICAST, DNS_QUERY_NO_NETBT,
    DNS_QUERY_TREAT_AS_FQDN, DNS_QUERY_WIRE_ONLY, DNS_TYPE_A, DNS_TYPE_AAAA,
};

const HOST: &str = "test-share-7.trycloudflare.com";
const ROOTED_HOST: &str = "test-share-7.trycloudflare.com.";
const REQUIRED_FLAGS: u32 = DNS_QUERY_WIRE_ONLY
    | DNS_QUERY_TREAT_AS_FQDN
    | DNS_QUERY_NO_LOCAL_NAME
    | DNS_QUERY_NO_HOSTS_FILE
    | DNS_QUERY_NO_NETBT
    | DNS_QUERY_NO_MULTICAST;
const PUBLIC_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(104, 16, 1, 1));
const PUBLIC_V6: IpAddr = IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 1));
const PRIVATE_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3));
const PRIVATE_V6: IpAddr = IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1));

fn wire_resolve(
    v4: Result<WireOutcome, TunnelFailure>,
    v6: Result<WireOutcome, TunnelFailure>,
    local: Vec<IpAddr>,
) -> (Result<LookupProof, TunnelFailure>, Vec<u16>, bool) {
    let mut v4 = Some(v4);
    let mut v6 = Some(v6);
    let mut queries = Vec::new();
    let mut enumerated = false;
    let result = resolve_wire_with(
        HOST,
        |host, kind, flags| {
            assert_eq!(host, ROOTED_HOST);
            assert_eq!(flags, REQUIRED_FLAGS);
            queries.push(kind);
            match kind {
                DNS_TYPE_A => v4.take().expect("duplicate A query"),
                DNS_TYPE_AAAA => v6.take().expect("duplicate AAAA query"),
                _ => panic!("unexpected record type {kind}"),
            }
        },
        || {
            enumerated = true;
            Ok(local)
        },
    );
    queries.sort_unstable();
    (result, queries, enumerated)
}

#[test]
fn wire_both_name_not_found_are_retryable_without_local_probe() {
    let (result, queries, local) = wire_resolve(
        Ok(WireOutcome::NameNotFound),
        Ok(WireOutcome::NameNotFound),
        vec![],
    );
    assert_eq!(result, Ok(LookupProof::NameNotFound));
    assert_eq!(queries, [DNS_TYPE_A, DNS_TYPE_AAAA]);
    assert!(!local);
}

#[test]
fn wire_mixed_nxdomain_and_global_answers_are_retryable_after_local_probe() {
    for public_v4 in [true, false] {
        let outcomes = || {
            if public_v4 {
                (
                    Ok(WireOutcome::Addresses(vec![PUBLIC_V4])),
                    Ok(WireOutcome::NameNotFound),
                )
            } else {
                (
                    Ok(WireOutcome::NameNotFound),
                    Ok(WireOutcome::Addresses(vec![PUBLIC_V6])),
                )
            }
        };
        let (result, queries, enumerated) = wire_resolve(outcomes().0, outcomes().1, vec![]);
        assert_eq!(result, Ok(LookupProof::NameNotFound));
        assert_eq!(queries, [DNS_TYPE_A, DNS_TYPE_AAAA]);
        assert!(enumerated, "local interfaces were not checked");

        assert_eq!(
            wire_resolve(outcomes().0, outcomes().1, vec![PUBLIC_V4, PUBLIC_V6]).0,
            Err(TunnelFailure::InvalidEndpoint),
            "local address collision was accepted"
        );
    }
}

#[test]
fn wire_mixed_nxdomain_with_invalid_answers_errors_and_empty_answers_is_terminal() {
    for (v4, v6) in [
        (
            Ok(WireOutcome::NameNotFound),
            Err(TunnelFailure::StartupFailed),
        ),
        (
            Err(TunnelFailure::StartupFailed),
            Ok(WireOutcome::NameNotFound),
        ),
        (
            Ok(WireOutcome::Addresses(vec![])),
            Ok(WireOutcome::Addresses(vec![])),
        ),
        (
            Ok(WireOutcome::Addresses(vec![PRIVATE_V4])),
            Ok(WireOutcome::Addresses(vec![PUBLIC_V6])),
        ),
        (
            Ok(WireOutcome::Addresses(vec![PUBLIC_V4])),
            Ok(WireOutcome::Addresses(vec![PRIVATE_V6])),
        ),
        (
            Ok(WireOutcome::Addresses(vec![PRIVATE_V4])),
            Ok(WireOutcome::NameNotFound),
        ),
        (
            Ok(WireOutcome::NameNotFound),
            Ok(WireOutcome::Addresses(vec![PRIVATE_V6])),
        ),
        (
            Ok(WireOutcome::Addresses(vec![PUBLIC_V6])),
            Ok(WireOutcome::NameNotFound),
        ),
        (
            Ok(WireOutcome::NameNotFound),
            Ok(WireOutcome::Addresses(vec![PUBLIC_V4])),
        ),
        (
            Ok(WireOutcome::Addresses(vec![])),
            Ok(WireOutcome::NameNotFound),
        ),
        (
            Ok(WireOutcome::NameNotFound),
            Ok(WireOutcome::Addresses(vec![])),
        ),
    ] {
        assert_eq!(
            wire_resolve(v4, v6, vec![]).0,
            Err(TunnelFailure::InvalidEndpoint)
        );
    }
}

#[test]
fn wire_no_records_with_public_opposite_requires_local_check() {
    for (v4, v6, local) in [
        (vec![PUBLIC_V4], vec![], PUBLIC_V4),
        (vec![], vec![PUBLIC_V6], PUBLIC_V6),
    ] {
        let (result, queries, enumerated) = wire_resolve(
            Ok(WireOutcome::Addresses(v4.clone())),
            Ok(WireOutcome::Addresses(v6.clone())),
            vec![],
        );
        assert_eq!(result, Ok(LookupProof::Verified));
        assert_eq!(queries, [DNS_TYPE_A, DNS_TYPE_AAAA]);
        assert!(enumerated);
        let (result, _, enumerated) = wire_resolve(
            Ok(WireOutcome::Addresses(v4)),
            Ok(WireOutcome::Addresses(v6)),
            vec![local],
        );
        assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
        assert!(enumerated);
    }
}

type Answers = Result<Vec<IpAddr>, TunnelFailure>;

fn resolve(
    lookup_v4: Answers,
    lookup_v6: Answers,
    local: Answers,
) -> (Result<(), TunnelFailure>, Vec<u16>, bool) {
    let mut queries = Vec::new();
    let mut enumerated = false;
    let result = resolve_with(
        HOST,
        |host, record_type, flags| {
            assert_eq!(host, ROOTED_HOST);
            assert_eq!(flags & REQUIRED_FLAGS, REQUIRED_FLAGS);
            queries.push(record_type);
            match record_type {
                DNS_TYPE_A => lookup_v4.clone(),
                DNS_TYPE_AAAA => lookup_v6.clone(),
                _ => panic!("unexpected DNS record type {record_type}"),
            }
        },
        || {
            enumerated = true;
            local
        },
    );
    queries.sort_unstable();
    (result, queries, enumerated)
}

fn assert_public(v4: Vec<IpAddr>, v6: Vec<IpAddr>) {
    let (result, queries, enumerated) = resolve(Ok(v4), Ok(v6), Ok(vec![PRIVATE_V4, PRIVATE_V6]));
    assert_eq!(result, Ok(()));
    assert_eq!(queries, [DNS_TYPE_A, DNS_TYPE_AAAA]);
    assert!(enumerated, "local interfaces were not checked");
}

#[test]
fn accepts_public_ipv4_when_aaaa_has_no_records() {
    assert_public(vec![PUBLIC_V4], vec![]);
}

#[test]
fn accepts_public_ipv6_when_a_has_no_records() {
    assert_public(vec![], vec![PUBLIC_V6]);
}

#[test]
fn accepts_public_addresses_from_both_families() {
    assert_public(vec![PUBLIC_V4], vec![PUBLIC_V6]);
}

#[test]
fn rejects_mixed_public_and_private_answers() {
    for (v4, v6, private_record) in [
        (PUBLIC_V4, PRIVATE_V6, DNS_TYPE_AAAA),
        (PRIVATE_V4, PUBLIC_V6, DNS_TYPE_A),
    ] {
        let (result, queries, _) = resolve(Ok(vec![v4]), Ok(vec![v6]), Ok(vec![]));
        assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
        assert!(
            queries.contains(&private_record),
            "private answer was not queried"
        );
    }
}

#[test]
fn rejects_global_looking_ipv4_assigned_to_a_local_interface() {
    let (result, queries, enumerated) = resolve(
        Ok(vec![PUBLIC_V4]),
        Ok(vec![PUBLIC_V6]),
        Ok(vec![PUBLIC_V4]),
    );
    assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
    assert!(enumerated, "local IPv4 was not read");
    assert!(
        queries.contains(&DNS_TYPE_A),
        "matching IPv4 answer was not queried"
    );
}

#[test]
fn rejects_global_looking_ipv6_assigned_to_a_local_interface() {
    let (result, queries, enumerated) = resolve(
        Ok(vec![PUBLIC_V4]),
        Ok(vec![PUBLIC_V6]),
        Ok(vec![PUBLIC_V6]),
    );
    assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
    assert!(enumerated, "local IPv6 was not read");
    assert!(
        queries.contains(&DNS_TYPE_AAAA),
        "matching IPv6 answer was not queried"
    );
}

#[test]
fn rejects_query_failure_even_when_the_other_family_is_public() {
    let failure = Err(TunnelFailure::StartupFailed);
    for (v4, v6, failing_record) in [
        (Ok(vec![PUBLIC_V4]), failure.clone(), DNS_TYPE_AAAA),
        (failure, Ok(vec![PUBLIC_V6]), DNS_TYPE_A),
    ] {
        let (result, queries, _) = resolve(v4, v6, Ok(vec![]));
        assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
        assert!(
            queries.contains(&failing_record),
            "failing record type {failing_record} was not queried"
        );
    }
}

#[test]
fn rejects_interface_enumeration_failure_with_public_answers() {
    let (result, _, enumerated) = resolve(
        Ok(vec![PUBLIC_V4]),
        Ok(vec![PUBLIC_V6]),
        Err(TunnelFailure::StartupFailed),
    );
    assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
    assert!(
        enumerated,
        "failing interface enumeration was not attempted"
    );
}

#[test]
fn rejects_empty_answers_from_both_families() {
    let (result, queries, _) = resolve(Ok(vec![]), Ok(vec![]), Ok(vec![]));
    assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
    assert_eq!(queries, [DNS_TYPE_A, DNS_TYPE_AAAA]);
}

#[test]
fn rejects_wholly_nonpublic_answers() {
    let (result, queries, _) = resolve(Ok(vec![PRIVATE_V4]), Ok(vec![PRIVATE_V6]), Ok(vec![]));
    assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
    assert!(!queries.is_empty(), "nonpublic answers were not queried");
}

#[test]
fn rejects_33_public_answers_across_both_families() {
    let v4 = (1..=16)
        .map(|last| IpAddr::V4(Ipv4Addr::new(104, 16, 1, last)))
        .collect();
    let v6 = (1..=17)
        .map(|last| IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, last)))
        .collect();
    let (result, queries, _) = resolve(Ok(v4), Ok(v6), Ok(vec![]));
    assert_eq!(result, Err(TunnelFailure::InvalidEndpoint));
    assert_eq!(queries, [DNS_TYPE_A, DNS_TYPE_AAAA]);
}

#[test]
fn rejects_invalid_or_out_of_suffix_hosts_without_querying() {
    for host in [
        "",
        "bad_label.trycloudflare.com",
        "test-share-7.trycloudflare.com\0",
        ROOTED_HOST,
        "test-share-7.trycloudflare.com.example.test",
        "test-share-7trycloudflare.com",
        "trycloudflare.com",
        "unrelated.example.test",
    ] {
        assert_eq!(
            resolve_with(
                host,
                |_, _, _| panic!("queried invalid hostname {host:?}"),
                || Ok(vec![]),
            ),
            Err(TunnelFailure::InvalidEndpoint),
            "{host:?}",
        );
    }
}
