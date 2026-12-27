//! SSH tunnel to the remote desktop service, which listens only on the remote
//! computer's loopback address. The RDP client connects to a local port; each
//! connection (reconnects included) gets its own SSH `direct-tcpip` channel.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use russh::client::{self, Handler};
use russh::keys::HashAlg;
use russh::keys::PublicKeyOrCertificate;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// Time limits for each network operation and the interval between probes.
pub struct Limits {
    pub connect: Duration,
    pub handshake: Duration,
    pub sign_in: Duration,
    pub channel: Duration,
    pub keepalive: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(15),
            handshake: Duration::from_secs(15),
            sign_in: Duration::from_secs(30),
            channel: Duration::from_secs(15),
            keepalive: Duration::from_secs(15),
        }
    }
}

pub async fn within<T>(what: &str, limit: Duration, work: impl Future<Output = T>) -> Result<T> {
    tokio::time::timeout(limit, work).await.map_err(|_| anyhow!("{what} timed out"))
}

/// Try addresses in order, allowing each one the full time limit.
pub(crate) async fn first_reachable<S>(
    what: &str,
    addresses: impl IntoIterator<Item = SocketAddr>,
    limit: Duration,
    connect: impl AsyncFn(SocketAddr) -> io::Result<S>,
) -> Result<S> {
    let mut last_error = None;
    for address in addresses {
        last_error = Some(match within(what, limit, connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => anyhow::Error::new(error).context(what.to_owned()),
            Err(timeout) => timeout,
        });
    }
    Err(last_error.unwrap_or_else(|| anyhow!("{what}: no addresses resolved")))
}

pub fn config(limits: &Limits) -> client::Config {
    client::Config {
        keepalive_interval: Some(limits.keepalive),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    }
}

pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    /// A saved `SHA256:…` host key fingerprint. With `None`, the launcher
    /// must confirm the key from this handshake before supplying a password.
    pub fingerprint: Option<String>,
}

struct HostKey {
    expected: Option<String>,
    seen: Arc<std::sync::Mutex<Option<String>>>,
}

impl Handler for HostKey {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let fingerprint = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.fingerprint(HashAlg::Sha256).to_string(),
            PublicKeyOrCertificate::Certificate(certificate) => {
                certificate.public_key().fingerprint(HashAlg::Sha256).to_string()
            }
        };
        let mut seen = self.seen.lock().unwrap();
        let matches = self.expected.as_ref().or(seen.as_ref()).is_none_or(|expected| *expected == fingerprint);
        seen.get_or_insert(fingerprint);
        Ok(matches)
    }
}

// russh spawns its session before key exchange finishes. Dropping connect_stream
// alone leaves that task waiting on the socket. Dropping the sender wakes it
// and aborts I/O, while a successful sign-in disables cancellation.
struct SshStream {
    tcp: TcpStream,
    signed_in: oneshot::Receiver<()>,
}

impl SshStream {
    fn check_setup(&mut self, cx: &mut TaskContext<'_>) -> io::Result<()> {
        if !self.signed_in.is_terminated() && let Poll::Ready(Err(_)) = Pin::new(&mut self.signed_in).poll(cx) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        Ok(())
    }
}

impl AsyncRead for SshStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        self.check_setup(cx)?;
        Pin::new(&mut self.tcp).poll_read(cx, buf)
    }
}

impl AsyncWrite for SshStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        self.check_setup(cx)?;
        Pin::new(&mut self.tcp).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}

struct Handshake {
    session: client::Handle<HostKey>,
    fingerprint: String,
    signed_in: oneshot::Sender<()>,
}

async fn handshake(target: &Target, limits: &Limits) -> Result<Handshake> {
    let what = format!("connect to {}:{}", target.host, target.port);
    let lookup = tokio::net::lookup_host((target.host.as_str(), target.port));
    let addresses = within(&what, limits.connect, lookup).await?.with_context(|| what.clone())?;
    let stream = first_reachable(&what, addresses, limits.connect, TcpStream::connect).await?;
    stream.set_nodelay(true)?;
    let seen = Arc::new(std::sync::Mutex::new(None));
    let handler = HostKey { expected: target.fingerprint.clone(), seen: seen.clone() };
    let (signed_in, receiver) = oneshot::channel();
    let stream = SshStream { tcp: stream, signed_in: receiver };
    let exchange = client::connect_stream(Arc::new(config(limits)), stream, handler);
    let session = match within("SSH handshake", limits.handshake, exchange).await? {
        Ok(session) => session,
        Err(russh::Error::UnknownKey) => {
            let seen = seen.lock().unwrap().clone().unwrap_or_default();
            bail!("the computer's SSH host key changed (now {seen}); it may not be the computer you added")
        }
        Err(error) => return Err(error).context("SSH handshake"),
    };
    let fingerprint = seen.lock().unwrap().clone().ok_or_else(|| anyhow!("no SSH host key"))?;
    Ok(Handshake { session, fingerprint, signed_in })
}

/// Ask for the password only after key exchange. Return it with the local
/// tunnel port so the desktop can sign in with the same credentials.
pub async fn open(
    mut target: Target,
    remote_port: u16,
    limits: Limits,
    request_password: impl FnOnce(&str) -> Result<String>,
) -> Result<(u16, String)> {
    let mut ssh = handshake(&target, &limits).await?;
    let password = request_password(&ssh.fingerprint)?;

    // The login grace period may have expired while the user checked the key.
    // Only SendError proves russh couldn't enqueue the password. A lost
    // reply can mean the server already counted a failed sign-in.
    let sign_in = async |session: &mut client::Handle<HostKey>| {
        within("SSH sign-in", limits.sign_in, session.authenticate_password(&target.user, &password)).await
    };
    let mut auth = sign_in(&mut ssh.session).await?;
    if matches!(auth, Err(russh::Error::SendError)) {
        target.fingerprint = Some(ssh.fingerprint);
        ssh = handshake(&target, &limits).await?;
        auth = sign_in(&mut ssh.session).await?;
    }
    if !auth.context("SSH sign-in")?.success() {
        bail!("SSH sign-in was refused for {}", target.user);
    }

    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let local_port = listener.local_addr()?.port();
    let _ = ssh.signed_in.send(());
    let session = Arc::new(ssh.session);
    tokio::spawn(async move {
        while let Ok((mut local, _)) = listener.accept().await {
            let session = session.clone();
            tokio::spawn(async move {
                let result: Result<()> = async {
                    local.set_nodelay(true)?;
                    let what = "open the remote desktop channel";
                    let open = session.channel_open_direct_tcpip(
                        "127.0.0.1", u32::from(remote_port), "127.0.0.1", u32::from(local_port),
                    );
                    let channel = within(what, limits.channel, open).await?.context(what)?;
                    let mut remote = channel.into_stream();
                    tokio::io::copy_bidirectional(&mut local, &mut remote).await?;
                    Ok(())
                }
                .await;
                if let Err(error) = result {
                    tracing::debug!(error = %format!("{error:#}"), "SSH tunnel connection closed");
                }
            });
        }
    });
    Ok((local_port, password))
}
