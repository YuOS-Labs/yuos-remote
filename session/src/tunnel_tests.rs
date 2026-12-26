//! Every step of opening the tunnel has a time limit, so that a computer
//! that stops answering ends the attempt instead of leaving it waiting.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use russh::Channel;
use russh::keys::PrivateKey;
use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::server::{Auth, ChannelOpenHandle, Handler, Msg, Session};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use crate::tunnel::{Limits, Target, config, open, within};

const SHORT: Duration = Duration::from_millis(200);
/// Enough for a step that works, on a busy machine too.
const BRIEF: Duration = Duration::from_secs(1);
/// Far below the default limits, far above `SHORT` and `BRIEF`.
const SOON: Duration = Duration::from_secs(5);
const PASSWORD: &str = "the password";

fn target(port: u16) -> Target {
    Target { host: "127.0.0.1".into(), port, user: "user".into(), fingerprint: None }
}

/// The attempt has to end by itself; a test must not wait for it forever.
async fn ended<T>(attempt: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    within("the attempt", SOON * 2, attempt).await.expect("the attempt was still going")
}

async fn failure(port: u16, limits: Limits) -> String {
    let result = ended(open(target(port), 3389, limits, |_| panic!("asked for the password"))).await;
    format!("{:#}", result.unwrap_err())
}

/// Accepts one connection, sends `greeting` and then says nothing more.
/// The receiver is told when the other side hangs up.
async fn quiet_server(greeting: &'static [u8]) -> (u16, oneshot::Receiver<()>) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let (hung_up, told) = oneshot::channel();
    tokio::spawn(async move {
        let (mut connection, _) = server.accept().await.unwrap();
        connection.write_all(greeting).await.unwrap();
        let mut received = [0; 1024];
        while matches!(connection.read(&mut received).await, Ok(1..)) {}
        let _ = hung_up.send(());
    });
    (port, told)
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
    let (port, hung_up) = quiet_server(b"").await;
    let started = Instant::now();
    let error = failure(port, Limits { handshake: SHORT, ..Limits::default() }).await;
    assert_eq!(error, "SSH handshake timed out");
    assert!(started.elapsed() < SOON);
    assert!(matches!(within("hang up", SOON, hung_up).await, Ok(Ok(()))), "the connection was left open");
}

#[tokio::test]
async fn a_server_that_stops_after_its_greeting_ends_the_handshake() {
    let (port, hung_up) = quiet_server(b"SSH-2.0-quiet\r\n").await;
    let started = Instant::now();
    let error = failure(port, Limits { handshake: SHORT, ..Limits::default() }).await;
    assert_eq!(error, "SSH handshake timed out");
    assert!(started.elapsed() < SOON);
    // Giving up must not leave the half-made connection behind.
    assert!(matches!(within("hang up", SOON, hung_up).await, Ok(Ok(()))), "the connection was left open");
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

// The tests below sign in to a computer that runs inside the test.

/// What the computer at the other end does.
#[derive(Clone, Copy, Default)]
struct Computer {
    /// Never answers a password.
    ignores_sign_in: bool,
    /// Never answers the first request for a channel.
    ignores_first_channel: bool,
}

#[derive(Default)]
struct Seen {
    connections: AtomicUsize,
    hung_up: AtomicUsize,
    passwords: AtomicUsize,
    channels: AtomicUsize,
}

struct Connection {
    computer: Computer,
    seen: Arc<Seen>,
    /// Dropping a request would refuse it.
    unanswered: Vec<(Channel<Msg>, ChannelOpenHandle)>,
}

impl Handler for Connection {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.seen.passwords.fetch_add(1, SeqCst);
        if self.computer.ignores_sign_in {
            std::future::pending::<()>().await;
        }
        Ok(if password == PASSWORD { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _from: &str,
        _from_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let first = self.seen.channels.fetch_add(1, SeqCst) == 0;
        if first && self.computer.ignores_first_channel {
            self.unanswered.push((channel, reply));
            return Ok(());
        }
        reply.accept().await;
        let desktop = (host.to_owned(), port as u16);
        tokio::spawn(async move {
            if let Ok(mut desktop) = TcpStream::connect(desktop).await {
                let _ = tokio::io::copy_bidirectional(&mut channel.into_stream(), &mut desktop).await;
            }
        });
        Ok(())
    }
}

/// Starts the computer. Returns its SSH port and what it has seen.
async fn computer(computer: Computer) -> (u16, Arc<Seen>) {
    let config = Arc::new(russh::server::Config {
        keys: vec![PrivateKey::from(Ed25519Keypair::from_seed(&[7; 32]))],
        auth_rejection_time: Duration::ZERO,
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Seen::default());
    let all = seen.clone();
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            all.connections.fetch_add(1, SeqCst);
            let (config, seen) = (config.clone(), all.clone());
            tokio::spawn(async move {
                // A server busy with a request it never answers doesn't read
                // its connection, so it wouldn't notice the other side hanging
                // up. The pipe in between lets the test see it.
                let (near, far) = tokio::io::duplex(1 << 20);
                let connection = Connection { computer, seen: seen.clone(), unanswered: Vec::new() };
                let server = tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, far, connection).await {
                        let _ = session.await;
                    }
                });
                let (mut from_client, mut to_client) = socket.into_split();
                let (mut from_server, mut to_server) = tokio::io::split(near);
                let answers = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut from_server, &mut to_client).await;
                    let _ = to_client.shutdown().await;
                });
                let _ = tokio::io::copy(&mut from_client, &mut to_server).await;
                seen.hung_up.fetch_add(1, SeqCst);
                server.abort();
                answers.abort();
            });
        }
    });
    (port, seen)
}

/// Stands in for the remote desktop service: sends back what it receives.
async fn desktop() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut connection, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let (mut received, mut back) = connection.split();
                let _ = tokio::io::copy(&mut received, &mut back).await;
            });
        }
    });
    port
}

/// The network between here and `port`. Once `dead` is set nothing gets
/// through in either direction and nothing is closed, like a pulled cable.
async fn link(port: u16, dead: Arc<AtomicBool>) -> u16 {
    async fn carry(mut from: impl AsyncReadExt + Unpin, mut to: impl AsyncWriteExt + Unpin, dead: Arc<AtomicBool>) {
        let mut data = vec![0; 65536];
        loop {
            let count = from.read(&mut data).await.unwrap_or(0);
            if dead.load(SeqCst) {
                std::future::pending::<()>().await;
            }
            if count == 0 || to.write_all(&data[..count]).await.is_err() {
                return;
            }
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let near = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (here, _) = listener.accept().await.unwrap();
            let there = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let (from_here, to_here) = here.into_split();
            let (from_there, to_there) = there.into_split();
            tokio::spawn(carry(from_here, to_there, dead.clone()));
            tokio::spawn(carry(from_there, to_here, dead.clone()));
        }
    });
    near
}

async fn reaches(count: &AtomicUsize, wanted: usize) -> bool {
    let started = Instant::now();
    while count.load(SeqCst) < wanted {
        if started.elapsed() > SOON {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
}

/// Sends two bytes through the tunnel and waits for them to come back.
async fn answers(connection: &mut TcpStream) -> bool {
    let echo = async {
        connection.write_all(b"hi").await?;
        let mut back = [0; 2];
        connection.read_exact(&mut back).await?;
        std::io::Result::Ok(back == *b"hi")
    };
    matches!(within("echo", SOON, echo).await, Ok(Ok(true)))
}

/// Whether the connection is closed from the other side before long.
async fn ends(connection: &mut TcpStream) -> bool {
    let mut received = [0; 16];
    matches!(within("end", SOON, connection.read(&mut received)).await, Ok(Ok(0) | Err(_)))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_gets_no_answer_ends_and_is_not_tried_again() {
    let (port, seen) = computer(Computer { ignores_sign_in: true, ..Computer::default() }).await;
    let started = Instant::now();
    let limits = Limits { sign_in: SHORT, ..Limits::default() };
    let result = ended(open(target(port), 3389, limits, |_| Ok(PASSWORD.into()))).await;
    assert_eq!(format!("{:#}", result.unwrap_err()), "SSH sign-in timed out");
    assert!(started.elapsed() >= SHORT);
    assert!(started.elapsed() < SOON);
    assert!(reaches(&seen.hung_up, 1).await, "the connection was left open");
    // The computer may have counted the password; sending it again could
    // lock the account.
    tokio::time::sleep(BRIEF).await;
    assert_eq!(seen.connections.load(SeqCst), 1);
    assert_eq!(seen.passwords.load(SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_the_user_has_no_limit() {
    let (port, seen) = computer(Computer::default()).await;
    let desktop = desktop().await;
    let limits = Limits { handshake: BRIEF, sign_in: BRIEF, channel: BRIEF, keepalive: BRIEF, ..Limits::default() };
    let slow_user = |_: &str| {
        std::thread::sleep(BRIEF * 3);
        Ok(PASSWORD.into())
    };
    let (local, password) = open(target(port), desktop, limits, slow_user).await.unwrap();
    assert_eq!(password, PASSWORD);
    let mut connection = TcpStream::connect(("127.0.0.1", local)).await.unwrap();
    assert!(answers(&mut connection).await);
    assert_eq!(seen.connections.load(SeqCst), 1);
    assert_eq!(seen.passwords.load(SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_that_gets_no_answer_ends_only_that_connection() {
    let (port, _seen) = computer(Computer { ignores_first_channel: true, ..Computer::default() }).await;
    let desktop = desktop().await;
    let limits = Limits { channel: BRIEF, ..Limits::default() };
    let (local, _) = open(target(port), desktop, limits, |_| Ok(PASSWORD.into())).await.unwrap();
    let mut stuck = TcpStream::connect(("127.0.0.1", local)).await.unwrap();
    assert!(ends(&mut stuck).await, "the connection was left waiting");
    let mut next = TcpStream::connect(("127.0.0.1", local)).await.unwrap();
    assert!(answers(&mut next).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_goes_dead_ends_the_tunnel() {
    let (port, _seen) = computer(Computer::default()).await;
    let desktop = desktop().await;
    let dead = Arc::new(AtomicBool::new(false));
    let port = link(port, dead.clone()).await;
    let keepalive = Duration::from_millis(300);
    let limits = Limits { keepalive, ..Limits::default() };
    let (local, _) = open(target(port), desktop, limits, |_| Ok(PASSWORD.into())).await.unwrap();
    let mut connection = TcpStream::connect(("127.0.0.1", local)).await.unwrap();
    assert!(answers(&mut connection).await);
    // A desktop nobody touches for a while is not a dead connection.
    tokio::time::sleep(keepalive * 8).await;
    assert!(answers(&mut connection).await);
    dead.store(true, SeqCst);
    assert!(ends(&mut connection).await, "nothing noticed that the link is dead");
}
