//! The launcher reads what a session prints. When the launcher goes away, the
//! session has to keep working, and report a failure through its exit code,
//! instead of panicking on a closed pipe.

use std::io::Read;
use std::net::TcpListener;
use std::process::{Command, Stdio};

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
    drop(server.accept().unwrap());
    let mut printed = String::new();
    child.stdout.take().unwrap().read_to_string(&mut printed).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
    assert!(printed.is_empty());
}
