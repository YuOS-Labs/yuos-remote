//! SSH tunnel to the remote desktop service, which listens only on the remote
//! computer's loopback address. The RDP client connects to a local port; each
//! connection (reconnects included) gets its own SSH `direct-tcpip` channel.

use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use russh::client::{self, Handler};
use russh::keys::HashAlg;
use russh::keys::PublicKeyOrCertificate;
use tokio::net::{TcpListener, TcpStream};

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

async fn handshake(target: &Target) -> Result<(client::Handle<HostKey>, String)> {
    let stream = TcpStream::connect((target.host.as_str(), target.port))
        .await
        .with_context(|| format!("connect to {}:{}", target.host, target.port))?;
    stream.set_nodelay(true)?;
    let seen = Arc::new(std::sync::Mutex::new(None));
    let handler = HostKey { expected: target.fingerprint.clone(), seen: seen.clone() };
    let config = Arc::new(client::Config { nodelay: true, ..Default::default() });
    let session = match client::connect_stream(config, stream, handler).await {
        Ok(session) => session,
        Err(russh::Error::UnknownKey) => {
            let seen = seen.lock().unwrap().clone().unwrap_or_default();
            bail!("the computer's SSH host key changed (now {seen}); it may not be the computer you added")
        }
        Err(error) => return Err(error).context("SSH handshake"),
    };
    let fingerprint = seen.lock().unwrap().clone().ok_or_else(|| anyhow!("no SSH host key"))?;
    Ok((session, fingerprint))
}

/// Ask for the password only after key exchange. Return it with the local
/// tunnel port so the desktop can sign in with the same credentials.
pub async fn open(
    mut target: Target,
    remote_port: u16,
    request_password: impl FnOnce(&str) -> Result<String>,
) -> Result<(u16, String)> {
    let (mut session, fingerprint) = handshake(&target).await?;
    let password = request_password(&fingerprint)?;

    // The login grace period may have expired while the user checked the key.
    // Only SendError proves russh couldn't enqueue the password. A lost
    // reply can mean the server already counted a failed sign-in.
    let mut auth = session.authenticate_password(&target.user, &password).await;
    if matches!(auth, Err(russh::Error::SendError)) {
        target.fingerprint = Some(fingerprint);
        (session, _) = handshake(&target).await?;
        auth = session.authenticate_password(&target.user, &password).await;
    }
    if !auth.context("SSH sign-in")?.success() {
        bail!("SSH sign-in was refused for {}", target.user);
    }

    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let local_port = listener.local_addr()?.port();
    let session = Arc::new(session);
    tokio::spawn(async move {
        while let Ok((mut local, _)) = listener.accept().await {
            let session = session.clone();
            tokio::spawn(async move {
                let result: Result<()> = async {
                    local.set_nodelay(true)?;
                    let channel = session
                        .channel_open_direct_tcpip("127.0.0.1", u32::from(remote_port), "127.0.0.1", u32::from(local_port))
                        .await
                        .context("open the remote desktop channel")?;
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
