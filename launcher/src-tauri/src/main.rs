//! Yu Remote launcher: the saved computers, their passwords in the system
//! keychain, and one `yuos-remote-session` process per open remote desktop.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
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

struct Launcher {
    file: PathBuf,
    computers: Mutex<Vec<Computer>>,
    open: Mutex<HashSet<String>>,
}

impl Launcher {
    fn store(&self, computers: &[Computer]) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(computers).map_err(|error| error.to_string())?;
        let temporary = self.file.with_extension("json.tmp");
        std::fs::write(&temporary, json).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &self.file).map_err(|error| error.to_string())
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
    if !launcher.open.lock().unwrap().insert(id.clone()) {
        return Ok(());
    }
    let result = start(&app, &computer);
    if result.is_err() {
        launcher.open.lock().unwrap().remove(&id);
    }
    result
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
    child
        .stdin
        .take()
        .ok_or("no session input")?
        .write_all(format!("{password}\n").as_bytes())
        .map_err(|error| error.to_string())?;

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
    let id = computer.id.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line == "connected" {
                emit("connected", None);
            } else if let Some(key) = line.strip_prefix("ssh-host-key ") {
                remember_host_key(&app, &id, key);
            }
        }
        let status = child.wait();
        let error = errors.join().ok().flatten();
        app.state::<Launcher>().open.lock().unwrap().remove(&id);
        match (status, error) {
            (Ok(status), _) if status.success() => emit("closed", None),
            (_, Some(error)) => emit("failed", Some(error)),
            (Ok(status), None) => emit("failed", Some(format!("The session ended unexpectedly ({status})."))),
            (Err(error), None) => emit("failed", Some(error.to_string())),
        }
    });
    Ok(())
}

/// The first host key seen for a computer is trusted from then on.
fn remember_host_key(app: &AppHandle, id: &str, key: &str) {
    let launcher = app.state::<Launcher>();
    let mut computers = launcher.computers.lock().unwrap();
    if let Some(computer) = computers.iter_mut().find(|computer| computer.id == id && computer.ssh_host_key.is_none()) {
        computer.ssh_host_key = Some(key.to_owned());
        let _ = launcher.store(&computers);
    }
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
        .invoke_handler(tauri::generate_handler![list, save, remove, connect])
        .run(tauri::generate_context!())
        .expect("Yu Remote failed to start");
}
