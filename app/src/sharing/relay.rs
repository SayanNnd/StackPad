use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use stackpad_core::process::RunProcessMembership;

use super::peer::windows::verify_connected_origin;

const MAX_CONNECTIONS: usize = 8;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

fn with_verified_origin<S, W, R>(
    upstream: S,
    verify: impl FnOnce(&S) -> Option<W>,
    forward: impl FnOnce(S) -> R,
) -> Option<R> {
    let witness = verify(&upstream)?;
    let result = forward(upstream);
    drop(witness);
    Some(result)
}

pub(super) struct OriginRelay {
    address: SocketAddrV4,
    gate: Arc<Mutex<RelayState>>,
    origin: Arc<OnceLock<SocketAddr>>,
    listener: Option<JoinHandle<()>>,
}

impl OriginRelay {
    #[cfg(test)]
    pub(super) fn start(
        origin: impl Into<SocketAddr>,
        belongs: RunProcessMembership,
    ) -> io::Result<Self> {
        let origin = origin.into();
        if !is_loopback_origin(origin) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let relay = Self::bind(belongs)?;
        relay.arm(origin)?;
        Ok(relay)
    }

    pub(super) fn bind(belongs: RunProcessMembership) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
        let SocketAddr::V4(address) = listener.local_addr()? else {
            return Err(io::ErrorKind::AddrNotAvailable.into());
        };
        listener.set_nonblocking(true)?;

        let gate = Arc::new(Mutex::new(RelayState::default()));
        let origin = Arc::new(OnceLock::new());
        let listener_gate = Arc::clone(&gate);
        let listener_origin = Arc::clone(&origin);
        let listener = thread::Builder::new()
            .spawn(move || accept_connections(listener, listener_origin, belongs, listener_gate))?;
        Ok(Self {
            address,
            gate,
            origin,
            listener: Some(listener),
        })
    }

    pub(super) fn arm(&self, origin: SocketAddr) -> io::Result<()> {
        if !is_loopback_origin(origin) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if SocketAddr::V4(self.address) == origin {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        self.origin
            .set(origin)
            .map_err(|_| io::ErrorKind::AlreadyExists.into())
    }

    pub(super) fn address(&self) -> SocketAddrV4 {
        self.address
    }
}

fn is_loopback_origin(origin: SocketAddr) -> bool {
    match origin {
        SocketAddr::V4(origin) => origin.ip() == &Ipv4Addr::LOCALHOST && origin.port() != 0,
        SocketAddr::V6(origin) => {
            origin.ip() == &Ipv6Addr::LOCALHOST && origin.scope_id() == 0 && origin.port() != 0
        }
    }
}

impl Drop for OriginRelay {
    fn drop(&mut self) {
        stop(&self.gate);
        if let Some(listener) = self.listener.take() {
            listener.thread().unpark();
            let _ = listener.join();
        }
    }
}

#[derive(Default)]
struct RelayState {
    stopped: bool,
    workers: [Option<Worker>; MAX_CONNECTIONS],
}

struct Worker {
    thread: JoinHandle<()>,
    inbound: TcpStream,
    upstream: Option<TcpStream>,
}

fn stop(gate: &Mutex<RelayState>) {
    let mut state = match gate.lock() {
        Ok(state) => state,
        Err(poisoned) => poisoned.into_inner(),
    };
    if state.stopped {
        return;
    }
    state.stopped = true;
    for worker in state.workers.iter().flatten() {
        let _ = worker.inbound.shutdown(Shutdown::Both);
        if let Some(upstream) = &worker.upstream {
            let _ = upstream.shutdown(Shutdown::Both);
        }
        worker.thread.thread().unpark();
    }
}

fn accept_connections(
    listener: TcpListener,
    origin: Arc<OnceLock<SocketAddr>>,
    belongs: RunProcessMembership,
    gate: Arc<Mutex<RelayState>>,
) {
    let belongs = Arc::new(belongs);
    while let Ok(mut state) = gate.lock() {
        if state.stopped {
            break;
        }
        for worker in &mut state.workers {
            if worker
                .as_ref()
                .is_some_and(|worker| worker.thread.is_finished())
                && let Some(worker) = worker.take()
            {
                let _ = worker.thread.join();
            }
        }
        match listener.accept() {
            Ok((inbound, _)) => {
                let Some(origin) = origin.get().copied() else {
                    drop(inbound);
                    continue;
                };
                if let Some(slot) = state.workers.iter().position(Option::is_none)
                    && let Ok(inbound_shutdown) = inbound.try_clone()
                {
                    let worker_gate = Arc::clone(&gate);
                    let belongs = Arc::clone(&belongs);
                    // The worker takes the gate before connecting, after its slot is installed.
                    if let Ok(thread) = thread::Builder::new().spawn(move || {
                        let _ = relay_connection(
                            inbound,
                            origin,
                            belongs.as_ref().as_ref(),
                            &worker_gate,
                            slot,
                        );
                    }) {
                        state.workers[slot] = Some(Worker {
                            thread,
                            inbound: inbound_shutdown,
                            upstream: None,
                        });
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                drop(state);
                thread::park_timeout(POLL_INTERVAL);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }

    drop(listener);
    stop(&gate);
    let workers = match gate.lock() {
        Ok(mut state) => std::mem::take(&mut state.workers),
        Err(poisoned) => std::mem::take(&mut poisoned.into_inner().workers),
    };
    for worker in workers.into_iter().flatten() {
        let _ = worker.thread.join();
    }
}

fn relay_connection(
    inbound: TcpStream,
    origin: SocketAddr,
    belongs: &dyn Fn(u32) -> bool,
    gate: &Mutex<RelayState>,
    slot: usize,
) -> Option<io::Result<()>> {
    if gate.lock().ok()?.stopped {
        return None;
    }
    let upstream = TcpStream::connect_timeout(&origin, CONNECT_TIMEOUT).ok()?;
    {
        let mut state = gate.lock().ok()?;
        if state.stopped {
            return None;
        }
        state.workers[slot].as_mut()?.upstream = Some(upstream.try_clone().ok()?);
    }

    with_verified_origin(
        upstream,
        |connected| verify_connected_origin(connected, origin, belongs),
        |verified| {
            // Stop may have closed both sockets while verification was pending.
            if gate.lock().map_err(|_| io::ErrorKind::Interrupted)?.stopped {
                return Err(io::ErrorKind::Interrupted.into());
            }
            forward(&inbound, &verified)
        },
    )
}

fn forward(inbound: &TcpStream, upstream: &TcpStream) -> io::Result<()> {
    inbound.set_nonblocking(true)?;
    upstream.set_nonblocking(true)?;
    let mut request = Direction::new();
    let mut response = Direction::new();
    let mut last_progress = Instant::now();
    while !request.eof || !response.eof {
        let request_progress = request.step(inbound, upstream)?;
        let response_progress = response.step(upstream, inbound)?;
        if request_progress || response_progress {
            last_progress = Instant::now();
        } else if last_progress.elapsed() >= IDLE_TIMEOUT {
            return Err(io::ErrorKind::TimedOut.into());
        } else {
            thread::park_timeout(POLL_INTERVAL);
        }
    }
    Ok(())
}

struct Direction {
    buffer: [u8; 8192],
    pending: Range<usize>,
    eof: bool,
}

impl Direction {
    fn new() -> Self {
        Self {
            buffer: [0; 8192],
            pending: 0..0,
            eof: false,
        }
    }

    fn step(&mut self, mut source: &TcpStream, mut target: &TcpStream) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        let result = if self.pending.is_empty() {
            match source.read(&mut self.buffer) {
                Ok(0) => {
                    target.shutdown(Shutdown::Write)?;
                    self.eof = true;
                    return Ok(true);
                }
                Ok(count) => {
                    self.pending = 0..count;
                    return Ok(true);
                }
                Err(error) => error,
            }
        } else {
            match target.write(&self.buffer[self.pending.clone()]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.pending.start += count;
                    return Ok(true);
                }
                Err(error) => error,
            }
        };
        match result.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(false),
            _ => Err(result),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/support/share_relay_cases.rs"]
mod tests;
