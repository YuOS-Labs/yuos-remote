//! A name can stand for several addresses. One that doesn't answer must not
//! use up the time in which another one would have.

use std::io;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use tokio::net::TcpListener;

use crate::tunnel::{Limits, Target, first_reachable, open};

const SHORT: Duration = Duration::from_millis(200);
/// Far above `SHORT`.
const SOON: Duration = Duration::from_secs(5);

/// From a range reserved for examples. Nothing is really sent there: the
/// tests bring their own way to "connect".
fn address(last: u8) -> SocketAddr {
    SocketAddr::from(([192, 0, 2, last], 22))
}

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionRefused, "nobody listens there")
}

fn failure<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => "it connected".into(),
        Err(error) => format!("{error:#}"),
    }
}

/// The call has to end by itself; a test must not wait for it forever.
async fn ended<T>(call: impl Future<Output = T>) -> T {
    tokio::time::timeout(SOON * 2, call).await.expect("it was still trying")
}

/// Marks an attempt that was given up, the way a dropped socket is closed.
struct Attempt<'a>(&'a AtomicBool);

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

#[tokio::test]
async fn the_first_address_that_answers_is_used() {
    let tried = Mutex::new(Vec::new());
    let connect = async |to: SocketAddr| {
        tried.lock().unwrap().push(to);
        io::Result::Ok(to)
    };
    let reached = first_reachable("connect", [address(1), address(2)], SOON, connect).await.unwrap();
    assert_eq!(reached, address(1));
    assert_eq!(*tried.lock().unwrap(), [address(1)]);
}

#[tokio::test]
async fn an_address_that_refuses_is_passed_over_at_once() {
    let connect = async |to: SocketAddr| if to == address(1) { Err(refused()) } else { Ok(to) };
    let started = Instant::now();
    let reached = first_reachable("connect", [address(1), address(2)], SOON, connect).await.unwrap();
    assert_eq!(reached, address(2));
    assert!(started.elapsed() < SOON / 2, "{:?}", started.elapsed());
}

#[tokio::test]
async fn an_address_that_does_not_answer_is_given_up_at_the_limit() {
    let given_up = AtomicBool::new(false);
    let given_up_before_the_next = AtomicBool::new(false);
    let connect = async |to: SocketAddr| {
        if to == address(1) {
            let _attempt = Attempt(&given_up);
            std::future::pending::<()>().await;
        }
        given_up_before_the_next.store(given_up.load(SeqCst), SeqCst);
        io::Result::Ok(to)
    };
    let started = Instant::now();
    let reached = ended(first_reachable("connect", [address(1), address(2)], SHORT, connect)).await.unwrap();
    assert_eq!(reached, address(2));
    assert!(started.elapsed() >= SHORT);
    assert!(started.elapsed() < SOON);
    // A half-made connection must not stay open while the next one is tried.
    assert!(given_up_before_the_next.load(SeqCst), "the attempt that got no answer was still going");
}

#[tokio::test]
async fn every_address_gets_the_whole_limit() {
    let limit = Duration::from_secs(1);
    let connect = async |to: SocketAddr| {
        // Each answer comes within the limit; both together don't.
        tokio::time::sleep(limit * 6 / 10).await;
        if to == address(1) { Err(refused()) } else { Ok(to) }
    };
    let reached = first_reachable("connect", [address(1), address(2)], limit, connect).await.unwrap();
    assert_eq!(reached, address(2));
}

#[tokio::test]
async fn when_no_address_answers_the_attempt_times_out() {
    let connect = async |_: SocketAddr| std::future::pending::<io::Result<()>>().await;
    let started = Instant::now();
    let result = ended(first_reachable("connect", [address(1), address(2)], SHORT, connect)).await;
    assert_eq!(failure(result), "connect timed out");
    assert!(started.elapsed() >= SHORT * 2);
    assert!(started.elapsed() < SOON);
}

#[tokio::test]
async fn the_last_address_gives_the_reason() {
    let silent_then_refused = async |to: SocketAddr| {
        if to == address(1) {
            std::future::pending::<()>().await;
        }
        io::Result::<()>::Err(refused())
    };
    let result = ended(first_reachable("connect", [address(1), address(2)], SHORT, silent_then_refused)).await;
    assert_eq!(failure(result), "connect: nobody listens there");

    let refused_then_silent = async |to: SocketAddr| {
        if to == address(2) {
            std::future::pending::<()>().await;
        }
        io::Result::<()>::Err(refused())
    };
    let result = ended(first_reachable("connect", [address(1), address(2)], SHORT, refused_then_silent)).await;
    assert_eq!(failure(result), "connect timed out");
}

#[tokio::test]
async fn no_address_at_all_is_a_failure() {
    let connect = async |_: SocketAddr| -> io::Result<()> { panic!("there is nothing to connect to") };
    let result = first_reachable("connect", [], SOON, connect).await;
    let failure = failure(result);
    assert!(failure.starts_with("connect"), "{failure}");
    assert_ne!(failure, "connect timed out");
}

/// `localhost` is usually two addresses, and the server here listens on one.
/// Where the other one takes a while to refuse (Windows: two seconds), it
/// must not use up the time for the one that listens.
#[tokio::test]
async fn a_name_with_several_addresses_reaches_the_one_that_listens() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let silent = tokio::spawn(async move {
        let _connection = server.accept().await.unwrap();
        std::future::pending::<()>().await;
    });
    let target = Target { host: "localhost".into(), port, user: "user".into(), fingerprint: None };
    let limits = Limits { connect: Duration::from_secs(1), handshake: SHORT, ..Limits::default() };
    let result = ended(open(target, 3389, limits, |_| panic!("asked for the password"))).await;
    // Getting as far as the handshake means the connection was made.
    assert_eq!(failure(result), "SSH handshake timed out");
    silent.abort();
}

/// Looking a name up has the connect limit too. The lookup runs on a thread
/// of its own; here the only such thread is busy, so the lookup can't start.
#[test]
fn a_name_that_takes_too_long_to_look_up_ends_the_attempt() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(1).build().unwrap();
    runtime.block_on(async {
        let busy = tokio::task::spawn_blocking(|| std::thread::sleep(SHORT * 5));
        let target = Target { host: "localhost".into(), port: 22, user: "user".into(), fingerprint: None };
        let limits = Limits { connect: SHORT, ..Limits::default() };
        let started = Instant::now();
        let result = ended(open(target, 3389, limits, |_| panic!("asked for the password"))).await;
        assert_eq!(failure(result), "connect to localhost:22 timed out");
        assert!(started.elapsed() < SHORT * 4, "{:?}", started.elapsed());
        busy.await.unwrap();
    });
}
