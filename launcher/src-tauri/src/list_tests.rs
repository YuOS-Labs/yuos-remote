//! What the launcher does with the list of saved computers when it starts,
//! and how it keeps a list it could not read from being replaced.
//!
//! `Launcher::read(file)` reads the list. `Launcher::notice()` is what the
//! user has to be told about it, or `None` when there is nothing to tell.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{Computer, Launcher};

const SAVED: &str = r#"[
  {
    "id": "a1",
    "name": "Studio",
    "host": "studio.example",
    "user": "yu",
    "ssh": true,
    "sshPort": 22,
    "rdpPort": 3389,
    "sshHostKey": "SHA256:abc",
    "rdpCertificate": null,
    "resources": null
  },
  {
    "id": "b2",
    "name": "Laptop",
    "host": "10.0.0.7",
    "user": "yu",
    "ssh": false,
    "sshPort": 22,
    "rdpPort": 3390
  }
]"#;

/// A folder of its own for one test, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("yuos-remote-list-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn with(content: impl AsRef<[u8]>) -> Self {
        let folder = Self::new();
        fs::write(folder.file(), content).unwrap();
        folder
    }

    fn file(&self) -> PathBuf {
        self.0.join("computers.json")
    }

    /// Everything in the folder except the list itself, with its content.
    fn others(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut others: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| *path != self.file())
            .map(|path| {
                let content = fs::read(&path).unwrap();
                (path, content)
            })
            .collect();
        others.sort();
        others
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn computer(id: &str) -> Computer {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": "Desk",
        "host": "desk.example",
        "user": "yu",
        "ssh": true,
        "sshPort": 22,
        "rdpPort": 3389,
    }))
    .unwrap()
}

fn ids(launcher: &Launcher) -> Vec<String> {
    launcher.computers.lock().unwrap().iter().map(|computer| computer.id.clone()).collect()
}

/// Lists that are there but cannot be used.
fn unusable() -> Vec<Vec<u8>> {
    vec![
        b"{not json".to_vec(),
        Vec::new(),
        b"{}".to_vec(),
        b"[1, 2]".to_vec(),
        b"\xff\xfe\x00list".to_vec(),
        // Cut off in the middle.
        SAVED.as_bytes()[..SAVED.len() / 2].to_vec(),
        // One computer has no address.
        SAVED.replace(r#""host": "10.0.0.7","#, "").into_bytes(),
        // A port that is not a port.
        SAVED.replace("3390", "\"rdp\"").into_bytes(),
    ]
}

#[test]
fn no_file_is_an_empty_list() {
    let folder = Folder::new();
    let launcher = Launcher::read(folder.file());
    assert!(ids(&launcher).is_empty());
    assert_eq!(launcher.notice(), None);
    assert!(!folder.file().exists());
    assert!(folder.others().is_empty(), "nothing is written when there is nothing to keep");
}

#[test]
fn a_saved_list_is_read_as_it_is() {
    let folder = Folder::with(SAVED);
    let launcher = Launcher::read(folder.file());
    assert_eq!(ids(&launcher), ["a1", "b2"]);
    {
        let computers = launcher.computers.lock().unwrap();
        assert_eq!(computers[0].ssh_host_key.as_deref(), Some("SHA256:abc"));
        assert_eq!(computers[1].host, "10.0.0.7");
        assert_eq!(computers[1].rdp_port, 3390);
    }
    assert_eq!(launcher.notice(), None);
    assert_eq!(fs::read(folder.file()).unwrap(), SAVED.as_bytes());
    assert!(folder.others().is_empty());
}

#[test]
fn a_list_without_computers_is_a_list() {
    let folder = Folder::with("[]");
    let launcher = Launcher::read(folder.file());
    assert!(ids(&launcher).is_empty());
    assert_eq!(launcher.notice(), None);
    assert_eq!(fs::read(folder.file()).unwrap(), b"[]");
    assert!(folder.others().is_empty());
}

/// A list written by a later version stays usable.
#[test]
fn fields_this_version_does_not_know_are_ignored() {
    let folder = Folder::with(SAVED.replace(r#""id": "b2","#, r#""id": "b2", "colour": "blue","#));
    let launcher = Launcher::read(folder.file());
    assert_eq!(ids(&launcher), ["a1", "b2"]);
    assert_eq!(launcher.notice(), None);
    assert!(folder.others().is_empty());
}

#[test]
fn a_list_that_cannot_be_used_is_kept_under_another_name() {
    for content in unusable() {
        let shown = String::from_utf8_lossy(&content).into_owned();
        let folder = Folder::with(&content);
        let launcher = Launcher::read(folder.file());

        assert!(ids(&launcher).is_empty(), "{shown}");
        assert!(!folder.file().exists(), "the list is moved, not copied: {shown}");
        let others = folder.others();
        assert_eq!(others.len(), 1, "one file holds the old list: {shown}");
        let (kept, bytes) = &others[0];
        assert_eq!(*bytes, content, "the old list is kept byte for byte");
        let name = kept.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("computers"), "{name} can be found next to the list");

        let notice = launcher.notice().expect("the user is told");
        assert!(notice.contains(&kept.display().to_string()), "{notice} says where the old list is");
        assert_eq!(launcher.notice(), Some(notice), "the notice stays for this run");
    }
}

#[test]
fn computers_can_be_saved_after_the_old_list_was_set_aside() {
    let folder = Folder::with("{not json");
    let launcher = Launcher::read(folder.file());
    let kept = folder.others();
    assert_eq!(kept.len(), 1);

    launcher.store(&[computer("c3")]).expect("the new list is saved");

    let next = Launcher::read(folder.file());
    assert_eq!(ids(&next), ["c3"]);
    assert_eq!(next.notice(), None);
    assert_eq!(folder.others(), kept, "the old list is still there");
}

/// Also when it happens again right away.
#[test]
fn every_list_that_cannot_be_used_is_kept() {
    let folder = Folder::new();
    let mut lost = Vec::new();
    for round in 0..5 {
        let content = format!("{{unreadable {round}").into_bytes();
        fs::write(folder.file(), &content).unwrap();
        lost.push(content);

        let launcher = Launcher::read(folder.file());
        assert!(launcher.notice().is_some());

        let mut kept: Vec<_> = folder.others().into_iter().map(|(_, bytes)| bytes).collect();
        kept.sort();
        let mut expected = lost.clone();
        expected.sort();
        assert_eq!(kept, expected, "round {round}");
    }
}

#[test]
fn a_list_that_was_read_is_saved_in_place() {
    let folder = Folder::with(SAVED);
    let launcher = Launcher::read(folder.file());
    let mut computers = launcher.computers.lock().unwrap().clone();
    computers.push(computer("c3"));

    launcher.store(&computers).expect("the list is saved");

    assert!(folder.others().is_empty(), "nothing is left beside the list");
    let next = Launcher::read(folder.file());
    assert_eq!(ids(&next), ["a1", "b2", "c3"]);
    assert_eq!(next.notice(), None);
}

/// Another program holds the file, so it can be neither read nor moved.
/// Nothing may be saved over it, in this run or after the file is let go.
#[cfg(windows)]
#[test]
fn a_list_that_can_be_neither_read_nor_moved_is_left_alone() {
    use std::os::windows::fs::OpenOptionsExt;

    let folder = Folder::with(SAVED);
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(folder.file()).unwrap();

    let launcher = Launcher::read(folder.file());
    assert!(ids(&launcher).is_empty());
    let notice = launcher.notice().expect("the user is told");
    assert!(notice.contains(&folder.file().display().to_string()), "{notice} names the list");
    let refused = launcher.store(&[computer("c3")]).expect_err("nothing is saved");
    assert!(!refused.trim().is_empty());
    assert!(launcher.store(&[]).is_err());

    drop(held);
    assert!(launcher.store(&[computer("c3")]).is_err(), "the list was not read in this run");
    assert_eq!(launcher.notice(), Some(notice));
    assert_eq!(fs::read(folder.file()).unwrap(), SAVED.as_bytes());
    assert!(folder.others().is_empty(), "no file was written beside the list");

    let next = Launcher::read(folder.file());
    assert_eq!(ids(&next), ["a1", "b2"]);
    assert_eq!(next.notice(), None);
}

/// Another program holds the file so that it can be read but not moved.
/// What is in it cannot be used, and it must not be saved over either.
#[cfg(windows)]
#[test]
fn a_list_that_can_be_neither_used_nor_moved_is_left_alone() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;

    let content = "{not json";
    let folder = Folder::with(content);
    let held = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(folder.file()).unwrap();

    let launcher = Launcher::read(folder.file());
    assert!(ids(&launcher).is_empty());
    let notice = launcher.notice().expect("the user is told");
    assert!(notice.contains(&folder.file().display().to_string()), "{notice} names the list");
    assert!(launcher.store(&[computer("c3")]).is_err(), "nothing is saved");

    drop(held);
    assert!(launcher.store(&[computer("c3")]).is_err(), "nor after the file is let go");
    assert_eq!(fs::read(folder.file()).unwrap(), content.as_bytes());
    assert!(folder.others().is_empty(), "no file was written beside the list");
}

/// What cannot be read at all is kept the same way. Here a folder is in the
/// place of the list.
#[test]
fn what_is_in_the_place_of_the_list_and_cannot_be_read_is_kept() {
    let folder = Folder::new();
    fs::create_dir(folder.file()).unwrap();
    fs::write(folder.file().join("inside"), "kept").unwrap();

    let launcher = Launcher::read(folder.file());

    assert!(ids(&launcher).is_empty());
    assert!(!folder.file().exists(), "it is moved out of the way");
    let entries: Vec<PathBuf> = fs::read_dir(&folder.0).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(fs::read(entries[0].join("inside")).unwrap(), b"kept");
    let notice = launcher.notice().expect("the user is told");
    assert!(notice.contains(&entries[0].display().to_string()), "{notice} says where it is");

    launcher.store(&[computer("c3")]).expect("the new list is saved");
    assert_eq!(ids(&Launcher::read(folder.file())), ["c3"]);
    assert_eq!(fs::read(entries[0].join("inside")).unwrap(), b"kept");
}

/// The notice says where the old list is, not what was in it.
#[test]
fn the_notice_does_not_repeat_what_the_list_held() {
    let folder = Folder::with(r#"[{"id": "a1", "host": "studio.example", "user": "MARKER-4711""#);
    let launcher = Launcher::read(folder.file());
    let notice = launcher.notice().expect("the user is told");
    assert!(!notice.contains("MARKER-4711"), "{notice}");
    assert!(!notice.contains("studio.example"), "{notice}");
}
