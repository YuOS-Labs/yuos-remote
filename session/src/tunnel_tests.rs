//! Every step of opening the tunnel has a time limit, so that a computer
//! that stops answering ends the attempt instead of leaving it waiting.

use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

use crate::tunnel::{Limits, Target, config, open, within};

const SHORT: Duration = Duration::from_millis(200);
/// Far below the default limits, far above `SHORT`.
const SOON: Duration = Duration::from_secs(5);

fn target(port: u16) -> Target {
    Target { host: "127.0.0.1".into(), port, user: "user".into(), fingerprint: None }
}

async fn failure(port: u16, limits: Limits) -> String {
    let result = open(target(port), 3389, limits, |_| panic!("asked for the password")).await;
    format!("{:#}", result.unwrap_err())
}

#[tokio::test]
async fn within_passes_the_result_on() {
    assert_eq!(within("answer", SOON, async { 7 }).await.unwrap(), 7);
}

#[tokio::test]
async fn within_gives_up_at_the_limit() {
    let started = Instant::now();
    let error = within("answer", SHORT, std::future::pending::<()>()).await.unwrap_err();
    assert_eq!(error.to_string(), "answer timed out");
    assert!(started.elapsed() >= SHORT);
    assert!(started.elapsed() < SOON);
}

#[tokio::test]
async fn a_server_that_says_nothing_ends_the_handshake() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let silent = tokio::spawn(async move {
        let _connection = server.accept().await.unwrap();
        std::future::pending::<()>().await;
    });
    let started = Instant::now();
    let error = failure(port, Limits { handshake: SHORT, ..Limits::default() }).await;
    assert_eq!(error, "SSH handshake timed out");
    assert!(started.elapsed() < SOON);
    silent.abort();
}

#[tokio::test]
async fn a_server_that_stops_after_its_greeting_ends_the_handshake() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let quiet = tokio::spawn(async move {
        let (mut connection, _) = server.accept().await.unwrap();
        connection.write_all(b"SSH-2.0-quiet\r\n").await.unwrap();
        std::future::pending::<()>().await;
    });
    let started = Instant::now();
    let error = failure(port, Limits { handshake: SHORT, ..Limits::default() }).await;
    assert_eq!(error, "SSH handshake timed out");
    assert!(started.elapsed() < SOON);
    quiet.abort();
}

#[tokio::test]
async fn a_refused_connection_is_still_reported_as_such() {
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let error = failure(port, Limits::default()).await;
    assert!(error.starts_with(&format!("connect to 127.0.0.1:{port}: ")), "{error}");
    assert!(!error.contains("timed out"), "{error}");
}

#[test]
fn the_default_limits_end_an_attempt_within_a_minute() {
    let limits = Limits::default();
    for limit in [limits.connect, limits.handshake, limits.sign_in, limits.channel, limits.keepalive] {
        assert!(limit >= Duration::from_secs(5), "{limit:?}");
        assert!(limit <= Duration::from_secs(60), "{limit:?}");
    }
}

#[test]
fn an_open_tunnel_checks_that_the_computer_still_answers() {
    let limits = Limits { keepalive: Duration::from_secs(7), ..Limits::default() };
    let config = config(&limits);
    assert_eq!(config.keepalive_interval, Some(Duration::from_secs(7)));
    assert!((1..=5).contains(&config.keepalive_max), "{}", config.keepalive_max);
    // A desktop nobody touches for a while is not a dead connection.
    assert_eq!(config.inactivity_timeout, None);
    assert!(config.nodelay);
}
