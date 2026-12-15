use super::{ProviderReadiness, TunnelFailure};
use std::{cell::Cell, collections::VecDeque};

const HEADING: &[u8] = b"2026-12-13T01:00:00Z INF | Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): |";
const URL_ROW: &[u8] = b"2026-12-13T01:00:00Z INF |  https://preview.trycloudflare.com     |";
const BORDER: &[u8] = b"2026-12-13T01:00:00Z INF +-----------------------------------+";
const REGISTRATION: &[u8] = b"2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=0 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic";
const OTHER_REGISTRATION: &[u8] = b"2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=1 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic";
const ANNOUNCEMENT: [&[u8]; 4] = [HEADING, URL_ROW, BORDER, REGISTRATION];
const URL: &str = "https://preview.trycloudflare.com";

fn read_lines<'a>(
    lines: &'a mut VecDeque<&[u8]>,
) -> impl FnMut() -> Result<Option<Vec<u8>>, TunnelFailure> + 'a {
    move || Ok(lines.pop_front().map(<[u8]>::to_vec))
}

fn live_child() -> Result<bool, TunnelFailure> {
    Ok(true)
}

fn unexpected_endpoint(_: &str) -> Result<bool, TunnelFailure> {
    panic!("endpoint checked before the announcement was ready")
}

fn unexpected_origin() -> bool {
    panic!("origin checked without endpoint proof")
}

fn assert_failure(result: Result<Option<String>, TunnelFailure>, expected: TunnelFailure) {
    let Err(error) = result else {
        panic!("expected {expected:?} without publishing a URL");
    };
    assert!(error == expected, "expected typed {expected:?} failure");
    for text in [format!("{error:?}").as_str(), error.code()] {
        assert!(
            !text.contains("://") && !text.contains("trycloudflare.com"),
            "startup diagnostics must not leak an endpoint"
        );
    }
}

#[test]
fn registration_does_not_make_an_unclosed_banner_ready() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::from([REGISTRATION, HEADING, URL_ROW]);
    assert_eq!(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            unexpected_endpoint,
            unexpected_origin,
        ),
        Ok(None)
    );
    assert!(
        lines.is_empty(),
        "poll must consume the incomplete announcement"
    );

    lines.push_back(BORDER);
    let result = readiness.poll(read_lines(&mut lines), live_child, |_| Ok(true), || true);
    assert!(
        matches!(result, Ok(Some(ref url)) if url == URL),
        "closing the banner must complete the parser proof"
    );
}

#[test]
fn waits_for_complete_output_and_endpoint_then_probes_origin_and_publishes_once() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::new();
    for line in [HEADING, URL_ROW, BORDER, OTHER_REGISTRATION] {
        lines.push_back(line);
        assert_eq!(
            readiness.poll(
                read_lines(&mut lines),
                live_child,
                unexpected_endpoint,
                unexpected_origin,
            ),
            Ok(None)
        );
    }

    let endpoint_pending = Cell::new(false);
    lines.push_back(REGISTRATION);
    assert_eq!(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            |url| {
                assert!(url == URL, "endpoint check must receive the validated URL");
                endpoint_pending.set(true);
                Ok(false)
            },
            unexpected_origin,
        ),
        Ok(None)
    );
    assert!(
        endpoint_pending.get(),
        "complete output must start endpoint validation"
    );

    let checked_child = Cell::new(false);
    let endpoint_valid = Cell::new(false);
    let fresh_origin = Cell::new(false);
    let rechecked_child = Cell::new(false);
    let result = readiness.poll(
        || {
            assert!(checked_child.get(), "check child before reading");
            Ok(lines.pop_front().map(<[u8]>::to_vec))
        },
        || {
            checked_child.set(true);
            if fresh_origin.get() {
                rechecked_child.set(true);
            }
            Ok(true)
        },
        |url| {
            assert!(url == URL, "pending validation must retain the same URL");
            endpoint_valid.set(true);
            Ok(true)
        },
        || {
            assert!(
                endpoint_valid.get(),
                "probe origin only after endpoint proof"
            );
            fresh_origin.set(true);
            true
        },
    );
    assert!(
        matches!(result, Ok(Some(ref url)) if url == URL),
        "validated endpoint and fresh origin must publish the URL"
    );
    assert!(checked_child.get());
    assert!(
        rechecked_child.get(),
        "recheck child after endpoint and origin proof"
    );
    assert_eq!(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            unexpected_endpoint,
            unexpected_origin,
        ),
        Ok(None)
    );
}

#[test]
fn rejects_origin_that_no_longer_belongs_to_the_current_run() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::from(ANNOUNCEMENT);
    let origin_owned = Cell::new(true);
    assert_failure(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            |_| {
                // Simulate a listener replacement while endpoint validation is pending.
                origin_owned.set(false);
                Ok(true)
            },
            || origin_owned.get(),
        ),
        TunnelFailure::StartupFailed,
    );
}

#[test]
fn dead_child_drains_buffered_proof_before_generic_failure() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::from(ANNOUNCEMENT);
    assert_failure(
        readiness.poll(
            read_lines(&mut lines),
            || Ok(false),
            unexpected_endpoint,
            unexpected_origin,
        ),
        TunnelFailure::StartupFailed,
    );
    assert!(
        lines.is_empty(),
        "complete proof output must be consumed before classifying dead child"
    );
}

#[test]
fn drains_multiline_output_before_classifying_dead_child() {
    let mut readiness = ProviderReadiness::default();
    let mut output = VecDeque::from([
        b"2026-12-13T01:00:00Z INF Starting quick Tunnel".as_slice(),
        b"2026-12-13T01:00:01Z ERR provider startup failed with private-project".as_slice(),
        b"provider response https://private.example/path?credential=private-token".as_slice(),
    ]);
    let lines = Cell::new(0);
    let result = readiness.poll_proof(
        || {
            let line = output.pop_front();
            if line.is_some() {
                lines.set(lines.get() + 1);
            }
            Ok(line.map(<[u8]>::to_vec))
        },
        || false,
        || Ok(false),
        |_| panic!("provider rejection must not produce an endpoint proof"),
    );

    assert_eq!(
        lines.get(),
        3,
        "drain all available output before child-exit classification"
    );
    let error = result.unwrap_err();
    assert_eq!(error.code(), "share_start_failed");
    let diagnostics = format!("{error:?} {}", error.code());
    for secret in ["private-project", "private.example", "private-token", "://"] {
        assert!(!diagnostics.contains(secret), "diagnostics leaked {secret}");
    }
}

#[test]
fn recognizes_exact_provider_rate_limit_before_or_after_exit() {
    for detail in ["", ": untrusted private detail", "\r"] {
        for observed_after_exit in [false, true] {
            let mut readiness = ProviderReadiness::default();
            let rejection = format!("quick tunnel provisioning failed with status 429{detail}");
            let mut output = VecDeque::from([
                b"2026-12-13T01:00:00Z INF Starting quick Tunnel".to_vec(),
                rejection.into_bytes(),
            ]);
            let running_checks = Cell::new(0);
            let result = readiness.poll_proof(
                || Ok(output.pop_front()),
                || false,
                || {
                    let check = running_checks.get();
                    running_checks.set(check + 1);
                    Ok(if observed_after_exit {
                        false
                    } else {
                        check == 0
                    })
                },
                |_| panic!("rate-limit diagnostics must not produce endpoint proof"),
            );
            let error = result.unwrap_err();
            assert_eq!(error.code(), "share_provider_rate_limited");
            let diagnostics = format!("{error:?} {}", error.code());
            for secret in ["untrusted", "private", "://"] {
                assert!(!diagnostics.contains(secret), "diagnostics leaked {secret}");
            }
        }
    }
}

#[test]
fn finds_rate_limit_after_exited_child_buffer_reaches_poll_cap() {
    let mut readiness = ProviderReadiness::default();
    let filler = b"2026-12-13T01:00:00Z INF Unrelated provider status".to_vec();
    let mut output = VecDeque::from(vec![filler; 16]);
    output.push_back(b"quick tunnel provisioning failed with status 429".to_vec());
    let reads = Cell::new(0);

    let first = readiness.poll_proof(
        || {
            reads.set(reads.get() + 1);
            Ok(output.pop_front())
        },
        || false,
        || Ok(false),
        |_| panic!("dead child must not produce endpoint proof"),
    );
    assert_eq!(first, Ok(None), "capped drain must defer classification");
    assert_eq!(reads.get(), 16, "first exited-child poll must be capped");

    let second = readiness.poll_proof(
        || {
            reads.set(reads.get() + 1);
            Ok(output.pop_front())
        },
        || false,
        || Ok(false),
        |_| panic!("dead child must not produce endpoint proof"),
    );
    assert_eq!(second.unwrap_err().code(), "share_provider_rate_limited");
}

#[test]
fn waits_for_partial_frame_then_recognizes_completed_rate_limit() {
    let mut readiness = ProviderReadiness::default();
    let mut output = VecDeque::new();
    let partial_pending = Cell::new(true);
    assert_eq!(
        readiness.poll_proof(
            || Ok(output.pop_front()),
            || partial_pending.get(),
            || Ok(false),
            |_| panic!("partial diagnostic must not produce endpoint proof"),
        ),
        Ok(None)
    );

    partial_pending.set(false);
    output.push_back(b"quick tunnel provisioning failed with status 429".to_vec());
    assert_eq!(
        readiness
            .poll_proof(
                || Ok(output.pop_front()),
                || false,
                || Ok(false),
                |_| panic!("rate-limit diagnostic must not produce endpoint proof"),
            )
            .unwrap_err()
            .code(),
        "share_provider_rate_limited"
    );
}

#[test]
fn retains_rate_limit_code_when_following_read_fails() {
    let mut readiness = ProviderReadiness::default();
    let mut reads = VecDeque::from([
        Ok(Some(
            b"quick tunnel provisioning failed with status 429".to_vec(),
        )),
        Err(TunnelFailure::InvalidEndpoint),
    ]);
    let error = readiness
        .poll_proof(
            || reads.pop_front().expect("test read sequence"),
            || false,
            || Ok(false),
            |_| panic!("rate-limit diagnostic must not produce endpoint proof"),
        )
        .unwrap_err();
    assert_eq!(error.code(), "share_provider_rate_limited");
    assert_eq!(format!("{error:?}"), "ProviderRateLimited");
}

#[test]
fn dead_child_without_rejection_evidence_stays_generic_and_safe() {
    for output in [
        VecDeque::new(),
        VecDeque::from([b"quick tunnel provisioning timed out".as_slice()]),
        VecDeque::from([b"provider returned status 418 with private-project-data".as_slice()]),
        VecDeque::from([b"quick tunnel provisioning failed with status 429x".as_slice()]),
        VecDeque::from([
            b"quick tunnel provisioning failed with status 429; private detail".as_slice(),
        ]),
        VecDeque::from([
            b"quick tunnel provisioning failed with status 429:private detail".as_slice(),
        ]),
        VecDeque::from([b"Quick tunnel provisioning failed with status 429".as_slice()]),
        VecDeque::from([b"quick tunnel provisioning failed with status 4290".as_slice()]),
        VecDeque::from([
            b"quick tunnel provisioning failed with status 429\nprivate detail".as_slice(),
        ]),
        VecDeque::from([b"unrecognized private-token response".as_slice()]),
    ] {
        let mut readiness = ProviderReadiness::default();
        let mut output = output;
        let result = readiness.poll_proof(
            || Ok(output.pop_front().map(<[u8]>::to_vec)),
            || false,
            || Ok(false),
            |_| panic!("dead child must not produce endpoint proof"),
        );
        let error = result.unwrap_err();
        assert_eq!(error.code(), "share_start_failed");
        assert_eq!(format!("{error:?}"), "StartupFailed");
        assert!(!format!("{error:?}").contains("private"));
    }
}

#[test]
fn rejects_child_that_dies_after_endpoint_and_origin_proof() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::from(ANNOUNCEMENT);
    let child_alive = Cell::new(true);
    assert_failure(
        readiness.poll(
            read_lines(&mut lines),
            || Ok(child_alive.get()),
            |_| Ok(true),
            || {
                child_alive.set(false);
                true
            },
        ),
        TunnelFailure::StartupFailed,
    );
    assert!(
        !child_alive.get(),
        "child must have reached the final check"
    );
}

#[test]
fn rejects_invalid_endpoint_callback_without_probing_origin() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::from(ANNOUNCEMENT);
    assert_failure(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            |_| Err(TunnelFailure::InvalidEndpoint),
            unexpected_origin,
        ),
        TunnelFailure::InvalidEndpoint,
    );
}

#[test]
fn rejects_duplicate_announcement_buffered_after_apparent_proof() {
    let mut readiness = ProviderReadiness::default();
    let mut lines = VecDeque::from(ANNOUNCEMENT);
    lines.extend([HEADING, URL_ROW, BORDER]);
    assert_failure(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            unexpected_endpoint,
            unexpected_origin,
        ),
        TunnelFailure::InvalidEndpoint,
    );
}

#[test]
fn rejects_buffered_malformed_announcement_even_with_registration() {
    let mut readiness = ProviderReadiness::default();
    let invalid_row =
        b"2026-12-13T01:00:00Z INF | https://preview.trycloudflare.com?token=private-value |";
    let mut lines = VecDeque::from([REGISTRATION, HEADING, URL_ROW, invalid_row, BORDER]);
    assert_failure(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            unexpected_endpoint,
            unexpected_origin,
        ),
        TunnelFailure::InvalidEndpoint,
    );
}

#[test]
fn defers_publication_at_sixteen_lines_until_the_next_drain() {
    let mut readiness = ProviderReadiness::default();
    let extra: &[u8] = b"2026-12-13T01:00:00Z INF Unrelated provider status";
    let mut lines = VecDeque::from([extra; 12]);
    lines.extend(ANNOUNCEMENT);
    lines.push_back(extra);
    assert_eq!(
        readiness.poll(
            read_lines(&mut lines),
            live_child,
            unexpected_endpoint,
            unexpected_origin,
        ),
        Ok(None)
    );
    assert_eq!(lines.len(), 1, "first poll must read exactly 16 lines");

    let result = readiness.poll(read_lines(&mut lines), live_child, |_| Ok(true), || true);
    assert!(lines.is_empty(), "next poll must drain buffered output");
    assert!(
        matches!(result, Ok(Some(ref url)) if url == URL),
        "drained output must allow the retained proof to publish"
    );
}
