use super::super::peer::verify_peer;
use super::with_verified_origin;
use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::rc::Rc;

const OWNER: u32 = 41;
const REPLACEMENT: u32 = 42;
const PAYLOAD: &[u8] = b"request bytes";

struct ConnectedStream<'a> {
    received: &'a RefCell<Vec<u8>>,
}

impl Write for ConnectedStream<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.received.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn forwards_original_verified_stream_once_while_peer_is_pinned() {
    let received = RefCell::new(Vec::new());
    let upstream = Box::new(ConnectedStream {
        received: &received,
    });
    let original = std::ptr::from_ref(upstream.as_ref());
    let witness = Rc::new(());
    let pinned = Rc::downgrade(&witness);
    let verify_calls = Cell::new(0);
    let forward_calls = Cell::new(0);

    let forwarded = with_verified_origin(
        upstream,
        |connected| {
            assert_eq!(std::ptr::from_ref(connected.as_ref()), original);
            assert!(connected.received.borrow().is_empty());
            verify_calls.set(verify_calls.get() + 1);
            verify_peer(
                || Some(OWNER),
                |pid| (pid == OWNER).then_some(witness),
                |pid| pid == OWNER,
                |_| true,
            )
        },
        |mut connected| {
            assert_eq!(std::ptr::from_ref(connected.as_ref()), original);
            assert_eq!(verify_calls.get(), 1);
            assert!(
                pinned.upgrade().is_some(),
                "peer must stay pinned during forwarding"
            );
            forward_calls.set(forward_calls.get() + 1);
            let mut request = PAYLOAD;
            io::copy(&mut request, &mut connected).expect("write to in-memory stream")
        },
    );

    assert_eq!(forwarded, Some(PAYLOAD.len() as u64));
    assert_eq!(verify_calls.get(), 1);
    assert_eq!(forward_calls.get(), 1);
    assert_eq!(&*received.borrow(), PAYLOAD);
    assert!(
        pinned.upgrade().is_none(),
        "peer pin must be released after forwarding"
    );
}

fn assert_rejected_without_payload(owners: &[Option<u32>], member: Option<u32>) {
    let received = RefCell::new(Vec::new());
    let upstream = ConnectedStream {
        received: &received,
    };
    let mut owners = owners.iter().copied();

    let forwarded = with_verified_origin(
        upstream,
        |_| {
            verify_peer(
                || owners.next().expect("unexpected peer owner read"),
                Some,
                |pid| member == Some(pid),
                |_| true,
            )
        },
        |mut connected| {
            connected
                .write_all(PAYLOAD)
                .expect("write to in-memory stream")
        },
    );

    assert!(forwarded.is_none());
    assert!(
        received.borrow().is_empty(),
        "unverified peer received payload"
    );
}

#[test]
fn unknown_peer_receives_no_payload() {
    assert_rejected_without_payload(&[None], Some(OWNER));
}

#[test]
fn foreign_job_peer_receives_no_payload() {
    assert_rejected_without_payload(&[Some(OWNER)], None);
}

#[test]
fn replacement_peer_on_reused_port_receives_no_payload() {
    assert_rejected_without_payload(&[Some(OWNER), Some(REPLACEMENT)], Some(OWNER));
}

#[cfg(windows)]
mod native {
    use super::super::OriginRelay;
    use stackpad_core::{
        model::{Command, DetectedStack, Instance, InstanceId, ProcessExitCause},
        process::{ProcessEvent, make_windows_backend},
    };
    use std::{
        env, fs,
        io::{self, Read, Write},
        net::{Shutdown, SocketAddrV4, TcpListener, TcpStream},
        path::PathBuf,
        process,
        sync::{Arc, mpsc},
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    const WAIT: Duration = Duration::from_secs(5);
    const MARKER: &str = "owned-origin-marker";
    const RELEASE: &str = "release-origin";

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn wait_for_origin_line(received: &mpsc::Receiver<ProcessEvent>, prefix: &str) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(ProcessEvent::Line { line, .. }) => {
                    if let Some(value) = line.text.strip_prefix(prefix) {
                        return value.to_owned();
                    }
                }
                Ok(ProcessEvent::LogPreview { .. }) => {}
                Ok(ProcessEvent::Exited { exit, .. }) => {
                    panic!("owned .cmd run exited before {prefix:?}: {exit:?}");
                }
                Err(error) => panic!("owned child did not report {prefix:?}: {error}"),
            }
        }
    }

    fn relay_client(address: SocketAddrV4) -> TcpStream {
        let stream = TcpStream::connect_timeout(&address.into(), WAIT).expect("connect to relay");
        stream.set_read_timeout(Some(WAIT)).expect("read timeout");
        stream.set_write_timeout(Some(WAIT)).expect("write timeout");
        stream
    }

    fn accept_relay_connection(listener: &TcpListener) -> TcpStream {
        listener.set_nonblocking(true).expect("nonblocking accept");
        let deadline = Instant::now() + WAIT;
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::park_timeout(Duration::from_millis(1));
                }
                Err(error) => panic!("replacement listener did not accept relay upstream: {error}"),
            }
        };
        stream.set_nonblocking(false).expect("blocking read");
        stream.set_read_timeout(Some(WAIT)).expect("read timeout");
        stream
    }

    fn assert_closed_without_bytes(mut stream: TcpStream, peer: &str) {
        match stream.read(&mut [0]) {
            Ok(0) => {}
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
            result => panic!("{peer}: expected EOF/reset with zero bytes, got {result:?}"),
        }
    }

    #[test]
    fn native_cmd_child_origin_forwards_and_rebound_foreign_socket_gets_no_bytes_ipv4() {
        native_cmd_child_origin_forwards_and_rebound_foreign_socket_gets_no_bytes("ipv4");
    }

    #[test]
    fn native_cmd_child_origin_forwards_and_rebound_foreign_socket_gets_no_bytes_ipv6() {
        native_cmd_child_origin_forwards_and_rebound_foreign_socket_gets_no_bytes("ipv6");
    }

    fn native_cmd_child_origin_forwards_and_rebound_foreign_socket_gets_no_bytes(family: &str) {
        let helper = env::current_exe()
            .expect("test executable")
            .parent()
            .and_then(|deps| deps.parent())
            .expect("Cargo profile directory")
            .join("stackpad-testhelper.exe");
        assert!(helper.is_file(), "build stackpad-testhelper before testing");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root =
            env::temp_dir().join(format!("stackpad origin relay {}-{unique}", process::id()));
        fs::create_dir(&root).expect("create relay test scratch directory");
        let scratch = Scratch(root);
        let launcher = scratch.0.join("run origin.cmd");
        fs::copy(helper, scratch.0.join("test helper.exe")).expect("copy Cargo-built helper");
        fs::write(
            &launcher,
            b"@echo off\r\n\"%~dp0test helper.exe\" relay-origin-echo %*\r\n",
        )
        .expect("write local .cmd launcher");
        let instance = Instance {
            id: InstanceId::new("relay-native-origin".into()).expect("instance ID"),
            name: "native relay origin".into(),
            working_dir: scratch.0.clone(),
            stack: DetectedStack::Unknown,
            command: Command {
                executable: launcher,
                args: vec![MARKER.into(), RELEASE.into(), family.into()],
            },
            flags: Vec::new(),
            environment: Default::default(),
            manual_url: None,
        };
        let (events, received) = mpsc::channel();
        // On failure, drop the backend before the token so it can tear down the job.
        let (run, backend) = {
            let backend = make_windows_backend();
            let run = backend
                .start(&instance, events)
                .expect("start owned .cmd run");
            (run, backend)
        };
        let membership = Arc::new(
            backend
                .run_process_membership(run.as_ref())
                .expect("exact Windows run membership"),
        );
        let ready = wait_for_origin_line(&received, "relay-origin-ready ");
        let (child_pid, port) = ready.split_once(' ').expect("ready PID and port");
        let child_pid = child_pid.parse::<u32>().expect("child PID");
        let origin: std::net::SocketAddr = port.parse().expect("origin address");
        let foreign_pid = process::id();
        assert_ne!(child_pid, foreign_pid);
        assert!(membership(child_pid));
        assert!(!membership(foreign_pid));
        let (checked, checks) = mpsc::channel();
        let relay_membership = Arc::clone(&membership);
        let relay = OriginRelay::start(
            origin,
            Box::new(move |pid| {
                let belongs = relay_membership(pid);
                let _ = checked.send((pid, belongs));
                belongs
            }),
        );
        let relay = match relay {
            Ok(relay) => relay,
            Err(error) => {
                backend
                    .stop(run.as_ref())
                    .expect("stop owned run after relay rejection");
                panic!("start native origin relay: {error}");
            }
        };
        let address = relay.address();
        let mut client = relay_client(address);
        client
            .write_all(MARKER.as_bytes())
            .expect("send owned marker");
        let mut echoed = [0; MARKER.len()];
        client
            .read_exact(&mut echoed)
            .expect("read owned child echo");
        assert_eq!(echoed, MARKER.as_bytes());
        assert_eq!(
            checks.recv_timeout(WAIT).expect("owned TCP owner"),
            (child_pid, true)
        );
        // Let the child receive EOF before it closes its accepted socket, leaving its port reusable.
        client
            .shutdown(Shutdown::Write)
            .expect("finish owned request");
        assert_eq!(client.read(&mut [0]).expect("owned response EOF"), 0);

        fs::write(scratch.0.join(RELEASE), b"").expect("signal child to release the listener");
        assert_eq!(
            wait_for_origin_line(&received, "relay-origin-released ")
                .parse::<u32>()
                .expect("released child PID"),
            child_pid
        );
        assert!(
            membership(child_pid),
            "child must still belong to the live run after releasing its listener"
        );
        let replacement = TcpListener::bind(origin).expect("rebind live child's released port");
        let client = {
            // Queue bytes before the relay can open the upstream connection.
            let _gate = relay.gate.lock().expect("relay accept gate");
            let mut client = relay_client(address);
            client
                .write_all(b"rebound-origin-marker")
                .expect("queue replacement marker");
            client
        };
        let foreign = accept_relay_connection(&replacement);
        assert_closed_without_bytes(foreign, "foreign origin");
        assert_closed_without_bytes(client, "rejected relay client");
        assert_eq!(
            checks.recv_timeout(WAIT).expect("foreign TCP owner"),
            (foreign_pid, false)
        );
        assert!(
            membership(child_pid),
            "the owned child must still belong to the live run after foreign rejection"
        );

        backend.stop(run.as_ref()).expect("stop only the owned run");
        let deadline = Instant::now() + WAIT;
        loop {
            match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(ProcessEvent::Exited { instance_id, exit }) => {
                    assert_eq!(instance_id, instance.id);
                    assert_eq!(exit.cause, ProcessExitCause::RequestedStop);
                    break;
                }
                Ok(ProcessEvent::Line { .. } | ProcessEvent::LogPreview { .. }) => {}
                Err(error) => panic!("owned launcher and job did not finish after Stop: {error}"),
            }
        }
        assert!(
            !membership(child_pid),
            "Stop must invalidate run membership"
        );

        drop(replacement);
        drop(relay);
        TcpListener::bind(origin).expect("origin port released");
        TcpListener::bind(address).expect("relay port released");
    }
}
