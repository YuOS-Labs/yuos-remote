//! Yu Remote launcher: the saved computers, their passwords in the system
//! keychain, and one `yuos-remote-session` process per open remote desktop.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
mod certificate_tests;
#[cfg(test)]
mod host_key_tests;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod request_tests;
#[cfg(test)]
mod save_tests;
#[cfg(test)]
mod store_tests;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

const KEYCHAIN: &str = "Yu Remote";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Computer {
    #[serde(default)]
    id: String,
    name: String,
    host: String,
    user: String,
    ssh: bool,
    ssh_port: u16,
    rdp_port: u16,
    #[serde(default)]
    ssh_host_key: Option<String>,
    #[serde(default)]
    rdp_certificate: Option<String>,
    /// Asked on the first connection.
    #[serde(default)]
    resources: Option<Resources>,
}

impl Computer {
    fn same_desktop(&self, other: &Self) -> bool {
        self.host == other.host
            && self.rdp_port == other.rdp_port
            && self.ssh == other.ssh
            && self.ssh_port == other.ssh_port
    }
}

/// What the remote desktop may use of this computer.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resources {
    clipboard: bool,
    sound: bool,
    microphone: bool,
    camera: bool,
    location: bool,
    windows_key: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionEvent {
    id: String,
    state: &'static str,
    message: Option<String>,
}

enum RequestStep {
    HostKey,
    Certificate,
    Ignore,
    Fail(&'static str),
}

fn request_step(kind: &str, awaiting_host_key: bool, pending: bool) -> RequestStep {
    match kind {
        "ssh-host-key" if awaiting_host_key => RequestStep::HostKey,
        "rdp-certificate" if awaiting_host_key => {
            RequestStep::Fail("Received a remote desktop certificate before SSH verification.")
        }
        "rdp-certificate" if pending => {
            RequestStep::Fail("The session requested another confirmation while waiting.")
        }
        "rdp-certificate" => RequestStep::Certificate,
        _ => RequestStep::Ignore,
    }
}

enum HostKeyStep {
    SendPassword,
    Ask,
    Refuse,
}

fn host_key_step(stored: Option<&str>, seen: &str) -> HostKeyStep {
    let valid = seen.strip_prefix("SHA256:").is_some_and(|key| {
        !key.is_empty() && key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
    });
    if !valid {
        return HostKeyStep::Refuse;
    }
    match stored {
        None => HostKeyStep::Ask,
        Some(key) if key == seen => HostKeyStep::SendPassword,
        Some(_) => HostKeyStep::Refuse,
    }
}

enum CertificateStep {
    Trust,
    Remember,
    Ask,
    Refuse,
}

fn certificate_step(stored: Option<&str>, seen: &str, ssh: bool) -> CertificateStep {
    let valid = seen.len() == 95 && seen.bytes().enumerate().all(|(index, byte)| {
        if index % 3 == 2 {
            byte == b':'
        } else {
            matches!(byte, b'0'..=b'9' | b'A'..=b'F')
        }
    });
    if !valid {
        return CertificateStep::Refuse;
    }
    match stored {
        Some(known) if known == seen => CertificateStep::Trust,
        Some(_) => CertificateStep::Refuse,
        None if ssh => CertificateStep::Remember,
        None => CertificateStep::Ask,
    }
}

#[derive(Clone, Serialize)]
struct TrustEvent<'a> {
    id: &'a str,
    name: &'a str,
    user: &'a str,
    host: &'a str,
    fingerprint: &'a str,
}

struct PendingKey {
    host: String,
    port: u16,
    fingerprint: String,
    password: String,
}

enum Pending {
    HostKey(PendingKey),
    Certificate { computer: Computer, fingerprint: String },
}

enum Session {
    Starting,
    Running { child: Child, input: ChildStdin, pending: Option<Pending> },
    Cancelled(Child),
    Failed(String, Child),
}

impl Session {
    fn child(&mut self) -> Option<&mut Child> {
        match self {
            Self::Starting => None,
            Self::Running { child, .. } | Self::Cancelled(child) | Self::Failed(_, child) => Some(child),
        }
    }

    // Drop stdin and any pending confirmation, keeping the child and the first outcome.
    fn close_input(&mut self, error: Option<String>) {
        *self = match std::mem::replace(self, Self::Starting) {
            Self::Running { child, .. } => match error {
                Some(reason) => Self::Failed(reason, child),
                None => Self::Cancelled(child),
            },
            other => other,
        };
    }
}

// std::fs::rename can replace another list between a name check and the move.
#[cfg(windows)]
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }

    let wide = |path: &Path| {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(std::io::ErrorKind::InvalidInput);
        }
        units.push(0);
        Ok(units)
    };
    let (from, to) = (wide(from)?, wide(to)?);
    // Both terminated buffers live through the call. Omit MOVEFILE_REPLACE_EXISTING.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::ffi::{CString, c_char};
    use std::os::unix::ffi::OsStrExt;

    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // Both C strings live through the rename.
    #[cfg(target_os = "macos")]
    let result = {
        unsafe extern "C" {
            fn renamex_np(from: *const c_char, to: *const c_char, flags: u32) -> i32;
        }
        const RENAME_EXCL: u32 = 4;
        unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_EXCL) }
    };
    #[cfg(target_os = "linux")]
    let result = {
        unsafe extern "C" {
            fn renameat2(fd: i32, from: *const c_char, dest_fd: i32, to: *const c_char, flags: u32) -> i32;
        }
        const AT_FDCWD: i32 = -100;
        const RENAME_NOREPLACE: u32 = 1;
        unsafe { renameat2(AT_FDCWD, from.as_ptr(), AT_FDCWD, to.as_ptr(), RENAME_NOREPLACE) }
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn rename_exclusive(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

fn keep_list(file: &Path) -> std::io::Result<PathBuf> {
    for number in 1..=u64::MAX {
        let kept = file.with_file_name(format!("computers-{number}.json"));
        match rename_exclusive(file, &kept) {
            Ok(()) => return Ok(kept),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

enum ListStatus {
    Ready,
    Kept(PathBuf),
    SavingDisabled,
}

struct Launcher {
    file: PathBuf,
    computers: Mutex<Vec<Computer>>,
    open: Mutex<HashMap<String, Session>>,
    list_status: ListStatus,
}

impl Launcher {
    fn read(file: PathBuf) -> Self {
        let computers = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        let (computers, list_status) = match computers {
            Some(list) => (list, ListStatus::Ready),
            None => match keep_list(&file) {
                Ok(kept) => (Vec::new(), ListStatus::Kept(kept)),
                Err(_) => (Vec::new(), ListStatus::SavingDisabled),
            },
        };
        Self { file, computers: Mutex::new(computers), open: Mutex::default(), list_status }
    }

    fn notice(&self) -> Option<String> {
        match &self.list_status {
            ListStatus::Ready => None,
            ListStatus::Kept(path) => Some(format!(
                "Could not read your saved computers. The original list was moved to {}",
                path.display()
            )),
            ListStatus::SavingDisabled => Some(format!(
                "Could not read your saved computers or move the original list. Changes will not be saved until you restart Yu Remote. The list is still at {}",
                self.file.display()
            )),
        }
    }

    fn store(&self, computers: &[Computer]) -> Result<(), String> {
        if matches!(self.list_status, ListStatus::SavingDisabled) {
            return Err("Could not save changes because the original list could not be read or moved.".into());
        }
        let json = serde_json::to_vec_pretty(computers).map_err(|error| error.to_string())?;
        let temporary = self.file.with_extension("json.tmp");
        // A leftover temporary name may link to a list we kept.
        match std::fs::remove_file(&temporary) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        file.write_all(&json).map_err(|error| error.to_string())?;
        drop(file);
        std::fs::rename(&temporary, &self.file).map_err(|error| error.to_string())
    }

    fn save(&self, passwords: &impl Passwords, mut computer: Computer, password: &str) -> Result<Computer, String> {
        let mut computers = self.computers.lock().unwrap();
        let mut updated = computers.clone();
        if computer.id.is_empty() {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
            computer.id = format!("{nanos:x}");
        }
        if computer.name.trim().is_empty() {
            computer.name = computer.host.clone();
        }
        match updated.iter_mut().find(|existing| existing.id == computer.id) {
            Some(existing) => {
                // A different address is a different machine with a different host key.
                if existing.host != computer.host || existing.ssh_port != computer.ssh_port {
                    computer.ssh_host_key = None;
                } else {
                    computer.ssh_host_key = existing.ssh_host_key.clone();
                }
                computer.rdp_certificate = if existing.same_desktop(&computer) {
                    existing.rdp_certificate.clone()
                } else {
                    None
                };
                *existing = computer.clone();
            }
            None => {
                computer.ssh_host_key = None;
                computer.rdp_certificate = None;
                updated.push(computer.clone());
            }
        }
        self.store(&updated)?;
        if !password.is_empty() {
            if let Err(error) = passwords.set(&computer.id, password) {
                // Even if rollback fails, keep the list the user sees so a retry cannot add a duplicate.
                let _ = self.store(&computers);
                return Err(error);
            }
        }
        *computers = updated;
        Ok(computer)
    }

    fn remove(&self, passwords: &impl Passwords, id: &str) -> Result<(), String> {
        let mut computers = self.computers.lock().unwrap();
        let mut updated = computers.clone();
        updated.retain(|computer| computer.id != id);
        if updated.len() == computers.len() {
            return Ok(());
        }
        self.store(&updated)?;
        *computers = updated;
        let _ = passwords.delete(id);
        Ok(())
    }

    fn confirm(&self, id: &str, fingerprint: String, pending: PendingKey, input: &mut ChildStdin) -> Result<(), String> {
        if fingerprint != pending.fingerprint {
            return Err("The SSH host key does not match the one awaiting confirmation.".into());
        }
        let mut computers = self.computers.lock().unwrap();
        let index = computers.iter().position(|computer| computer.id == id).ok_or("This computer was removed.")?;
        let computer = &mut computers[index];
        if !computer.ssh
            || computer.host != pending.host
            || computer.ssh_port != pending.port
            || computer.ssh_host_key.is_some()
        {
            return Err("The SSH settings changed. Connect again to verify the host key.".into());
        }
        computer.ssh_host_key = Some(fingerprint);
        if let Err(error) = self.store(&computers) {
            computers[index].ssh_host_key = None;
            return Err(format!("Could not save the SSH host key: {error}"));
        }
        writeln!(input, "trust {}\n{}", pending.fingerprint, pending.password)
            .map_err(|error| format!("Could not write to the session: {error}"))
    }

    fn remember_certificate(&self, started: &Computer, seen: &str, input: &mut ChildStdin) -> Result<(), String> {
        let mut computers = self.computers.lock().unwrap();
        let index = computers
            .iter()
            .position(|computer| computer.id == started.id)
            .ok_or("This computer was removed. Could not verify its remote desktop certificate.")?;
        let computer = &mut computers[index];
        if !computer.same_desktop(started) || computer.rdp_certificate.is_some() {
            return Err("The connection settings changed. Connect again to verify the remote desktop certificate.".into());
        }
        computer.rdp_certificate = Some(seen.to_owned());
        if let Err(error) = self.store(&computers) {
            computers[index].rdp_certificate = None;
            return Err(format!("Could not save the remote desktop certificate fingerprint: {error}"));
        }
        writeln!(input, "trust {seen}")
            .map_err(|error| format!("Could not write to the session: {error}"))
    }
}

fn keychain(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYCHAIN, id).map_err(|error| error.to_string())
}

trait Passwords {
    fn set(&self, id: &str, password: &str) -> Result<(), String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

struct SystemKeychain;

impl Passwords for SystemKeychain {
    fn set(&self, id: &str, password: &str) -> Result<(), String> {
        keychain(id)?.set_password(password).map_err(|error| error.to_string())
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        keychain(id)?.delete_credential().map_err(|error| error.to_string())
    }
}

#[tauri::command]
fn list(launcher: State<'_, Launcher>) -> Vec<Computer> {
    launcher.computers.lock().unwrap().clone()
}

#[tauri::command]
fn notice(launcher: State<'_, Launcher>) -> Option<String> {
    launcher.notice()
}

/// Add or update a computer. An empty password keeps the stored one.
#[tauri::command]
fn save(launcher: State<'_, Launcher>, computer: Computer, password: String) -> Result<Computer, String> {
    launcher.save(&SystemKeychain, computer, &password)
}

#[tauri::command]
fn remove(launcher: State<'_, Launcher>, id: String) -> Result<(), String> {
    launcher.remove(&SystemKeychain, &id)
}

#[tauri::command]
fn connect(app: AppHandle, launcher: State<'_, Launcher>, id: String) -> Result<(), String> {
    let computer = launcher
        .computers
        .lock()
        .unwrap()
        .iter()
        .find(|computer| computer.id == id)
        .cloned()
        .ok_or("This computer was removed.")?;
    {
        let mut open = launcher.open.lock().unwrap();
        if open.contains_key(&id) {
            return Ok(());
        }
        open.insert(id.clone(), Session::Starting);
    }
    let result = start(&app, &computer);
    if result.is_err() {
        launcher.open.lock().unwrap().remove(&id);
    }
    result
}

#[tauri::command]
fn disconnect(launcher: State<'_, Launcher>, id: String) -> Result<(), String> {
    let mut open = launcher.open.lock().unwrap();
    let Some(session) = open.get_mut(&id) else { return Ok(()) };
    session.close_input(None);
    let Some(child) = session.child() else { return Ok(()) };
    if let Err(error) = child.kill() {
        // The process may have exited on its own when stdin closed.
        if !matches!(child.try_wait(), Ok(Some(_))) {
            return Err(format!("Could not stop the session: {error}"));
        }
    }
    Ok(())
}

#[tauri::command]
fn trust(launcher: State<'_, Launcher>, id: String, fingerprint: String, accept: bool) -> Result<(), String> {
    let mut open = launcher.open.lock().unwrap();
    let not_waiting = "This computer is not waiting for confirmation.";
    let session = open.get_mut(&id).ok_or(not_waiting)?;
    let Session::Running { input, pending, .. } = session else {
        return Err(not_waiting.into());
    };
    let request = pending.take().ok_or(not_waiting)?;
    if !accept {
        session.close_input(None);
        return Ok(());
    }
    let result = match request {
        Pending::HostKey(key) => launcher.confirm(&id, fingerprint, key, input),
        Pending::Certificate { computer, fingerprint: seen } => {
            if fingerprint != seen {
                Err("The remote desktop certificate does not match the one awaiting confirmation.".into())
            } else {
                launcher.remember_certificate(&computer, &seen, input)
            }
        }
    };
    if let Err(error) = result {
        session.close_input(Some(error.clone()));
        return Err(error);
    }
    Ok(())
}

fn handle_host_key(
    computer: &Computer,
    key: &str,
    input: &mut ChildStdin,
    password: String,
) -> Result<Option<Pending>, String> {
    match host_key_step(computer.ssh_host_key.as_deref(), key) {
        HostKeyStep::SendPassword => {
            writeln!(input, "{password}").map_err(|error| error.to_string())?;
            Ok(None)
        }
        HostKeyStep::Refuse => Err("The computer's SSH host key is invalid or has changed.".into()),
        HostKeyStep::Ask => Ok(Some(Pending::HostKey(PendingKey {
            host: computer.host.clone(),
            port: computer.ssh_port,
            fingerprint: key.to_owned(),
            password,
        }))),
    }
}

fn handle_certificate(
    launcher: &Launcher,
    computer: &Computer,
    seen: &str,
    input: &mut ChildStdin,
) -> Result<Option<Pending>, String> {
    match certificate_step(computer.rdp_certificate.as_deref(), seen, computer.ssh) {
        CertificateStep::Trust => {
            writeln!(input, "trust {seen}").map_err(|error| error.to_string())?;
            Ok(None)
        }
        CertificateStep::Remember => {
            launcher.remember_certificate(computer, seen, input)?;
            Ok(None)
        }
        CertificateStep::Ask => Ok(Some(Pending::Certificate {
            computer: computer.clone(),
            fingerprint: seen.to_owned(),
        })),
        CertificateStep::Refuse => Err("The remote desktop certificate is invalid or has changed.".into()),
    }
}

fn start(app: &AppHandle, computer: &Computer) -> Result<(), String> {
    let password = keychain(&computer.id)?
        .get_password()
        .map_err(|_| "Enter the password for this computer again.".to_owned())?;
    let session = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .with_file_name(if cfg!(windows) { "yuos-remote-session.exe" } else { "yuos-remote-session" });
    let mut command = Command::new(session);
    command.args(["--host", &computer.host, "--user", &computer.user, "--port", &computer.rdp_port.to_string()]);
    if computer.ssh {
        command.args(["--ssh", "--ssh-port", &computer.ssh_port.to_string()]);
        if let Some(key) = &computer.ssh_host_key {
            command.args(["--ssh-host-key", key]);
        }
    }
    if let Some(certificate) = &computer.rdp_certificate {
        command.args(["--rdp-certificate", certificate]);
    }
    if let Some(resources) = &computer.resources {
        for (allowed, flag) in [
            (resources.clipboard, "--no-clipboard"),
            (resources.sound, "--no-sound"),
            (resources.microphone, "--no-microphone"),
            (resources.camera, "--no-camera"),
            (resources.location, "--no-location"),
            (resources.windows_key, "--no-windows-key"),
        ] {
            if !allowed {
                command.arg(flag);
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start the session: {error}"))?;
    let mut input = child.stdin.take().ok_or("no session input")?;
    let mut ssh_password = if computer.ssh {
        Some(password)
    } else {
        writeln!(input, "{password}").map_err(|error| error.to_string())?;
        None
    };

    let stdout = child.stdout.take().ok_or("no session output")?;
    let stderr = child.stderr.take().ok_or("no session errors")?;
    // Keep the pipe open after the password for a possible TLS confirmation.
    let launcher = app.state::<Launcher>();
    launcher.open.lock().unwrap().insert(computer.id.clone(), Session::Running { child, input, pending: None });

    let emit = {
        let app = app.clone();
        let id = computer.id.clone();
        move |state: &'static str, message: Option<String>| {
            let _ = app.emit("session", SessionEvent { id: id.clone(), state, message });
        }
    };
    emit("connecting", None);

    let errors = std::thread::spawn(move || {
        BufReader::new(stderr)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| line.strip_prefix("error: ").map(str::to_owned))
            .last()
    });
    let app = app.clone();
    let computer = computer.clone();
    std::thread::spawn(move || {
        let launcher = app.state::<Launcher>();
        let id = &computer.id;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line == "connected" {
                // Ignore buffered output from a session already being closed.
                if matches!(launcher.open.lock().unwrap().get(id), Some(Session::Running { .. })) {
                    emit("connected", None);
                }
                continue;
            }
            let Some((kind, fingerprint)) = line.split_once(' ') else {
                continue;
            };
            let mut open = launcher.open.lock().unwrap();
            let Some(session) = open.get_mut(id) else { break };
            let Session::Running { input, pending, .. } = session else { continue };
            let (event_name, result) = match request_step(kind, ssh_password.is_some(), pending.is_some()) {
                RequestStep::Ignore => continue,
                RequestStep::Fail(reason) => {
                    session.close_input(Some(reason.into()));
                    continue;
                }
                RequestStep::HostKey => {
                    let password = ssh_password.take().expect("awaiting an SSH host key");
                    ("host-key", handle_host_key(&computer, fingerprint, input, password))
                }
                RequestStep::Certificate => {
                    ("rdp-certificate", handle_certificate(&launcher, &computer, fingerprint, input))
                }
            };
            match result {
                Ok(None) => continue,
                Ok(Some(request)) => *pending = Some(request),
                Err(error) => {
                    session.close_input(Some(error));
                    continue;
                }
            }
            drop(open);
            let event = TrustEvent {
                id,
                name: &computer.name,
                user: &computer.user,
                host: &computer.host,
                fingerprint,
            };
            if app.emit(event_name, event).is_err() {
                let what = if kind == "ssh-host-key" { "SSH host key" } else { "remote desktop certificate" };
                let error = format!("Could not ask for {what} confirmation.");
                if let Some(session) = launcher.open.lock().unwrap().get_mut(id) {
                    session.close_input(Some(error));
                }
            }
        }
        // Stdout can close before the process exits. Leave the child available
        // to disconnect between nonblocking checks under the open lock.
        let (status, session) = loop {
            let mut open = launcher.open.lock().unwrap();
            let Some(child) = open.get_mut(id).and_then(Session::child) else { return };
            match child.try_wait() {
                Ok(Some(status)) => break (Ok(status), open.remove(id)),
                Err(error) => break (Err(error), open.remove(id)),
                Ok(None) => {}
            }
            drop(open);
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let error = errors.join().ok().flatten();
        match session {
            Some(Session::Cancelled(_)) => return emit("closed", None),
            Some(Session::Failed(reason, _)) => return emit("failed", Some(reason)),
            _ => {}
        }
        match (status, error) {
            (Ok(status), _) if status.success() => emit("closed", None),
            (_, Some(error)) => emit("failed", Some(error)),
            (Ok(status), None) => emit("failed", Some(format!("The session ended unexpectedly ({status})."))),
            (Err(error), None) => emit("failed", Some(error.to_string())),
        }
    });
    Ok(())
}

fn main() {
    tauri::Builder::default()
        // A second launcher exits while this plugin starts: before setup, so before a window opens or
        // computers.json is read. It is registered first so that no other plugin starts in that launcher.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&dir)?;
            let file = dir.join("computers.json");
            app.manage(Launcher::read(file));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list, notice, save, remove, connect, disconnect, trust])
        .run(tauri::generate_context!())
        .expect("Yu Remote failed to start");
}
