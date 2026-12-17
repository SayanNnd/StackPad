use crate::sharing::{
    ActiveTunnel, LocalOrigin, TunnelBackend, TunnelFailure,
    peer::windows::verify_connected_origin,
    provider::{
        endpoint::resolve,
        lookup::{EndpointLookup, LookupProof},
        origin_probe::{OriginProbe, ProbeError},
    },
    relay::OriginRelay,
};
use stackpad_core::process::RunProcessMembership;
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

mod http_proxy;
mod wire;

pub(in crate::sharing) struct TunnelmoleBackend;

impl TunnelBackend for TunnelmoleBackend {
    fn start(
        &self,
        origin: LocalOrigin,
        belongs: RunProcessMembership,
    ) -> Result<Box<dyn crate::sharing::ActiveTunnel>, TunnelFailure> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let belongs: Arc<dyn Fn(u32) -> bool + Send + Sync> = Arc::from(belongs);
        let relay_membership = Arc::clone(&belongs);
        let relay = OriginRelay::bind(Box::new(move |pid| relay_membership(pid)))
            .map_err(|_| TunnelFailure::StartupFailed)?;
        let worker = wire::Worker::start(relay.address(), origin.to_string(), deadline)?;
        Ok(Box::new(ActiveTunnelMole {
            worker,
            relay,
            lookup: EndpointLookup::default(),
            endpoint: None,
            live: false,
            candidate: origin.first_candidate(),
            fallback: origin.ipv4_fallback().map(SocketAddr::V4),
            probe: None,
            probe_deadline: None,
            deadline,
            belongs,
        }))
    }
}

struct ActiveTunnelMole {
    worker: wire::Worker,
    relay: OriginRelay,
    lookup: EndpointLookup,
    endpoint: Option<String>,
    live: bool,
    candidate: SocketAddr,
    fallback: Option<SocketAddr>,
    probe: Option<OriginProbe>,
    probe_deadline: Option<Instant>,
    deadline: Instant,
    belongs: Arc<dyn Fn(u32) -> bool + Send + Sync>,
}

impl ActiveTunnel for ActiveTunnelMole {
    fn poll(&mut self) -> Result<Option<String>, TunnelFailure> {
        if !self.worker.is_alive() || (!self.live && Instant::now() >= self.deadline) {
            return Err(TunnelFailure::StartupFailed);
        }
        if self.live {
            return Ok(None);
        }
        if self.endpoint.is_none() {
            let Some(endpoint) = self.worker.take_endpoint()? else {
                return Ok(None);
            };
            self.endpoint = Some(endpoint);
        }
        let endpoint = self
            .endpoint
            .as_deref()
            .ok_or(TunnelFailure::StartupFailed)?;
        let resolve: Arc<dyn Fn(String) -> Result<LookupProof, TunnelFailure> + Send + Sync> =
            Arc::new(|host: String| resolve(&host));
        if !self
            .lookup
            .check_retrying_with(endpoint, Instant::now(), self.deadline, resolve)?
        {
            return Ok(None);
        }
        if !self.worker.check_public_route(endpoint, self.deadline)? {
            if Instant::now() >= self.deadline || !self.worker.is_alive() {
                return Err(TunnelFailure::StartupFailed);
            }
            return Ok(None);
        }
        let probe_deadline = *self.probe_deadline.get_or_insert_with(|| {
            (Instant::now()
                + Duration::from_millis(if self.fallback.is_some() { 2_000 } else { 500 }))
            .min(self.deadline)
        });
        if self.probe.is_none() {
            match OriginProbe::start(
                self.candidate,
                (Instant::now() + Duration::from_millis(500)).min(probe_deadline),
            ) {
                Ok(probe) => self.probe = Some(probe),
                Err(ProbeError::Connect) if self.fallback.is_some() => {
                    self.candidate = self.fallback.take().ok_or(TunnelFailure::StartupFailed)?;
                    self.probe = Some(
                        OriginProbe::start(
                            self.candidate,
                            (Instant::now() + Duration::from_millis(500)).min(probe_deadline),
                        )
                        .map_err(|_| TunnelFailure::StartupFailed)?,
                    );
                }
                Err(_) => return Err(TunnelFailure::StartupFailed),
            }
            return Ok(None);
        }
        let stream = match self
            .probe
            .as_ref()
            .ok_or(TunnelFailure::StartupFailed)?
            .connected()
        {
            Ok(Some(stream)) => stream,
            Ok(None) => return Ok(None),
            Err(ProbeError::Connect) if self.fallback.is_some() => {
                self.probe.take();
                self.candidate = self.fallback.take().ok_or(TunnelFailure::StartupFailed)?;
                self.probe = Some(
                    OriginProbe::start(
                        self.candidate,
                        (Instant::now() + Duration::from_millis(500)).min(probe_deadline),
                    )
                    .map_err(|_| TunnelFailure::StartupFailed)?,
                );
                return Ok(None);
            }
            Err(_) => return Err(TunnelFailure::StartupFailed),
        };
        let owner = verify_connected_origin(stream, self.candidate, self.belongs.as_ref())
            .ok_or(TunnelFailure::StartupFailed)?;
        if Instant::now() >= probe_deadline
            || Instant::now() >= self.deadline
            || !self.worker.is_alive()
        {
            return Err(TunnelFailure::StartupFailed);
        }
        self.relay
            .arm(self.candidate)
            .map_err(|_| TunnelFailure::StartupFailed)?;
        self.probe.take();
        self.worker.allow_requests();
        drop(owner);
        self.live = true;
        self.endpoint
            .take()
            .map(Some)
            .ok_or(TunnelFailure::StartupFailed)
    }
}
