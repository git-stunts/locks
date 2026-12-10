//! The helper exits on release, control socket EOF, or its independent safety timeout.
//! Timeouts on fixture sockets are setup guards. Only `FixedClock` expires Git.
use super::{Bounded, Capture, Clock, Runner};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct FixedClock {
    deadline: Instant,
    ready: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Clock for FixedClock {
    fn now(&self) -> Instant {
        self.ready
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        self.deadline
    }

    fn sleep(&self, _: Duration) {
        panic!("the first clock read reaches the deadline");
    }
}

#[test]
fn deadline_terminates_owned_helper() {
    check_owned_helper("leader-waits");
}

#[test]
fn deadline_drains_inherited_stdout_after_leader_exit() {
    check_owned_helper("leader-exits");
}

fn check_owned_helper(order: &str) {
    let dir =
        std::env::temp_dir().join(format!("locks-bounded-git-{order}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let git = dir.join("git");
    fs::write(
        &git,
        r#"#!/usr/bin/env python3
import os, socket
with socket.create_connection(("127.0.0.1", int(os.environ["PORT"])), timeout=10) as control:
    leader_exits = os.environ["ORDER"] == "leader-exits"
    leader_done, leader_lifetime = os.pipe()
    if os.fork() == 0:
        os.close(leader_lifetime)
        if leader_exits:
            # The leader keeps the sole writer until _exit closes it.
            assert os.read(leader_done, 1) == b""
            os.write(1, b"fixture output")
        else:
            os.close(1)
        os.close(leader_done)
        os.close(0)
        os.close(2)
        control.sendall(b"R")
        try:
            control.recv(1)
        except socket.timeout:
            pass
        control.sendall(b"S")  # Normal exit, including safety teardown, fails the witness.
        os._exit(0)
    if leader_exits:
        os._exit(7)
    os.wait()
"#,
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let (ready, receiver) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let observer = std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut byte = [0];
        peer.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"R");
        ready.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(10)).unwrap();
        let _ = peer.write_all(b"X");
        match peer.read(&mut byte) {
            Ok(0) => false,
            Ok(_) => {
                assert_eq!(&byte, b"S");
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => false,
            Err(e) => panic!("fixture handshake: {e}"),
        }
    });
    let mut paths = vec![dir.clone()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let runner =
        Runner::without_repository(&[("PATH".into(), std::env::join_paths(paths).unwrap())])
            .in_directory(&dir);
    let clock = FixedClock {
        deadline: Instant::now(),
        ready: Mutex::new(receiver),
    };
    let result = runner.run_bounded(
        &["fixture"],
        &[("PORT", port.as_ref()), ("ORDER", order.as_ref())],
        b"",
        Some((clock.deadline, &clock)),
        Capture::Combined,
    );
    release.send(()).unwrap();
    let survived = observer.join().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(matches!(result, Err(Bounded::Deadline)));
    assert!(!survived, "owned helper answered after deadline cleanup");
}

// Finite lifecycle control: an exited leader remains waitable while a helper
// holds a writer. A premature reap returns immediately, even in the RED case.
#[test]
fn leader_exit_before_eof_preserves_ownership_at_deadline() {
    let (ready, receiver) = std::sync::mpsc::channel();
    let clock = FixedClock {
        deadline: Instant::now(),
        ready: Mutex::new(receiver),
    };
    let mut events = vec!["leader exited; helper owns writer"];
    ready.send(()).unwrap();
    let status = super::wait_for_completion(
        &mut events,
        clock.deadline,
        &clock,
        || false,
        |events| {
            events.push("reaped");
            Ok(Some(7))
        },
        |events| {
            events.extend(["group signaled", "helper closed writer"]);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(status, None, "leader exit alone completed the call");
    assert_eq!(
        events,
        [
            "leader exited; helper owns writer",
            "group signaled",
            "helper closed writer"
        ]
    );
}

#[test]
fn eof_before_leader_exit_preserves_status() {
    assert_eq!(
        super::completed_status(true, || Ok(None::<i32>)).unwrap(),
        None
    );
    assert_eq!(
        super::completed_status(true, || Ok(Some(7))).unwrap(),
        Some(7)
    );
}
