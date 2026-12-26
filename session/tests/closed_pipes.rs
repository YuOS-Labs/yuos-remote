//! The launcher reads what a session prints. When the launcher goes away, the
//! session has to keep working, and report a failure through its exit code,
//! instead of panicking on a closed pipe.

use std::io::{ErrorKind, Read};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn session() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yuos-remote-session"));
    command.args(["--host", "127.0.0.1", "--user", "user"]);
    command
}

#[test]
fn a_failure_is_reported_on_stderr() {
    let output = session().stdin(Stdio::null()).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stderr).trim_end(), "error: no password received");
    assert!(output.stdout.is_empty());
}

#[test]
fn a_failure_keeps_its_exit_code_when_nobody_reads_the_output() {
    let mut child =
        session().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // The session waits for the password, so the pipes are closed before it reports anything.
    drop(child.stdout.take());
    drop(child.stderr.take());
    drop(child.stdin.take());
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

#[test]
fn log_output_does_not_end_the_session_when_nobody_reads_it() {
    // An SSH server that hangs up, so that the session logs and then fails.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port().to_string();
    let mut child = session()
        .args(["--ssh", "--ssh-port", &port])
        .env("YUOS_REMOTE_LOG", "trace")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    // Wait for the session to connect, but not forever: one that ended before
    // it got that far would leave the test waiting.
    server.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let connection = loop {
        match server.accept() {
            Ok((connection, _)) => break connection,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if child.try_wait().unwrap().is_some() {
                    panic!("the session ended before it connected");
                }
                if started.elapsed() >= Duration::from_secs(30) {
                    let _ = child.kill();
                    panic!("the session never connected");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("{error}"),
        }
    };
    drop(connection);
    let mut printed = String::new();
    child.stdout.take().unwrap().read_to_string(&mut printed).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
    assert!(printed.is_empty());
}
