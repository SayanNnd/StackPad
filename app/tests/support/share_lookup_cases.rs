use super::{AFTER_LOOKUP_DELIVERY, EndpointLookup, LookupProof, TunnelFailure};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const HOST: &str = "test-share-7.trycloudflare.com";
const URL: &str = "https://test-share-7.trycloudflare.com";
const OTHER_URL: &str = "https://other-share.trycloudflare.com";
const TIMEOUT: Duration = Duration::from_secs(2);

fn check_without_resolving(lookup: &mut EndpointLookup, url: &str) -> Result<bool, TunnelFailure> {
    let (called, calls) = mpsc::channel();
    let result = lookup.check_with(url, move |host| {
        let _ = called.send(host);
        Err(TunnelFailure::StartupFailed)
    });
    assert_eq!(
        calls.recv_timeout(TIMEOUT),
        Err(RecvTimeoutError::Disconnected),
        "resolver must be discarded without being called for {url:?}"
    );
    result
}

fn wait_for_completion(lookup: &mut EndpointLookup, url: &str) -> Result<bool, TunnelFailure> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let result = check_without_resolving(lookup, url);
        if result != Ok(false) {
            return result;
        }
        assert!(Instant::now() < deadline, "lookup did not complete");
        thread::yield_now();
    }
}

struct ResolverGate {
    release: mpsc::Sender<()>,
    finished: mpsc::Receiver<()>,
}

fn start_gated_lookup(
    lookup: &mut EndpointLookup,
    url: &str,
    outcome: Result<(), TunnelFailure>,
) -> ResolverGate {
    let (started, calls) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (finished, completion) = mpsc::channel();
    assert_eq!(
        lookup.check_with(url, move |host| {
            let _ = started.send((host, thread::current().id()));
            gate.recv_timeout(TIMEOUT * 3)
                .map_err(|_| TunnelFailure::StartupFailed)?;
            let _ = finished.send(());
            outcome
        }),
        Ok(false),
        "first check must return pending while resolver is gated"
    );
    let (host, resolver_thread) = calls.recv_timeout(TIMEOUT).expect("resolver did not start");
    assert_eq!(host, HOST);
    assert_ne!(resolver_thread, thread::current().id());
    ResolverGate {
        release,
        finished: completion,
    }
}

#[test]
fn rejects_invalid_endpoints_without_calling_resolver() {
    let overlong_label = format!("https://{}.trycloudflare.com", "a".repeat(64));
    for url in [
        "",
        "test-share-7.trycloudflare.com",
        "http://test-share-7.trycloudflare.com",
        "HTTPS://test-share-7.trycloudflare.com",
        "https://TEST-share-7.trycloudflare.com",
        "https://test-share-7.trycloudflare.com.evil.example",
        "https://test-share-7trycloudflare.com",
        "https://trycloudflare.com",
        "https://.trycloudflare.com",
        "https://nested.test-share-7.trycloudflare.com",
        "https://-label.trycloudflare.com",
        "https://label-.trycloudflare.com",
        "https://bad_label.trycloudflare.com",
        "https://%61.trycloudflare.com",
        "https://é.trycloudflare.com",
        "https://test-share-7.trycloudflare.com.",
        "https://user@test-share-7.trycloudflare.com",
        "https://test-share-7.trycloudflare.com:443",
        "https://test-share-7.trycloudflare.com/path",
        "https://test-share-7.trycloudflare.com//",
        "https://test-share-7.trycloudflare.com/?x=1",
        "https://test-share-7.trycloudflare.com/#fragment",
        "https://test-share-7.trycloudflare.com\n",
        "https://test-share-7.trycloudflare.com\\",
        "https://127.0.0.1",
        &overlong_label,
    ] {
        assert_eq!(
            check_without_resolving(&mut EndpointLookup::default(), url),
            Err(TunnelFailure::InvalidEndpoint),
            "{url:?}"
        );
    }
}

#[test]
fn valid_endpoint_is_pending_until_its_single_resolver_finishes() {
    let url_with_slash = format!("{URL}/");
    for url in [URL, url_with_slash.as_str()] {
        let mut lookup = EndpointLookup::default();
        let gate = start_gated_lookup(&mut lookup, url, Ok(()));
        for _ in 0..2 {
            assert_eq!(check_without_resolving(&mut lookup, url), Ok(false));
        }
        gate.release.send(()).unwrap();
        assert_eq!(wait_for_completion(&mut lookup, url), Ok(true));
        assert_eq!(check_without_resolving(&mut lookup, url), Ok(true));
    }
}

#[test]
fn completed_resolver_failure_stays_typed_without_retrying() {
    let mut lookup = EndpointLookup::default();
    let failure = TunnelFailure::StartupFailed;
    let gate = start_gated_lookup(&mut lookup, URL, Err(failure));
    gate.release.send(()).unwrap();
    assert_eq!(wait_for_completion(&mut lookup, URL), Err(failure));
    assert_eq!(check_without_resolving(&mut lookup, URL), Err(failure));
}

#[test]
fn a_different_hostname_cannot_use_pending_or_completed_proof() {
    let mut lookup = EndpointLookup::default();
    let gate = start_gated_lookup(&mut lookup, URL, Ok(()));
    assert_eq!(
        check_without_resolving(&mut lookup, OTHER_URL),
        Err(TunnelFailure::InvalidEndpoint)
    );
    gate.release.send(()).unwrap();
    assert_eq!(wait_for_completion(&mut lookup, URL), Ok(true));
    assert_eq!(
        check_without_resolving(&mut lookup, OTHER_URL),
        Err(TunnelFailure::InvalidEndpoint)
    );
}

#[test]
fn dropping_lookup_does_not_wait_for_gated_resolver() {
    let mut lookup = EndpointLookup::default();
    let gate = start_gated_lookup(&mut lookup, URL, Ok(()));
    let (dropped, drop_done) = mpsc::channel();
    let dropper = thread::spawn(move || {
        drop(lookup);
        let _ = dropped.send(());
    });

    let drop_result = drop_done.recv_timeout(TIMEOUT);
    gate.release.send(()).unwrap();
    gate.finished
        .recv_timeout(TIMEOUT)
        .expect("fake resolver did not retire");
    assert_eq!(drop_result, Ok(()), "drop waited for the resolver");
    dropper.join().unwrap();
}

#[test]
fn retrying_nxdomain_waits_from_completion_then_accepts_verified() {
    let mut lookup = EndpointLookup::default();
    let start = Instant::now();
    let deadline = start + Duration::from_secs(10);
    let (called, calls) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let resolver = Arc::new(move |host: String| {
        assert_eq!(host, HOST);
        let (answer, released) = mpsc::channel();
        called.send(answer).unwrap();
        gate.lock().unwrap().recv_timeout(TIMEOUT * 3).unwrap();
        released.recv_timeout(TIMEOUT * 3).unwrap()
    });
    let (delivered, delivery) = mpsc::channel();
    AFTER_LOOKUP_DELIVERY.set(Some(delivered));
    assert_eq!(
        lookup.check_retrying_with(URL, start, deadline, resolver.clone()),
        Ok(false)
    );
    let first = calls.recv_timeout(TIMEOUT).unwrap();
    first.send(Ok(LookupProof::NameNotFound)).unwrap();
    release.send(()).unwrap();
    delivery.recv_timeout(TIMEOUT).unwrap();
    let consumed = start + Duration::from_secs(1);
    assert_eq!(
        lookup.check_retrying_with(URL, consumed, deadline, resolver.clone()),
        Ok(false)
    );
    assert_eq!(
        lookup.check_retrying_with(
            URL,
            consumed + Duration::from_millis(249),
            deadline,
            resolver.clone()
        ),
        Ok(false)
    );
    assert!(matches!(calls.try_recv(), Err(mpsc::TryRecvError::Empty)));
    let (delivered, delivery) = mpsc::channel();
    AFTER_LOOKUP_DELIVERY.set(Some(delivered));
    assert_eq!(
        lookup.check_retrying_with(
            URL,
            consumed + Duration::from_millis(250),
            deadline,
            resolver.clone()
        ),
        Ok(false)
    );
    let second = calls.recv_timeout(TIMEOUT).unwrap();
    second.send(Ok(LookupProof::Verified)).unwrap();
    release.send(()).unwrap();
    delivery.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(
        lookup.check_retrying_with(
            URL,
            consumed + Duration::from_millis(250),
            deadline,
            resolver.clone()
        ),
        Ok(true)
    );
    assert_eq!(
        lookup.check_retrying_with(URL, consumed + Duration::from_secs(1), deadline, resolver),
        Ok(true)
    );
    assert!(calls.try_recv().is_err());
}

#[test]
fn retrying_in_flight_past_deadline_never_restarts_or_becomes_ready() {
    let mut lookup = EndpointLookup::default();
    let start = Instant::now();
    let deadline = start + Duration::from_secs(1);
    let (called, calls) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let resolver = Arc::new(move |_: String| {
        called.send(()).unwrap();
        gate.lock().unwrap().recv_timeout(TIMEOUT * 3).unwrap();
        Ok(LookupProof::Verified)
    });
    let (delivered, delivery) = mpsc::channel();
    AFTER_LOOKUP_DELIVERY.set(Some(delivered));
    assert_eq!(
        lookup.check_retrying_with(URL, start, deadline, resolver.clone()),
        Ok(false)
    );
    calls.recv_timeout(TIMEOUT).unwrap();
    for now in [
        start + Duration::from_millis(500),
        deadline,
        deadline + Duration::from_secs(1),
    ] {
        assert_ne!(
            lookup.check_retrying_with(URL, now, deadline, resolver.clone()),
            Ok(true)
        );
        assert_eq!(calls.try_recv(), Err(mpsc::TryRecvError::Empty));
    }
    release.send(()).unwrap();
    delivery.recv_timeout(TIMEOUT).unwrap();
    assert_ne!(
        lookup.check_retrying_with(URL, deadline + Duration::from_secs(2), deadline, resolver),
        Ok(true)
    );
    assert!(calls.try_recv().is_err());
}

#[test]
fn retrying_terminal_error_is_cached_without_retry() {
    let mut lookup = EndpointLookup::default();
    let now = Instant::now();
    let deadline = now + Duration::from_secs(10);
    let (called, calls) = mpsc::channel();
    let resolver = Arc::new(move |_: String| {
        called.send(()).unwrap();
        Err(TunnelFailure::StartupFailed)
    });
    let (delivered, delivery) = mpsc::channel();
    AFTER_LOOKUP_DELIVERY.set(Some(delivered));
    assert_eq!(
        lookup.check_retrying_with(URL, now, deadline, resolver.clone()),
        Ok(false)
    );
    calls.recv_timeout(TIMEOUT).unwrap();
    delivery.recv_timeout(TIMEOUT).unwrap();
    for elapsed in [Duration::ZERO, Duration::from_secs(1)] {
        assert_eq!(
            lookup.check_retrying_with(URL, now + elapsed, deadline, resolver.clone()),
            Err(TunnelFailure::StartupFailed)
        );
    }
    drop(resolver);
    assert!(calls.try_recv().is_err());
}
