use std::{
    cell::Cell,
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpListener, TcpStream},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use super::{AFTER_LEASE_DROP, ActiveTunnel, BundledTunnelBackend, TunnelBackend, TunnelFailure};
use crate::AppState;
use crate::sharing::provider::{bundle::test_helper_digest, lookup::AFTER_LOOKUP_DELIVERY};
use crate::sharing::{ShareSnapshot, local_origin};
use stackpad_core::{
    model::{Command, DetectedStack, Instance, InstanceId, InstanceState, Project, ProjectId},
    process::{RunProcessMembership, make_windows_backend},
    store::ProjectStore,
};

const HOST: &str = "offline-preview.trycloudflare.com";
const URL: &str = "https://offline-preview.trycloudflare.com";
const WAIT: Duration = Duration::from_secs(5);
static LOOKUP_ORDERING: Mutex<()> = Mutex::new(());

struct Fixture {
    root: PathBuf,
    resources: PathBuf,
    workspace: PathBuf,
    listener: TcpListener,
    origin: SocketAddrV4,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind test origin");
        listener.set_nonblocking(true).unwrap();
        let SocketAddr::V4(origin) = listener.local_addr().unwrap() else {
            panic!("expected an IPv4 loopback origin");
        };
        let root = loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "stackpad bundled runtime {}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create bundled-backend scratch directory: {error}"),
            }
        };
        let fixture = Self {
            resources: root.join("resources"),
            workspace: root.join("workspaces"),
            root,
            listener,
            origin,
        };
        fs::create_dir_all(fixture.resources.join("tunnel")).unwrap();
        fs::create_dir(&fixture.workspace).unwrap();
        fixture
    }

    fn install_helper(&self) -> [u8; 32] {
        let exe = std::env::current_exe().unwrap();
        let helper = exe
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("stackpad-testhelper.exe");
        let bundled = self.resources.join("tunnel").join("cloudflared.exe");
        fs::copy(helper, &bundled).expect("copy Cargo-built stackpad-testhelper");
        test_helper_digest(&bundled)
    }

    fn backend(&self) -> BundledTunnelBackend {
        BundledTunnelBackend::new(self.resources.clone(), self.workspace.clone())
    }

    fn start_synthetic(
        &self,
        owns_origin: bool,
        resolve: impl FnOnce(String) -> Result<(), TunnelFailure> + Send + 'static,
    ) -> (Box<dyn ActiveTunnel>, mpsc::Receiver<u32>) {
        let expected_pid = if owns_origin { std::process::id() } else { 0 };
        self.start_synthetic_with_membership(move |pid| pid == expected_pid, resolve)
    }

    fn start_synthetic_with_membership(
        &self,
        belongs: impl Fn(u32) -> bool + Send + Sync + 'static,
        resolve: impl FnOnce(String) -> Result<(), TunnelFailure> + Send + 'static,
    ) -> (Box<dyn ActiveTunnel>, mpsc::Receiver<u32>) {
        let pin = self.install_helper();
        let (owner_seen, owners) = mpsc::channel();
        let tunnel = self
            .backend()
            .start_with(
                local_origin(&format!("http://{}", self.origin)).unwrap(),
                Box::new(move |pid| {
                    let _ = owner_seen.send(pid);
                    belongs(pid)
                }),
                pin,
                resolve,
            )
            .expect("accepted synthetic bundle digest must start an active tunnel");
        (tunnel, owners)
    }

    fn assert_zero_payload_probe(&self, owners: &mpsc::Receiver<u32>) {
        assert_eq!(
            owners
                .try_recv()
                .expect("exact origin ownership checked before completion"),
            std::process::id()
        );
        let (mut stream, _) = self.accept_origin_connection();
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        assert_eq!(stream.read(&mut [0]).expect("read probe EOF"), 0);
    }

    fn accept_origin_connection(&self) -> (TcpStream, SocketAddr) {
        wait_for("origin connection", || match self.listener.accept() {
            Ok(connection) => Some(connection),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => None,
            Err(error) => panic!("accept origin connection: {error}"),
        })
    }

    fn assert_no_workspace_on_setup_failure(&self) {
        let seen_cleanup = Rc::new(Cell::new(false));
        let flag = Rc::clone(&seen_cleanup);
        AFTER_LEASE_DROP.with(|hook| {
            assert!(
                hook.replace(Some(Box::new(move |_| flag.set(true))))
                    .is_none()
            )
        });
        let result = self.backend().start(
            local_origin(&format!("http://{}", self.origin)).unwrap(),
            Box::new(|pid| pid == std::process::id()),
        );
        AFTER_LEASE_DROP.with(|hook| drop(hook.take()));
        assert_eq!(result.err(), Some(TunnelFailure::SetupUnavailable));
        assert!(
            !seen_cleanup.get(),
            "setup failure created and cleaned a workspace"
        );
        assert_workspace_empty(&self.workspace);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        check_cleanup(
            "bundled fixture scratch directory",
            remove_fixture_dir(&self.root),
        );
    }
}

fn remove_fixture_dir(path: &Path) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) if transient_fixture_lock(&error) && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("remove owned fixture {}: {error}", path.display()),
                ));
            }
        }
    }
}

#[cfg(windows)]
fn transient_fixture_lock(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

#[cfg(not(windows))]
fn transient_fixture_lock(_: &io::Error) -> bool {
    false
}

fn assert_workspace_empty(workspace: &Path) {
    assert!(fs::read_dir(workspace).unwrap().next().is_none());
}

fn wait_for<T>(description: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        thread::yield_now();
    }
}

#[test]
fn connected_ipv6_probe_remains_identifiable_after_its_deadline() {
    let listener = TcpListener::bind(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 0, 0, 0))
        .expect("bind IPv6 loopback origin");
    listener.set_nonblocking(true).unwrap();
    let origin = listener.local_addr().unwrap();
    let deadline = Instant::now() + Duration::from_millis(300);
    let probe = match super::OriginProbe::start(origin, deadline) {
        Ok(probe) => probe,
        Err(_) => panic!("start numeric IPv6 probe"),
    };
    let (_accepted, _) = wait_for("IPv6 probe connection", || match listener.accept() {
        Ok(connection) => Some(connection),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => None,
        Err(error) => panic!("accept IPv6 probe: {error}"),
    });
    assert!(
        Instant::now() < deadline,
        "IPv6 peer accepted before probe deadline"
    );
    while Instant::now() < deadline {
        thread::yield_now();
    }

    assert!(
        matches!(probe.connected(), Ok(Some(_))),
        "an established IPv6 socket must remain distinguishable from a pending connect timeout"
    );
}

fn poll_completion(tunnel: &mut dyn ActiveTunnel) -> Result<String, TunnelFailure> {
    wait_for("provider startup completion", || tunnel.poll().transpose())
}

struct DnsGate {
    release: mpsc::Sender<()>,
    delivery: mpsc::Receiver<()>,
}

impl DnsGate {
    fn release_and_wait(self) {
        self.release.send(()).unwrap();
        self.delivery
            .recv_timeout(WAIT)
            .expect("lookup worker must attempt result delivery");
    }
}

fn start_gated_dns(
    fixture: &Fixture,
    belongs: impl Fn(u32) -> bool + Send + Sync + 'static,
) -> (Box<dyn ActiveTunnel>, mpsc::Receiver<u32>, DnsGate) {
    let (entered, resolving) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (delivered, delivery) = mpsc::channel();
    let (mut tunnel, owners) = fixture.start_synthetic_with_membership(belongs, move |host| {
        assert_eq!(host, HOST);
        entered.send(()).unwrap();
        released
            .recv_timeout(WAIT)
            .map_err(|_| TunnelFailure::StartupFailed)
    });
    assert!(AFTER_LOOKUP_DELIVERY.replace(Some(delivered)).is_none());
    wait_for("gated DNS resolver to enter", || {
        assert_eq!(tunnel.poll(), Ok(None), "DNS is held at the gate");
        match resolving.try_recv() {
            Ok(()) => Some(()),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(error) => panic!("resolver channel failed: {error:?}"),
        }
    });
    (tunnel, owners, DnsGate { release, delivery })
}

#[test]
fn lookup_ordering_drop_before_dns_release_never_touches_origin() {
    let _ordering = LOOKUP_ORDERING
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let fixture = Fixture::new();
    let (tunnel, owners, dns) = start_gated_dns(&fixture, |pid| pid == std::process::id());

    drop(tunnel);
    dns.release_and_wait();
    assert_workspace_empty(&fixture.workspace);

    let accepted = match fixture.listener.accept() {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => false,
        Err(error) => panic!("accept origin connection: {error}"),
    };
    assert_eq!(
        (accepted, owners.try_iter().collect::<Vec<_>>()),
        (false, vec![]),
        "DNS completion after drop must neither connect nor check membership"
    );
}

#[test]
fn lookup_ordering_membership_revoked_after_dns_delivery_prevents_publication() {
    let _ordering = LOOKUP_ORDERING
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let fixture = Fixture::new();
    let owns_origin = Arc::new(AtomicBool::new(true));
    let membership = Arc::clone(&owns_origin);
    let (mut tunnel, owners, dns) = start_gated_dns(&fixture, move |pid| {
        pid == std::process::id() && membership.load(Ordering::SeqCst)
    });

    dns.release_and_wait();
    owns_origin.store(false, Ordering::SeqCst);

    assert_eq!(
        poll_completion(tunnel.as_mut()),
        Err(TunnelFailure::StartupFailed),
        "DNS completion queued before revocation cannot authorize a preview"
    );
    assert!(matches!(
        tunnel.poll(),
        Ok(None) | Err(TunnelFailure::StartupFailed)
    ));
    fixture.assert_zero_payload_probe(&owners);
    drop(tunnel);
    assert_workspace_empty(&fixture.workspace);
}

#[test]
fn accepted_bundle_waits_for_resolution_then_publishes_once_after_zero_payload_ownership_proof() {
    let fixture = Fixture::new();
    let (entered, resolving) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (mut tunnel, owners) = fixture.start_synthetic(true, move |host| {
        entered
            .send(host)
            .map_err(|_| TunnelFailure::StartupFailed)?;
        released
            .recv_timeout(WAIT)
            .map_err(|_| TunnelFailure::StartupFailed)
    });

    assert_eq!(
        wait_for("synthetic hostname resolver", || {
            assert_eq!(tunnel.poll(), Ok(None), "must wait for the resolver");
            match resolving.try_recv() {
                Ok(host) => Some(host),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(error) => panic!("resolver channel failed: {error:?}"),
            }
        }),
        HOST
    );
    assert_eq!(tunnel.poll(), Ok(None), "resolver is held at the gate");
    assert!(matches!(owners.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert_eq!(fs::read_dir(&fixture.workspace).unwrap().count(), 1);

    release.send(()).unwrap();
    assert_eq!(poll_completion(tunnel.as_mut()).as_deref(), Ok(URL));
    fixture.assert_zero_payload_probe(&owners);
    assert_eq!(
        tunnel.poll(),
        Ok(None),
        "the same URL must not publish twice"
    );

    drop(tunnel);
    assert_workspace_empty(&fixture.workspace);
    let client = TcpStream::connect_timeout(&fixture.origin.into(), WAIT).unwrap();
    let (accepted, _) = fixture.accept_origin_connection();
    assert_eq!(accepted.peer_addr().unwrap(), client.local_addr().unwrap());
}

#[test]
fn resolver_error_prevents_publication() {
    let fixture = Fixture::new();
    let (mut tunnel, owners) = fixture.start_synthetic(true, |host| {
        assert_eq!(host, HOST);
        Err(TunnelFailure::InvalidEndpoint)
    });
    assert_eq!(
        poll_completion(tunnel.as_mut()),
        Err(TunnelFailure::InvalidEndpoint)
    );
    assert!(
        owners.try_recv().is_err(),
        "resolver failure reached origin proof"
    );
    assert!(
        matches!(fixture.listener.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
    );
}

#[test]
fn foreign_origin_prevents_publication_and_receives_no_payload() {
    let fixture = Fixture::new();
    let (mut tunnel, owners) = fixture.start_synthetic(false, |host| {
        assert_eq!(host, HOST);
        Ok(())
    });
    assert_eq!(
        poll_completion(tunnel.as_mut()),
        Err(TunnelFailure::StartupFailed)
    );
    fixture.assert_zero_payload_probe(&owners);
}

#[test]
fn production_start_rejects_missing_helper_before_creating_workspace() {
    Fixture::new().assert_no_workspace_on_setup_failure();
}

#[test]
fn production_start_rejects_wrong_digest_before_creating_workspace() {
    let fixture = Fixture::new();
    assert_ne!(fixture.install_helper(), super::CLOUDFLARED_SHA256);
    fixture.assert_no_workspace_on_setup_failure();
}

struct TestChild(std::process::Child);

impl TestChild {
    fn wait_for_exit(&mut self) -> io::Result<std::process::ExitStatus> {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("test child PID {} did not exit", self.0.id()),
                ));
            }
            thread::yield_now();
        }
    }

    fn cleanup(&mut self) -> io::Result<()> {
        if self.0.try_wait()?.is_none() {
            self.0.kill()?;
            self.wait_for_exit()?;
        }
        Ok(())
    }
}

impl Drop for TestChild {
    fn drop(&mut self) {
        check_cleanup("owned child", self.cleanup());
    }
}

fn check_cleanup(context: &str, result: Result<(), impl std::fmt::Debug>) {
    if let Err(error) = result {
        if thread::panicking() {
            eprintln!("{context} cleanup failed: {error:?}");
        } else {
            panic!("{context} cleanup failed: {error:?}");
        }
    }
}

fn spawn_hidden_test_child(command: &mut std::process::Command) -> TestChild {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    TestChild(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn test-owned child"),
    )
}

struct ListenerReady {
    pid: u32,
    address: SocketAddrV4,
    relay: Option<SocketAddrV4>,
}

fn listener_ready(gate: &Path, name: &str) -> ListenerReady {
    let marker = gate.join(name);
    let ready = wait_for(name, || match fs::read_to_string(&marker) {
        Ok(ready) => Some(ready),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("read {name} readiness marker: {error}"),
    });
    let mut fields = ready.split_whitespace();
    let pid = fields.next().unwrap().parse().unwrap();
    let address: SocketAddrV4 = fields.next().unwrap().parse().unwrap();
    let relay = fields.next().map(|field| field.parse().unwrap());
    assert!(pid != 0 && address.ip().is_loopback() && address.port() != 0);
    assert!(fields.next().is_none(), "unexpected readiness fields");
    ListenerReady {
        pid,
        address,
        relay,
    }
}

struct ProviderProcess {
    ready: ListenerReady,
    handle: std::os::windows::io::OwnedHandle,
}

impl ProviderProcess {
    fn open(ready: ListenerReady) -> Self {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

        // SAFETY: ready contains the PID from the private fixture; request only wait access.
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, ready.pid) };
        assert!(
            !raw.is_null(),
            "open PID {}: {}",
            ready.pid,
            io::Error::last_os_error()
        );
        // SAFETY: OpenProcess returned a new owned handle.
        let handle = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw.cast()) };
        Self { ready, handle }
    }

    fn wait(&self, millis: u32) -> u32 {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;

        // SAFETY: the owned process handle stays live throughout the bounded wait.
        unsafe { WaitForSingleObject(self.handle.as_raw_handle().cast(), millis) }
    }

    fn assert_live(&self) {
        use windows_sys::Win32::Foundation::WAIT_TIMEOUT;

        assert_eq!(
            self.wait(0),
            WAIT_TIMEOUT,
            "PID {} not alive",
            self.ready.pid
        );
        assert_eq!(
            TcpListener::bind(self.ready.address).unwrap_err().kind(),
            io::ErrorKind::AddrInUse,
            "live helper must hold {}",
            self.ready.address
        );
    }

    fn assert_stopped(&self) {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;

        assert_eq!(
            self.wait(WAIT.as_millis().try_into().unwrap()),
            WAIT_OBJECT_0,
            "PID {} survived teardown",
            self.ready.pid
        );
        TcpListener::bind(self.ready.address)
            .expect("provider listener must rebind after teardown");
    }
}

struct ProviderTree {
    gate: PathBuf,
    root: Option<ProviderProcess>,
    leaf: Option<ProviderProcess>,
}

impl ProviderTree {
    fn arm(workspace: &Path) -> Self {
        let gate = workspace.join("teardown-fixture");
        fs::create_dir(&gate).unwrap();
        for name in ["root.lock", "leaf.lock"] {
            fs::File::create(gate.join(name)).unwrap();
        }
        Self {
            gate,
            root: None,
            leaf: None,
        }
    }

    fn observe_live(&mut self) -> SocketAddrV4 {
        self.root = Some(ProviderProcess::open(listener_ready(&self.gate, "root")));
        self.leaf = Some(ProviderProcess::open(listener_ready(&self.gate, "leaf")));
        let root = self.root.as_ref().unwrap();
        let leaf = self.leaf.as_ref().unwrap();
        assert_ne!(root.ready.pid, leaf.ready.pid);
        assert_ne!(root.ready.address, leaf.ready.address);
        root.assert_live();
        leaf.assert_live();
        root.ready.relay.expect("provider's relay argument")
    }

    fn assert_stopped(&self) {
        self.root.as_ref().unwrap().assert_stopped();
        self.leaf.as_ref().unwrap().assert_stopped();
    }

    fn reset(&mut self) {
        self.root = None;
        self.leaf = None;
        for name in ["root", "leaf"] {
            fs::remove_file(self.gate.join(name)).unwrap();
        }
    }

    fn release(&self) -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, WAIT_OBJECT_0};

        // Signal only this private fixture. Its leases cover failures before either PID is read.
        fs::write(self.gate.join("stop"), "stop")?;
        for process in [&self.root, &self.leaf].into_iter().flatten() {
            let result = process.wait(WAIT.as_millis().try_into().unwrap());
            if result != WAIT_OBJECT_0 {
                return Err(io::Error::other(format!(
                    "fixture PID {} did not exit after fallback signal: wait result {result}",
                    process.ready.pid
                )));
            }
        }
        let deadline = Instant::now() + WAIT;
        for name in ["root.lock", "leaf.lock"] {
            loop {
                match fs::OpenOptions::new()
                    .write(true)
                    .share_mode(0)
                    .open(self.gate.join(name))
                {
                    Ok(_) => break,
                    Err(error)
                        if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32)
                            && Instant::now() < deadline =>
                    {
                        thread::yield_now();
                    }
                    Err(error) => return Err(io::Error::other(format!("release {name}: {error}"))),
                }
            }
        }
        Ok(())
    }
}

impl Drop for ProviderTree {
    fn drop(&mut self) {
        check_cleanup("provider fixture", self.release());
    }
}

fn start_teardown_origin(helper: &Path, gate: &Path) -> (TestChild, ListenerReady) {
    fs::create_dir(gate).unwrap();
    let origin = spawn_hidden_test_child(
        std::process::Command::new(helper)
            .arg("teardown-listener")
            .arg(gate)
            .arg("origin"),
    );
    let ready = listener_ready(gate, "origin");
    assert_eq!(ready.pid, origin.0.id());
    (origin, ready)
}

fn assert_origin_survived(origin: &mut TestChild, ready: &ListenerReady) {
    assert!(
        origin.0.try_wait().unwrap().is_none(),
        "origin process exited"
    );
    echo_through(ready.address);
}

fn echo_through(address: SocketAddrV4) -> TcpStream {
    let mut stream = TcpStream::connect_timeout(&address.into(), WAIT).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.set_write_timeout(Some(WAIT)).unwrap();
    stream.write_all(b"s").unwrap();
    let mut byte = [0];
    stream.read_exact(&mut byte).unwrap();
    assert_eq!(&byte, b"s");
    stream
}

#[test]
fn dropping_bundled_tunnel_closes_provider_tree_and_relay_but_leaves_origin_running() {
    let fixture = Fixture::new();
    let pin = fixture.install_helper();
    let helper = fixture.resources.join("tunnel").join("cloudflared.exe");
    let (mut origin, origin_ready) = start_teardown_origin(&helper, &fixture.root.join("origin"));
    let mut providers = ProviderTree::arm(&fixture.workspace);
    let origin_pid = origin_ready.pid;
    let (seen, owners) = mpsc::channel();
    let mut tunnel = fixture
        .backend()
        .start_with(
            local_origin(&format!("http://{}", origin_ready.address)).unwrap(),
            Box::new(move |pid| {
                let _ = seen.send(pid);
                pid == origin_pid
            }),
            pin,
            |host| {
                assert_eq!(host, HOST);
                Ok(())
            },
        )
        .expect("start real bundled tunnel with synthetic provider");
    assert_eq!(poll_completion(tunnel.as_mut()).as_deref(), Ok(URL));
    assert_eq!(owners.try_recv().unwrap(), origin_pid);

    let relay = providers.observe_live();
    let mut idle = echo_through(relay);
    assert_eq!(
        owners.recv_timeout(WAIT).unwrap(),
        origin_pid,
        "relay connected to origin"
    );

    drop(tunnel);

    providers.assert_stopped();
    match idle.read(&mut [0]) {
        Ok(0) => {}
        Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
        result => panic!("relay idle socket was not closed: {result:?}"),
    }
    assert_eq!(
        TcpStream::connect_timeout(&relay.into(), WAIT)
            .unwrap_err()
            .kind(),
        io::ErrorKind::ConnectionRefused,
        "relay listener must be closed"
    );
    assert_origin_survived(&mut origin, &origin_ready);
    let gate = providers.gate.clone();
    drop(providers);
    fs::remove_dir_all(gate).unwrap();
    assert_workspace_empty(&fixture.workspace);
}

#[test]
fn force_killing_bundled_tunnel_host_closes_provider_tree_but_leaves_origin_running() {
    const GATE_ENV: &str = "STACKPAD_BUNDLED_TUNNEL_CRASH_TEST_GATE";

    if let Some(gate) = std::env::var_os(GATE_ENV) {
        let gate = PathBuf::from(gate);
        let workspace = gate.parent().unwrap();
        let resources = workspace.parent().unwrap().join("resources");
        let pin = test_helper_digest(&resources.join("tunnel").join("cloudflared.exe"));
        let origin = listener_ready(&workspace.parent().unwrap().join("origin"), "origin");
        let mut tunnel = BundledTunnelBackend::new(resources, workspace.to_owned())
            .start_with(
                local_origin(&format!("http://{}", origin.address)).unwrap(),
                Box::new(move |pid| pid == origin.pid),
                pin,
                |host| {
                    assert_eq!(host, HOST);
                    Ok(())
                },
            )
            .expect("start bundled tunnel in isolated test host");
        assert_eq!(poll_completion(tunnel.as_mut()).as_deref(), Ok(URL));
        fs::File::create(gate.join("host-ready")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            thread::park_timeout(remaining);
        }
        panic!("parent did not forcibly terminate the isolated tunnel host");
    }

    let fixture = Fixture::new();
    fixture.install_helper();
    let helper = fixture.resources.join("tunnel").join("cloudflared.exe");
    let (mut origin, origin_ready) = start_teardown_origin(&helper, &fixture.root.join("origin"));
    let mut providers = ProviderTree::arm(&fixture.workspace);
    let module = module_path!().split_once("::").unwrap().1;
    let exact_test = format!(
        "{module}::force_killing_bundled_tunnel_host_closes_provider_tree_but_leaves_origin_running"
    );
    let mut host = spawn_hidden_test_child(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &exact_test])
            .env(GATE_ENV, &providers.gate),
    );
    wait_for("isolated tunnel host readiness", || {
        assert!(
            host.0.try_wait().unwrap().is_none(),
            "host exited before readiness"
        );
        providers.gate.join("host-ready").exists().then_some(())
    });
    providers.observe_live();

    host.0
        .kill()
        .expect("forcibly terminate only the isolated test host");
    assert_eq!(
        host.wait_for_exit().unwrap().code(),
        Some(1),
        "expected forced host termination"
    );

    providers.assert_stopped();
    assert_origin_survived(&mut origin, &origin_ready);
}

#[test]
fn provider_fixture_fallback_releases_both_listeners_without_reading_readiness() {
    let fixture = Fixture::new();
    let providers = ProviderTree::arm(&fixture.workspace);
    let (mut tunnel, _) = fixture.start_synthetic(true, |_| Ok(()));
    assert_eq!(poll_completion(tunnel.as_mut()).as_deref(), Ok(URL));
    let gate = providers.gate.clone();
    wait_for("leaf to hold its fixture lease", || {
        gate.join("leaf").exists().then_some(())
    });

    drop(providers);

    for name in ["root", "leaf"] {
        let ready = listener_ready(&gate, name);
        TcpListener::bind(ready.address).expect("fallback must release the listener");
    }
    drop(tunnel);
    fs::remove_dir_all(gate).unwrap();
    assert_workspace_empty(&fixture.workspace);
}

struct OfflineBundledProvider(BundledTunnelBackend, [u8; 32]);

impl TunnelBackend for OfflineBundledProvider {
    fn start(
        &self,
        origin: crate::sharing::LocalOrigin,
        belongs: RunProcessMembership,
    ) -> Result<Box<dyn ActiveTunnel>, TunnelFailure> {
        self.0.start_with(origin, belongs, self.1, |host| {
            assert_eq!(host, HOST);
            Ok(())
        })
    }
}

struct TestApp(AppState);

impl Drop for TestApp {
    fn drop(&mut self) {
        check_cleanup("app", self.0.shutdown());
    }
}

#[test]
fn explicit_share_stop_and_orderly_app_shutdown_close_each_bundled_provider_tree() {
    explicit_share_stop_and_orderly_app_shutdown_close_each_bundled_provider_tree_case(false);
}

#[test]
fn explicit_share_stop_and_orderly_app_shutdown_close_each_bundled_provider_tree_with_localhost() {
    explicit_share_stop_and_orderly_app_shutdown_close_each_bundled_provider_tree_case(true);
}

fn explicit_share_stop_and_orderly_app_shutdown_close_each_bundled_provider_tree_case(
    localhost: bool,
) {
    const PROJECT: &str = "native-share-project";
    const INSTANCE: &str = "native-share-instance";

    let fixture = Fixture::new();
    let pin = fixture.install_helper();
    let helper = fixture.resources.join("tunnel").join("cloudflared.exe");
    let mut providers = ProviderTree::arm(&fixture.workspace);
    let origin_gate = fixture.root.join("origin");
    fs::create_dir(&origin_gate).unwrap();
    let store_path = fixture.root.join("projects.json");
    ProjectStore::open(store_path.clone())
        .add_metadata(&Project {
            id: ProjectId::new(PROJECT.into()).unwrap(),
            name: PROJECT.into(),
            root: fixture.root.clone(),
            instances: vec![Instance {
                id: InstanceId::new(INSTANCE.into()).unwrap(),
                name: INSTANCE.into(),
                working_dir: PathBuf::from("."),
                stack: DetectedStack::Node,
                command: Command {
                    executable: helper,
                    args: vec![
                        "teardown-listener".into(),
                        origin_gate.to_str().unwrap().into(),
                        "origin".into(),
                        if localhost { "localhost" } else { "ipv4" }.into(),
                    ],
                },
                flags: Vec::new(),
                environment: Default::default(),
                manual_url: None,
            }],
            last_run: None,
        })
        .unwrap();
    let mut app = TestApp(AppState::with_backend(
        store_path,
        fixture.root.join("logs"),
        Arc::from(make_windows_backend()),
    ));
    app.0.tunnel_backend = Some(Arc::new(OfflineBundledProvider(fixture.backend(), pin)));
    app.0.instance_start(PROJECT, INSTANCE).unwrap();

    let origin = ProviderProcess::open(listener_ready(&origin_gate, "origin"));
    origin.assert_live();
    let origin_url = if localhost {
        format!("http://localhost:{}", origin.ready.address.port())
    } else {
        format!("http://{}", origin.ready.address)
    };
    if localhost {
        fs::write(
            providers.gate.join("expected-host"),
            format!("localhost:{}", origin.ready.address.port()),
        )
        .unwrap();
    }
    let off = ShareSnapshot::Off {
        origin: Some(origin_url.clone()),
    };
    if localhost {
        let expected_line = format!("http://localhost:{}", origin.ready.address.port());
        wait_for("localhost URL to arrive from running instance", || {
            app.0
                .instance_logs(PROJECT, INSTANCE, &expected_line, false)
                .unwrap()
                .iter()
                .any(|line| line.text.contains(&expected_line))
                .then_some(())
        });
        assert_eq!(
            app.0.share_status(PROJECT, INSTANCE).unwrap(),
            off,
            "detected localhost origin must be exposed by guarded Off status"
        );
    } else {
        wait_for("app to detect origin", || {
            (app.0.share_status(PROJECT, INSTANCE).unwrap() == off).then_some(())
        });
    }
    let start_share = || {
        let started = app.0.share_start(PROJECT, INSTANCE, true).unwrap();
        let ShareSnapshot::Starting { generation, .. } = started else {
            panic!("expected a starting share: {started:?}");
        };
        wait_for("consented bundled share to become live", || {
            match app.0.share_status(PROJECT, INSTANCE).unwrap() {
                ShareSnapshot::Starting { .. } => None,
                live => {
                    assert_eq!(
                        live,
                        ShareSnapshot::Live {
                            origin: origin_url.clone(),
                            generation,
                            url: URL.into(),
                        }
                    );
                    Some(generation)
                }
            }
        })
    };

    let first = start_share();
    providers.observe_live();
    assert_eq!(app.0.share_stop(PROJECT, INSTANCE).unwrap(), off);
    providers.assert_stopped();
    assert_eq!(app.0.share_status(PROJECT, INSTANCE).unwrap(), off);
    assert_eq!(
        app.0.project_detail(PROJECT).unwrap().instances[0].state,
        InstanceState::Running
    );
    origin.assert_live();
    echo_through(origin.ready.address);

    providers.reset();
    assert_ne!(start_share(), first);
    providers.observe_live();
    origin.assert_live();
    app.0.shutdown().unwrap();
    providers.assert_stopped();
    origin.assert_stopped();
    assert_eq!(
        app.0.share_status(PROJECT, INSTANCE).unwrap(),
        ShareSnapshot::Off { origin: None }
    );

    let gate = providers.gate.clone();
    drop(providers);
    fs::remove_dir_all(gate).unwrap();
    assert_workspace_empty(&fixture.workspace);
}
