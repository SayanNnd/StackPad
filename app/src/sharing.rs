use super::CommandError;
use serde::Serialize;
use stackpad_core::process::RunProcessMembership;
#[cfg(windows)]
use std::path::PathBuf;
use std::{
    net::SocketAddrV4,
    num::NonZeroU16,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(windows)]
pub(super) fn bundled_tunnel(
    resource_root: PathBuf,
    workspace_parent: PathBuf,
) -> impl TunnelBackend {
    provider::SelectedTunnelBackend::new(resource_root, workspace_parent)
}

pub(super) trait TunnelBackend: Send + Sync {
    fn start(
        &self,
        origin: LocalOrigin,
        belongs: RunProcessMembership,
    ) -> Result<Box<dyn ActiveTunnel>, TunnelFailure>;
}

pub(super) trait ActiveTunnel: Send {
    // Poll without blocking. Some carries the one URL candidate. Dropping the handle stops it.
    fn poll(&mut self) -> Result<Option<String>, TunnelFailure>;
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum TunnelFailure {
    SetupUnavailable,
    StartupFailed,
    ProviderRateLimited,
    InvalidEndpoint,
}

impl TunnelFailure {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::SetupUnavailable => "share_unavailable",
            Self::StartupFailed => "share_start_failed",
            Self::ProviderRateLimited => "share_provider_rate_limited",
            Self::InvalidEndpoint => "share_invalid_endpoint",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ShareTarget {
    pub(super) run: u64,
    pub(super) origin: LocalOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalHost {
    Localhost,
    Ipv4Loopback,
    Ipv6Loopback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalOrigin {
    host: LocalHost,
    port: NonZeroU16,
}

impl LocalOrigin {
    pub(crate) fn first_candidate(self) -> std::net::SocketAddr {
        match self.host {
            LocalHost::Ipv4Loopback => std::net::SocketAddr::V4(SocketAddrV4::new(
                std::net::Ipv4Addr::LOCALHOST,
                self.port(),
            )),
            LocalHost::Localhost | LocalHost::Ipv6Loopback => std::net::SocketAddr::V6(
                std::net::SocketAddrV6::new(std::net::Ipv6Addr::LOCALHOST, self.port(), 0, 0),
            ),
        }
    }

    pub(crate) fn ipv4_fallback(self) -> Option<SocketAddrV4> {
        (self.host == LocalHost::Localhost)
            .then(|| SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, self.port()))
    }

    pub(crate) fn port(self) -> u16 {
        self.port.get()
    }
}

impl std::fmt::Display for LocalOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let host = match self.host {
            LocalHost::Localhost => "localhost",
            LocalHost::Ipv4Loopback => "127.0.0.1",
            LocalHost::Ipv6Loopback => "[::1]",
        };
        write!(f, "{host}:{}", self.port)
    }
}

impl ShareTarget {
    pub(super) fn origin_url(self) -> String {
        format!("http://{}", self.origin)
    }

    pub(super) fn start_guard(self) -> String {
        format!("{}@{}", self.run, self.origin)
    }
}

pub(super) type ShareReply = mpsc::Sender<Result<ShareSnapshot, CommandError>>;

pub(super) struct PendingShare {
    pub(super) target: ShareTarget,
    pub(super) generation: u64,
    job: Option<JoinHandle<Share>>,
    starts: Vec<ShareReply>,
    stops: Vec<(ShareReply, Result<ShareSnapshot, CommandError>)>,
    instance_stops: Vec<mpsc::Sender<Result<(), ()>>>,
}

impl PendingShare {
    pub(super) fn spawn(
        share: Share,
        backend: Arc<dyn TunnelBackend>,
        belongs: RunProcessMembership,
        reply: &ShareReply,
    ) -> Result<Self, CommandError> {
        let Share {
            target, generation, ..
        } = share;
        let job = thread::Builder::new()
            .spawn(move || share.launch(backend.as_ref(), belongs))
            .map_err(|_| CommandError::new("share_unavailable"))?;
        Ok(Self {
            target,
            generation,
            job: Some(job),
            starts: vec![reply.clone()],
            stops: Vec::new(),
            instance_stops: Vec::new(),
        })
    }

    pub(super) fn add_start(&mut self, target: ShareTarget, reply: &ShareReply) -> bool {
        if self.target != target || self.starts.is_empty() {
            return false;
        }
        self.starts.push(reply.clone());
        true
    }

    pub(super) fn cancel(&mut self, code: &'static str) {
        for reply in self.starts.drain(..) {
            let _ = reply.send(Err(CommandError::new(code)));
        }
    }

    pub(super) fn stop(&mut self, reply: ShareReply, outcome: Result<ShareSnapshot, CommandError>) {
        self.cancel("share_unavailable");
        self.stops.push((reply, outcome));
    }

    pub(super) fn reply_after_instance_stop_cleanup(
        &mut self,
        reply: mpsc::Sender<Result<(), ()>>,
    ) {
        self.instance_stops.push(reply);
    }

    pub(super) fn is_finished(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.is_finished())
    }

    pub(super) fn reap(&mut self) -> Option<(Share, Vec<ShareReply>)> {
        let result = self.job.take()?.join();
        if !self.starts.is_empty() {
            match result {
                Ok(share) => return Some((share, std::mem::take(&mut self.starts))),
                Err(_) => self.cancel("share_unavailable"),
            }
        } else {
            // A cancelled launch never enters the polling map. Drop before acknowledging Stop.
            drop(result);
        }
        for (reply, outcome) in self.stops.drain(..) {
            let _ = reply.send(outcome);
        }
        for reply in self.instance_stops.drain(..) {
            let _ = reply.send(Ok(()));
        }
        None
    }
}

pub(super) struct Share {
    pub(super) target: ShareTarget,
    pub(super) snapshot: ShareSnapshot,
    pub(super) generation: u64,
    startup_deadline: Instant,
    ready_url: Option<String>,
    tunnel: Option<Box<dyn ActiveTunnel>>,
}

pub(super) enum SharePoll {
    Unchanged,
    Ready(u64),
    Failed,
}

impl Share {
    pub(super) fn new(target: ShareTarget) -> Result<Self, CommandError> {
        static LAST_GENERATION: AtomicU64 = AtomicU64::new(0);
        // Keep generations exact in JSON consumers using JavaScript numbers.
        const MAX_GENERATION: u64 = (1 << 53) - 1;
        let generation = loop {
            let last = LAST_GENERATION.load(Ordering::Relaxed);
            if last >= MAX_GENERATION {
                return Err(CommandError::new("share_unavailable"));
            }
            if LAST_GENERATION
                .compare_exchange_weak(last, last + 1, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                break last + 1;
            }
        };
        Ok(Self {
            target,
            snapshot: ShareSnapshot::Starting {
                origin: target.origin_url(),
                generation,
            },
            generation,
            startup_deadline: Instant::now() + Duration::from_secs(15),
            ready_url: None,
            tunnel: None,
        })
    }

    fn launch(mut self, backend: &dyn TunnelBackend, belongs: RunProcessMembership) -> Self {
        match backend.start(self.target.origin, belongs) {
            Ok(tunnel) => self.tunnel = Some(tunnel),
            Err(error) => self.fail(error),
        }
        self
    }

    pub(super) fn active(&self) -> bool {
        self.tunnel.is_some()
    }

    pub(super) fn poll(&mut self) -> SharePoll {
        let Some(tunnel) = self.tunnel.as_mut() else {
            return SharePoll::Unchanged;
        };
        let awaiting_url =
            self.ready_url.is_none() && matches!(self.snapshot, ShareSnapshot::Starting { .. });
        let failure = if awaiting_url && Instant::now() >= self.startup_deadline {
            TunnelFailure::StartupFailed
        } else {
            match tunnel.poll() {
                Ok(None) => return SharePoll::Unchanged,
                Ok(Some(url)) if awaiting_url && public_preview_url(&url).is_ok() => {
                    self.ready_url = Some(url);
                    return SharePoll::Ready(self.generation);
                }
                Ok(Some(_)) => TunnelFailure::InvalidEndpoint,
                Err(error) => error,
            }
        };
        self.fail(failure);
        SharePoll::Failed
    }

    pub(super) fn commit_ready(&mut self, generation: u64) -> bool {
        if self.generation != generation {
            return false;
        }
        let Some(url) = self.ready_url.take() else {
            return false;
        };
        self.snapshot = ShareSnapshot::Live {
            origin: self.target.origin_url(),
            generation,
            url,
        };
        true
    }

    fn fail(&mut self, error: TunnelFailure) {
        self.snapshot = ShareSnapshot::Failed {
            origin: self.target.origin_url(),
            generation: self.generation,
            reason: error.code().into(),
        };
        self.ready_url = None;
        self.tunnel = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ShareSnapshot {
    Off {
        origin: Option<String>,
    },
    Starting {
        origin: String,
        generation: u64,
    },
    Live {
        origin: String,
        generation: u64,
        url: String,
    },
    Failed {
        origin: String,
        generation: u64,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShareView {
    #[serde(flatten)]
    pub snapshot: ShareSnapshot,
    #[serde(rename = "startGuard")]
    pub start_guard: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AddressError {
    LocalOrigin,
    PublicPreviewUrl,
}

pub(crate) fn local_origin(raw: &str) -> Result<LocalOrigin, AddressError> {
    let authority = raw
        .strip_prefix("http://")
        .ok_or(AddressError::LocalOrigin)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = if let Some(port) = authority.strip_prefix("[::1]:") {
        (LocalHost::Ipv6Loopback, port)
    } else if let Some(port) = authority.strip_prefix("localhost:") {
        (LocalHost::Localhost, port)
    } else if let Some(port) = authority.strip_prefix("127.0.0.1:") {
        (LocalHost::Ipv4Loopback, port)
    } else {
        return Err(AddressError::LocalOrigin);
    };
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AddressError::LocalOrigin);
    }
    let port = port
        .parse::<u16>()
        .ok()
        .and_then(NonZeroU16::new)
        .ok_or(AddressError::LocalOrigin)?;
    Ok(LocalOrigin { host, port })
}

pub(crate) fn public_preview_url(raw: &str) -> Result<&str, AddressError> {
    preview_url_with_suffix(raw, &[".trycloudflare.com", ".tunnelmole.net"])
}

pub(super) fn quick_preview_url(raw: &str) -> Result<&str, AddressError> {
    preview_url_with_suffix(raw, &[".trycloudflare.com"])
}

fn preview_url_with_suffix<'a>(raw: &'a str, suffixes: &[&str]) -> Result<&'a str, AddressError> {
    let host = raw
        .strip_prefix("https://")
        .ok_or(AddressError::PublicPreviewUrl)?
        .strip_suffix('/')
        .unwrap_or(raw.strip_prefix("https://").unwrap_or(""));
    let Some(label) = suffixes.iter().find_map(|suffix| host.strip_suffix(suffix)) else {
        return Err(AddressError::PublicPreviewUrl);
    };
    if label.is_empty()
        || label.len() > 63
        || !label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || !label.as_bytes()[0].is_ascii_alphanumeric()
        || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
    {
        return Err(AddressError::PublicPreviewUrl);
    }
    Ok(raw)
}

mod peer;
mod provider;
#[cfg(windows)]
mod relay;
mod startup;
#[cfg(test)]
#[path = "../tests/support/share_addresses_cases.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/support/share_backend_cases.rs"]
mod share_backend_cases;
