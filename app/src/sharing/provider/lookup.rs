use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::super::{TunnelFailure, public_preview_url};

const MAX_IN_FLIGHT: usize = 8;
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LookupProof {
    Verified,
    NameNotFound,
}

#[cfg(test)]
thread_local! {
    pub(super) static AFTER_LOOKUP_DELIVERY: std::cell::Cell<Option<mpsc::Sender<()>>> =
        const { std::cell::Cell::new(None) };
}

struct LookupSlot;

impl LookupSlot {
    fn acquire() -> Result<Self, TunnelFailure> {
        let mut count = IN_FLIGHT.load(Ordering::Relaxed);
        while count < MAX_IN_FLIGHT {
            match IN_FLIGHT.compare_exchange_weak(
                count,
                count + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(Self),
                Err(current) => count = current,
            }
        }
        Err(TunnelFailure::StartupFailed)
    }
}

impl Drop for LookupSlot {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    }
}

enum LookupState {
    Pending(Receiver<Result<LookupProof, TunnelFailure>>),
    Waiting(Instant),
    Complete(Result<LookupProof, TunnelFailure>),
}

#[derive(Default)]
pub(super) struct EndpointLookup {
    attempt: Option<(String, LookupState)>,
}

impl EndpointLookup {
    pub(super) fn check_retrying_with(
        &mut self,
        url: &str,
        now: Instant,
        deadline: Instant,
        resolve: Arc<dyn Fn(String) -> Result<LookupProof, TunnelFailure> + Send + Sync>,
    ) -> Result<bool, TunnelFailure> {
        let validated = public_preview_url(url).map_err(|_| TunnelFailure::InvalidEndpoint)?;
        let host = validated
            .strip_prefix("https://")
            .ok_or(TunnelFailure::InvalidEndpoint)?;
        let host = host.strip_suffix('/').unwrap_or(host);
        if self
            .attempt
            .as_ref()
            .is_some_and(|(original, _)| original != host)
        {
            return Err(TunnelFailure::InvalidEndpoint);
        }
        if now >= deadline {
            return Err(TunnelFailure::StartupFailed);
        }
        if let Some((_, state)) = &mut self.attempt {
            match state {
                LookupState::Complete(result) => {
                    return result.map(|proof| proof == LookupProof::Verified);
                }
                LookupState::Waiting(until) if now < *until => return Ok(false),
                LookupState::Waiting(_) => {}
                LookupState::Pending(receiver) => {
                    let result = match receiver.try_recv() {
                        Ok(result) => result,
                        Err(TryRecvError::Empty) => return Ok(false),
                        Err(TryRecvError::Disconnected) => Err(TunnelFailure::StartupFailed),
                    };
                    if result == Ok(LookupProof::NameNotFound) {
                        *state = LookupState::Waiting(now + Duration::from_millis(250));
                        return Ok(false);
                    }
                    *state = LookupState::Complete(result);
                    return result.map(|proof| proof == LookupProof::Verified);
                }
            }
        }
        let state = match start_lookup(host.to_owned(), move |host| resolve(host)) {
            Ok(receiver) => LookupState::Pending(receiver),
            Err(failure) => {
                self.attempt = Some((host.to_owned(), LookupState::Complete(Err(failure))));
                return Err(failure);
            }
        };
        self.attempt = Some((host.to_owned(), state));
        Ok(false)
    }

    #[cfg(test)]
    pub(super) fn check_with(
        &mut self,
        url: &str,
        resolve: impl FnOnce(String) -> Result<(), TunnelFailure> + Send + 'static,
    ) -> Result<bool, TunnelFailure> {
        let resolve = std::sync::Mutex::new(Some(resolve));
        self.check_retrying_with(
            url,
            Instant::now(),
            Instant::now() + Duration::from_secs(86400),
            Arc::new(move |host| {
                resolve
                    .lock()
                    .map_err(|_| TunnelFailure::StartupFailed)?
                    .take()
                    .ok_or(TunnelFailure::StartupFailed)?(host)
                .map(|()| LookupProof::Verified)
            }),
        )
    }
}

fn start_lookup(
    host: String,
    resolve: impl FnOnce(String) -> Result<LookupProof, TunnelFailure> + Send + 'static,
) -> Result<Receiver<Result<LookupProof, TunnelFailure>>, TunnelFailure> {
    let slot = LookupSlot::acquire()?;
    let (sender, receiver) = mpsc::sync_channel(1);
    #[cfg(test)]
    let after_delivery = AFTER_LOOKUP_DELIVERY.take();
    thread::Builder::new()
        .spawn(move || {
            let result = resolve(host);
            drop(slot);
            let _ = sender.try_send(result);
            #[cfg(test)]
            if let Some(after_delivery) = after_delivery {
                let _ = after_delivery.send(());
            }
        })
        .map_err(|_| TunnelFailure::StartupFailed)?;
    Ok(receiver)
}

#[cfg(test)]
#[path = "../../../tests/support/share_lookup_cases.rs"]
mod tests;
