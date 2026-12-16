use super::{TcpOwnerRow, established_peer_pid, verify_peer};
use std::net::{Ipv4Addr, SocketAddrV4};

const ESTABLISHED: u32 = 5;
const LISTEN: u32 = 2;
const PID: u32 = 41;
const OTHER_PID: u32 = 42;
fn addr(ip: [u8; 4], port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::from(ip), port)
}
fn row(local: SocketAddrV4, remote: SocketAddrV4, state: u32, pid: u32) -> TcpOwnerRow {
    TcpOwnerRow {
        local,
        remote,
        state,
        pid,
    }
}
fn origin() -> SocketAddrV4 {
    addr([127, 0, 0, 1], 8123)
}
fn relay() -> SocketAddrV4 {
    addr([127, 0, 0, 1], 49152)
}

#[test]
fn accepts_only_one_exact_established_server_side_tuple() {
    assert_eq!(
        established_peer_pid(
            [row(origin(), relay(), ESTABLISHED, PID)],
            origin(),
            relay()
        ),
        Some(PID)
    );
    let cases = [
        row(origin(), relay(), LISTEN, PID),
        row(relay(), origin(), ESTABLISHED, PID),
        row(addr([127, 0, 0, 1], 8124), relay(), ESTABLISHED, PID),
        row(origin(), addr([127, 0, 0, 1], 49153), ESTABLISHED, PID),
        row(origin(), relay(), ESTABLISHED, 0),
        row(origin(), relay(), LISTEN, 0),
    ];
    for invalid in cases {
        assert_eq!(established_peer_pid([invalid], origin(), relay()), None);
    }
    assert_eq!(
        established_peer_pid(
            [
                row(origin(), relay(), ESTABLISHED, PID),
                row(origin(), relay(), ESTABLISHED, PID)
            ],
            origin(),
            relay()
        ),
        None
    );
    assert_eq!(
        established_peer_pid(
            [
                row(origin(), relay(), ESTABLISHED, PID),
                row(origin(), relay(), ESTABLISHED, OTHER_PID)
            ],
            origin(),
            relay()
        ),
        None
    );
    assert_eq!(
        established_peer_pid(
            [
                row(origin(), relay(), ESTABLISHED, PID),
                row(origin(), relay(), LISTEN, OTHER_PID)
            ],
            origin(),
            relay()
        ),
        None
    );
}

#[test]
fn verifies_and_returns_original_pinned_witness_only_after_all_checks() {
    let calls = std::cell::Cell::new(0);
    let pinned = verify_peer(
        || {
            calls.set(calls.get() + 1);
            Some(PID)
        },
        |pid| (pid == PID).then_some(String::from("pinned")),
        |pid| pid == PID,
        |value| value == "pinned",
    );
    assert_eq!(pinned.as_deref(), Some("pinned"));
    assert_eq!(calls.get(), 2);
}

#[test]
fn rejects_owner_changes_pin_membership_and_liveness_failures() {
    for owners in [
        [Some(PID), Some(0)],
        [Some(PID), Some(OTHER_PID)],
        [Some(PID), None],
    ] {
        let index = std::cell::Cell::new(0);
        let got = verify_peer(
            || {
                let i = index.get();
                index.set(i + 1);
                owners[i]
            },
            |_| Some(7),
            |_| true,
            |_| true,
        );
        assert!(got.is_none());
        assert_eq!(index.get(), 2);
    }
    assert!(verify_peer(|| Some(PID), |_| None::<u8>, |_| true, |_| true).is_none());
    assert!(verify_peer(|| Some(PID), Some, |_| false, |_| true).is_none());
    assert!(verify_peer(|| Some(PID), Some, |_| true, |_| false).is_none());
    let pinned = std::cell::Cell::new(false);
    assert!(
        verify_peer(
            || Some(0),
            |pid| {
                pinned.set(true);
                Some(pid)
            },
            |_| true,
            |_| true
        )
        .is_none()
    );
    assert!(!pinned.get());
    assert!(verify_peer(|| None, Some, |_| true, |_| true).is_none());
}
