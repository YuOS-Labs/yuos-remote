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
    pub password: String,
    /// `SHA256:…` fingerprint of the host key seen before; `None` trusts the
    /// first key and reports it.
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
        let trusted = self.expected.as_ref().is_none_or(|expected| *expected == fingerprint);
        *self.seen.lock().unwrap() = Some(fingerprint);
        Ok(trusted)
    }
}

/// Sign in over SSH and return the local port that reaches `remote_port` on
/// the remote computer, with the host key fingerprint.
pub async fn open(target: Target, remote_port: u16) -> Result<(u16, String)> {
    let stream = TcpStream::connect((target.host.as_str(), target.port))
        .await
        .with_context(|| format!("connect to {}:{}", target.host, target.port))?;
    stream.set_nodelay(true)?;
    let seen = Arc::new(std::sync::Mutex::new(None));
    let handler = HostKey { expected: target.fingerprint.clone(), seen: seen.clone() };
    let config = Arc::new(client::Config { nodelay: true, ..Default::default() });
    let mut session = match client::connect_stream(config, stream, handler).await {
        Ok(session) => session,
        Err(russh::Error::UnknownKey) => {
            let seen = seen.lock().unwrap().clone().unwrap_or_default();
            bail!("the computer's SSH host key changed (now {seen}); it may not be the computer you added")
        }
        Err(error) => return Err(error).context("SSH handshake"),
    };
    let fingerprint = seen.lock().unwrap().clone().ok_or_else(|| anyhow!("no SSH host key"))?;
    let auth = session.authenticate_password(&target.user, &target.password).await.context("SSH sign-in")?;
    if !auth.success() {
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
    Ok((local_port, fingerprint))
}
