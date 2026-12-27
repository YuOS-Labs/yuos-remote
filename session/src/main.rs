//! Yu Remote session: one remote desktop window.
//!
//! The launcher supplies the connection on the command line. After the SSH
//! handshake we report `ssh-host-key <fingerprint>` on stdout and require
//! `trust <fingerprint>` on stdin for an unpinned key. The password follows
//! on stdin (immediately for direct connections). If normal TLS validation
//! fails, we require a matching --rdp-certificate or report `rdp-certificate
//! <fingerprint>` and retry only after `trust <fingerprint>`. We print
//! `connected` on stdout when ready and report errors on stderr.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
#[cfg(windows)]
mod capture;
#[cfg(all(test, windows))]
mod capture_tests;
#[cfg(test)]
mod certificate_tests;
#[cfg(test)]
mod destination_tests;
mod keys;
#[cfg(windows)]
mod location;
#[cfg(test)]
mod password_tests;
#[cfg(test)]
mod reach_tests;
mod render;
mod tunnel;
#[cfg(test)]
mod tunnel_tests;

use std::io::{BufRead, Write};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use ironrdp::client::config::{ClipboardType, ConfigBuilder, Destination};
use ironrdp::client::h264::H264DecoderFactory;
use ironrdp_egfx::decode::{DecodedFrame, DecoderResult, H264Decoder, OpenH264Decoder, YuvMatrix};
use ironrdp::pdu::rdp::capability_sets::MajorPlatformType;
use sha2::{Digest, Sha256};
use winit::dpi::LogicalSize;
use winit::event_loop::EventLoop;

const USAGE: &str = "usage: yuos-remote-session --host HOST --user USER [--port 3389] \
[--ssh [--ssh-port 22] [--ssh-host-key SHA256:...]] [--rdp-certificate FINGERPRINT] [--size WxH] [--fullscreen] \
[--no-clipboard] [--no-sound] [--no-microphone] [--no-camera] [--no-location] [--no-windows-key]\n\
Password on stdin. With --ssh, wait for ssh-host-key <fingerprint> on stdout first.\n\
Without --ssh-host-key, verify the fingerprint and send trust <fingerprint> before the password.\n\
If rdp-certificate <fingerprint> follows, verify it and send trust <fingerprint> to reconnect.";

struct Options {
    host: String,
    port: u16,
    user: String,
    ssh: bool,
    ssh_port: u16,
    ssh_host_key: Option<String>,
    rdp_certificate: Option<String>,
    size: (f64, f64),
    fullscreen: bool,
    resources: Resources,
}

/// What the remote desktop may use of this computer. The camera and the
/// Windows key are only shared from Windows.
#[derive(Clone, Copy)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Resources {
    clipboard: bool,
    sound: bool,
    microphone: bool,
    camera: bool,
    location: bool,
    windows_key: bool,
}

/// OpenH264 converting whole pictures to RGBA with SIMD in BT.709 full range,
/// the graphics pipeline's color space. Offering YUV planes instead would make
/// the library convert them pixel by pixel, which loses chroma in places.
struct Rgba(OpenH264Decoder);

impl H264Decoder for Rgba {
    fn decode(&mut self, data: &[u8]) -> DecoderResult<DecodedFrame> {
        self.0.decode(data)
    }

    fn reset(&mut self) {
        self.0.reset();
    }
}

fn options() -> Result<Options> {
    let mut options = Options {
        host: String::new(),
        port: 3389,
        user: String::new(),
        ssh: false,
        ssh_port: 22,
        ssh_host_key: None,
        rdp_certificate: None,
        size: (1280.0, 800.0),
        fullscreen: false,
        resources: Resources {
            clipboard: true,
            sound: true,
            microphone: true,
            camera: true,
            location: true,
            windows_key: true,
        },
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| anyhow!("{arg} needs a value"));
        match arg.as_str() {
            "--host" => options.host = value()?,
            "--port" => options.port = value()?.parse().context("--port")?,
            "--user" => options.user = value()?,
            "--ssh" => options.ssh = true,
            "--ssh-port" => options.ssh_port = value()?.parse().context("--ssh-port")?,
            "--ssh-host-key" => options.ssh_host_key = Some(value()?),
            "--rdp-certificate" => options.rdp_certificate = Some(value()?),
            "--size" => {
                let size = value()?;
                let (width, height) = size.split_once('x').ok_or_else(|| anyhow!("--size WxH"))?;
                options.size = (width.parse()?, height.parse()?);
            }
            "--fullscreen" => options.fullscreen = true,
            "--no-clipboard" => options.resources.clipboard = false,
            "--no-sound" => options.resources.sound = false,
            "--no-microphone" => options.resources.microphone = false,
            "--no-camera" => options.resources.camera = false,
            "--no-location" => options.resources.location = false,
            "--no-windows-key" => options.resources.windows_key = false,
            _ => bail!("{USAGE}"),
        }
    }
    if options.host.is_empty() || options.user.is_empty() {
        bail!("{USAGE}");
    }
    Ok(options)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("YUOS_REMOTE_LOG").unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .log_internal_errors(false)
        .init();
    if let Err(error) = run() {
        let _ = writeln!(std::io::stderr(), "error: {error:#}");
        std::process::exit(1);
    }
}

pub(crate) fn destination(host: &str, port: u16) -> Destination {
    // TLS needs the bare IPv6 address. Destination adds brackets when displaying the port.
    let host = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .filter(|inner| inner.parse::<std::net::Ipv6Addr>().is_ok())
        .unwrap_or(host);
    Destination::from_parts(host, port)
}

pub(crate) fn read_password(input: &mut impl BufRead) -> Result<String> {
    input.lines().next().context("no password received")?.context("read the password")
}

pub(crate) fn confirm_host_key(input: &mut impl BufRead, fingerprint: &str) -> Result<()> {
    let line = input.lines().next().transpose().context("SSH host key was not confirmed")?;
    if line.as_deref().and_then(|line| line.strip_prefix("trust ")) != Some(fingerprint) {
        bail!("SSH host key was not confirmed");
    }
    Ok(())
}

pub(crate) fn certificate_fingerprint(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(":")
}

pub(crate) enum CertificateStep {
    Accept,
    Ask,
    Refuse,
}

pub(crate) fn certificate_step(expected: Option<&str>, seen: &str) -> CertificateStep {
    match expected {
        None => CertificateStep::Ask,
        Some(known) if known == seen => CertificateStep::Accept,
        Some(_) => CertificateStep::Refuse,
    }
}

/// The pin lasts for the session, but each connection reports its own rejection.
#[derive(Clone, Default)]
struct CertificateCheck {
    expected: Option<String>,
    rejected: Arc<OnceLock<(CertificateStep, String)>>,
}

fn run() -> Result<()> {
    let options = options()?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let (destination, password) = if options.ssh {
        let target = tunnel::Target {
            host: options.host.clone(),
            port: options.ssh_port,
            user: options.user.clone(),
            fingerprint: options.ssh_host_key.clone(),
        };
        let (port, password) = runtime.block_on(tunnel::open(target, options.port, tunnel::Limits::default(), |fingerprint| {
            writeln!(std::io::stdout(), "ssh-host-key {fingerprint}")?;
            std::io::stdout().flush()?;
            let mut input = std::io::stdin().lock();
            if options.ssh_host_key.is_none() {
                confirm_host_key(&mut input, fingerprint)?;
            }
            read_password(&mut input)
        }))?;
        (destination("127.0.0.1", port), password)
    } else {
        (destination(&options.host, options.port), read_password(&mut std::io::stdin().lock())?)
    };

    let event_loop = EventLoop::<app::Event>::with_user_event().build()?;
    let user = options.user.clone();
    let resources = options.resources;
    let connect = Box::new(move |width: u16, height: u16, scale: u32, certificate: CertificateCheck| {
        let config = ConfigBuilder::new()
            .with_destination(destination.clone())
            .with_server_redirection(false)
            .with_certificate_validation_callback(Arc::new(move |der, _, _| {
                let seen = certificate_fingerprint(der);
                match certificate_step(certificate.expected.as_deref(), &seen) {
                    CertificateStep::Accept => true,
                    step => {
                        let _ = certificate.rejected.set((step, seen));
                        false
                    }
                }
            }))
            .with_username(user.clone())
            .with_password(password.clone())
            .with_client_name("Yu Remote")
            .with_client_build(1)
            .with_client_dir("yuos-remote")
            .with_platform(if cfg!(windows) {
                MajorPlatformType::WINDOWS
            } else if cfg!(target_os = "macos") {
                MajorPlatformType::MACINTOSH
            } else {
                MajorPlatformType::UNIX
            })
            .with_credssp(false)
            .with_tls(true)
            .with_autologon(true)
            .with_desktop_width(width)
            .with_desktop_height(height)
            .with_desktop_scale_factor(scale)
            .with_graphics_pipeline(true)
            .with_h264_decoder(Some(H264DecoderFactory::new(|| {
                OpenH264Decoder::new()
                    .ok()
                    .map(|decoder| Box::new(Rgba(decoder.with_yuv_matrix(YuvMatrix::Bt709Full))) as Box<dyn H264Decoder>)
            })))
            // Mouse motion goes out as it happens instead of in batches.
            .with_input_send_interval(Duration::from_millis(1))
            .with_clipboard(if resources.clipboard { ClipboardType::Enable } else { ClipboardType::Disable })
            .with_sound(resources.sound)
            // The remote desktop opens the microphone and camera only while an
            // app uses them.
            .with_audio_capture(resources.microphone)
            .with_location_redirection(resources.location);
        #[cfg(windows)]
        let config = if resources.camera {
            config.with_cameras(ironrdp::client::camera::CameraConfig { redirect_all: true, ..Default::default() })
        } else {
            config
        };
        config.build()
    });
    let mut app = app::App::new(
        format!("{} — Yu Remote", options.host),
        LogicalSize::new(options.size.0, options.size.1),
        options.fullscreen,
        runtime.handle().clone(),
        event_loop.create_proxy(),
        options.rdp_certificate,
        connect,
    );
    #[cfg(windows)]
    {
        app.windows_key = options.resources.windows_key;
    }
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.error {
        bail!(error);
    }
    Ok(())
}
