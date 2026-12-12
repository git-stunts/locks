use super::{Bounded, Capture, Clock, Runner};
use std::fs;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct FixedClock<F> {
    deadline: Instant,
    on_deadline: F,
}

impl<F: Fn() + Send + Sync> Clock for FixedClock<F> {
    fn now(&self) -> Instant {
        (self.on_deadline)();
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

#[cfg(target_os = "linux")]
#[test]
fn deadline_returns_while_the_harness_retains_git_output() {
    check_owned_helper("external-writer");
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
with socket.create_connection(("127.0.0.1", int(os.environ["PORT"]))) as control:
    if os.environ["ORDER"] == "external-writer":
        control.sendall(os.getpid().to_bytes(4, "big"))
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
        if control.recv(1) == b"X":
            control.sendall(b"S")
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
    // The harness owns the only peer. Unwinding or exiting closes it, releasing
    // the helper's recv and, in leader-waits mode, the leader's wait.
    let control = Mutex::new(None::<TcpStream>);
    let external_writer = Mutex::new(None);
    let mut paths = vec![dir.clone()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let runner =
        Runner::without_repository(&[("PATH".into(), std::env::join_paths(paths).unwrap())])
            .in_directory(&dir);
    let clock = FixedClock {
        deadline: Instant::now(),
        on_deadline: || {
            let (mut peer, _) = listener.accept().unwrap();
            if order == "external-writer" {
                let mut pid = [0; 4];
                peer.read_exact(&mut pid).unwrap();
                let fd = format!("/proc/{}/fd/2", u32::from_be_bytes(pid));
                *external_writer.lock().unwrap() =
                    Some(fs::OpenOptions::new().write(true).open(fd).unwrap());
            }
            let mut ready = [0];
            peer.read_exact(&mut ready).unwrap();
            assert_eq!(&ready, b"R");
            *control.lock().unwrap() = Some(peer);
        },
    };
    let result = runner.run_bounded(
        &["fixture"],
        &[("PORT", port.as_ref()), ("ORDER", order.as_ref())],
        b"",
        Some((clock.deadline, &clock)),
        Capture::Combined,
    );
    let mut peer = control
        .into_inner()
        .unwrap()
        .expect("helper reached readiness");
    let _ = peer.write_all(b"X");
    let _ = peer.shutdown(Shutdown::Write);
    let mut response = [0];
    let survived = match peer.read(&mut response) {
        Ok(0) => false,
        Ok(_) => {
            assert_eq!(&response, b"S");
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => false,
        Err(e) => panic!("fixture handshake: {e}"),
    };
    fs::remove_dir_all(dir).unwrap();
    assert!(matches!(result, Err(Bounded::Deadline)));
    assert!(!survived, "owned helper answered after deadline cleanup");
}

// Finite lifecycle control: an exited leader remains waitable while a helper
// holds a writer. A premature reap returns immediately, even in the RED case.
#[test]
fn leader_exit_before_eof_preserves_ownership_at_deadline() {
    let clock = FixedClock {
        deadline: Instant::now(),
        on_deadline: || (),
    };
    let mut events = vec!["leader exited; helper owns writer"];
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

/// A stdin peer outside the killed process group must not keep verification
/// past the deadline: writes after POLLOUT cannot block past cancellation.
#[cfg(unix)]
#[test]
fn deadline_returns_while_external_stdin_reader_retains_the_pipe() {
    use std::thread;

    struct WallClock;
    impl Clock for WallClock {
        fn now(&self) -> Instant {
            Instant::now()
        }
        fn sleep(&self, duration: Duration) {
            std::thread::sleep(duration);
        }
    }

    let dir = std::env::temp_dir().join(format!(
        "locks-bounded-git-stdin-retain-{}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let git = dir.join("git");
    fs::write(
        &git,
        r#"#!/usr/bin/env python3
import os, socket, struct, time
with socket.create_connection(("127.0.0.1", int(os.environ["PORT"]))) as control:
    child = os.fork()
    if child == 0:
        os.setpgid(0, 0)
        # Hold the stdin read end open without draining it.
        time.sleep(3600)
        os._exit(0)
    control.sendall(struct.pack(">I", child))
    control.sendall(b"R")
    control.recv(1)
    # Stay alive as the process-group leader until the deadline kill.
    time.sleep(3600)
    os._exit(0)
"#,
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let handshake = thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let mut pid = [0; 4];
        peer.read_exact(&mut pid).unwrap();
        let orphan = i32::try_from(u32::from_be_bytes(pid)).expect("fixture pid fits i32");
        let mut ready = [0];
        peer.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"R");
        let _ = peer.write_all(b"X");
        orphan
    });
    let mut paths = vec![dir.clone()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let runner =
        Runner::without_repository(&[("PATH".into(), std::env::join_paths(paths).unwrap())])
            .in_directory(&dir);
    let clock = WallClock;
    let deadline = Instant::now() + Duration::from_millis(300);
    let input = vec![b'x'; 256 * 1024];
    let started = Instant::now();
    let result = runner.run_bounded(
        &["fixture"],
        &[("PORT", port.as_ref())],
        &input,
        Some((deadline, &clock)),
        Capture::Combined,
    );
    let elapsed = started.elapsed();
    let orphan = handshake.join().expect("control handshake");
    let _ = std::process::Command::new("kill")
        .args(["-9", &orphan.to_string()])
        .status();
    fs::remove_dir_all(&dir).unwrap();
    assert!(matches!(result, Err(Bounded::Deadline)), "{result:?}");
    assert!(
        elapsed < Duration::from_secs(2),
        "bounded stdin write hung for {elapsed:?}"
    );
}
