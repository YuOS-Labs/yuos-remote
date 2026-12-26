//! Yu Remote launcher: the saved computers, their passwords in the system
//! keychain, and one `yuos-remote-session` process per open remote desktop.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
mod host_key_tests;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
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
    /// Asked on the first connection.
    #[serde(default)]
    resources: Option<Resources>,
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

#[derive(Clone, Serialize)]
struct HostKeyEvent<'a> {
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
    input: ChildStdin,
    password: String,
}

enum Session {
    Running,
    Pending(PendingKey),
    Cancelled,
    Failed(String),
}

struct Launcher {
    file: PathBuf,
    computers: Mutex<Vec<Computer>>,
    open: Mutex<HashMap<String, Session>>,
}

impl Launcher {
    fn store(&self, computers: &[Computer]) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(computers).map_err(|error| error.to_string())?;
        let temporary = self.file.with_extension("json.tmp");
        std::fs::write(&temporary, json).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &self.file).map_err(|error| error.to_string())
    }

    fn confirm(&self, id: &str, fingerprint: String, mut pending: PendingKey) -> Result<(), String> {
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
        writeln!(pending.input, "trust {}\n{}", pending.fingerprint, pending.password)
            .map_err(|error| format!("Could not write to the session: {error}"))
    }
}

fn keychain(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYCHAIN, id).map_err(|error| error.to_string())
}

#[tauri::command]
fn list(launcher: State<'_, Launcher>) -> Vec<Computer> {
    launcher.computers.lock().unwrap().clone()
}

/// Add or update a computer. An empty password keeps the stored one.
#[tauri::command]
fn save(launcher: State<'_, Launcher>, mut computer: Computer, password: String) -> Result<Computer, String> {
    let mut computers = launcher.computers.lock().unwrap();
    if computer.id.is_empty() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        computer.id = format!("{nanos:x}");
    }
    if computer.name.trim().is_empty() {
        computer.name = computer.host.clone();
    }
    match computers.iter_mut().find(|existing| existing.id == computer.id) {
        Some(existing) => {
            // A different address is a different machine with a different host key.
            if existing.host != computer.host || existing.ssh_port != computer.ssh_port {
                computer.ssh_host_key = None;
            } else {
                computer.ssh_host_key = existing.ssh_host_key.clone();
            }
            *existing = computer.clone();
        }
        None => {
            computer.ssh_host_key = None;
            computers.push(computer.clone());
        }
    }
    if !password.is_empty() {
        keychain(&computer.id)?.set_password(&password).map_err(|error| error.to_string())?;
    }
    launcher.store(&computers)?;
    Ok(computer)
}

#[tauri::command]
fn remove(launcher: State<'_, Launcher>, id: String) -> Result<(), String> {
    let mut computers = launcher.computers.lock().unwrap();
    computers.retain(|computer| computer.id != id);
    let _ = keychain(&id).and_then(|entry| entry.delete_credential().map_err(|error| error.to_string()));
    launcher.store(&computers)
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
        open.insert(id.clone(), Session::Running);
    }
    let result = start(&app, &computer);
    if result.is_err() {
        launcher.open.lock().unwrap().remove(&id);
    }
    result
}

#[tauri::command]
fn trust(launcher: State<'_, Launcher>, id: String, fingerprint: String, accept: bool) -> Result<(), String> {
    let mut open = launcher.open.lock().unwrap();
    let not_waiting = "This computer is not waiting for SSH host key confirmation.";
    let session = open.get_mut(&id).ok_or(not_waiting)?;
    let previous = std::mem::replace(session, Session::Running);
    let Session::Pending(pending) = previous else {
        *session = previous;
        return Err(not_waiting.into());
    };
    if !accept {
        *session = Session::Cancelled;
        return Ok(());
    }
    if let Err(error) = launcher.confirm(&id, fingerprint, pending) {
        *session = Session::Failed(error.clone());
        return Err(error);
    }
    Ok(())
}

fn handle_host_key(
    app: &AppHandle,
    computer: &Computer,
    key: &str,
    mut input: ChildStdin,
    password: String,
) -> Result<(), String> {
    match host_key_step(computer.ssh_host_key.as_deref(), key) {
        HostKeyStep::SendPassword => writeln!(input, "{password}").map_err(|error| error.to_string()),
        HostKeyStep::Refuse => Err("The computer's SSH host key is invalid or has changed.".into()),
        HostKeyStep::Ask => {
            let pending = PendingKey {
                host: computer.host.clone(),
                port: computer.ssh_port,
                fingerprint: key.to_owned(),
                input,
                password,
            };
            let launcher = app.state::<Launcher>();
            launcher.open.lock().unwrap().insert(computer.id.clone(), Session::Pending(pending));
            let event = HostKeyEvent {
                id: &computer.id,
                name: &computer.name,
                user: &computer.user,
                host: &computer.host,
                fingerprint: key,
            };
            app.emit("host-key", event).map_err(|_| "Could not ask for SSH host key confirmation.".to_owned())
        }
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
    let mut credentials = if computer.ssh {
        Some((input, password))
    } else {
        writeln!(input, "{password}").map_err(|error| error.to_string())?;
        None
    };

    let emit = {
        let app = app.clone();
        let id = computer.id.clone();
        move |state: &'static str, message: Option<String>| {
            let _ = app.emit("session", SessionEvent { id: id.clone(), state, message });
        }
    };
    emit("connecting", None);

    let stdout = child.stdout.take().ok_or("no session output")?;
    let stderr = child.stderr.take().ok_or("no session errors")?;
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
                emit("connected", None);
            } else if let Some(key) = line.strip_prefix("ssh-host-key ") {
                let Some((input, password)) = credentials.take() else { continue };
                if let Err(error) = handle_host_key(&app, &computer, key, input, password) {
                    launcher.open.lock().unwrap().insert(id.clone(), Session::Failed(error));
                }
            }
        }
        drop(credentials);
        let status = child.wait();
        let session = launcher.open.lock().unwrap().remove(id);
        let error = errors.join().ok().flatten();
        match session {
            Some(Session::Cancelled) => return emit("closed", None),
            Some(Session::Failed(reason)) => return emit("failed", Some(reason)),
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&dir)?;
            let file = dir.join("computers.json");
            let computers = std::fs::read(&file)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
            app.manage(Launcher { file, computers: Mutex::new(computers), open: Mutex::default() });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list, save, remove, connect, trust])
        .run(tauri::generate_context!())
        .expect("Yu Remote failed to start");
}
