//! How the list of saved computers is written.
//!
//! `Launcher::store` writes the new list to a file next to the list,
//! `computers.json.tmp`, and then gives that file the list's name. These
//! tests are about what is already there under the name `computers.json.tmp`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{Computer, Launcher};

/// A folder of its own for one test, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn with(content: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("yuos-remote-store-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        let folder = Self(path);
        fs::write(folder.file(), content).unwrap();
        folder
    }

    fn file(&self) -> PathBuf {
        self.0.join("computers.json")
    }

    /// The file a new list is written to before it gets the list's name.
    fn beside(&self) -> PathBuf {
        self.0.join("computers.json.tmp")
    }

    /// The names of everything in the folder.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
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

/// A list that could not be read was kept under another name. It does not
/// change when it can be reached by the name `computers.json.tmp` too: here
/// both names are one file.
#[test]
fn a_list_that_was_kept_is_not_written_through_another_name() {
    let folder = Folder::with("{not json");
    fs::hard_link(folder.file(), folder.beside()).unwrap();
    let launcher = Launcher::read(folder.file());
    assert!(launcher.notice().is_some(), "the list could not be read");
    let kept: Vec<_> = folder.names().into_iter().filter(|name| name != "computers.json.tmp").collect();
    assert_eq!(kept.len(), 1, "it was kept under one other name: {kept:?}");
    let kept = folder.0.join(&kept[0]);

    launcher.store(&[computer("c3")]).expect("the new list is saved");
    assert_eq!(fs::read(&kept).unwrap(), b"{not json", "the old list is as it was");

    launcher.store(&[computer("c3"), computer("d4")]).expect("and saved again");
    assert_eq!(fs::read(&kept).unwrap(), b"{not json", "the old list is as it was");
    assert_eq!(ids(&Launcher::read(folder.file())), ["c3", "d4"]);
}

/// What an earlier save left under the name `computers.json.tmp` is not
/// written into either. Here it has a second name, and under that name it
/// stays as it was.
#[test]
fn a_file_left_from_an_earlier_save_is_not_written_into() {
    let folder = Folder::with("[]");
    let elsewhere = folder.0.join("elsewhere");
    fs::write(folder.beside(), "left behind").unwrap();
    fs::hard_link(folder.beside(), &elsewhere).unwrap();
    let launcher = Launcher::read(folder.file());

    launcher.store(&[computer("c3")]).expect("the new list is saved");

    assert_eq!(fs::read(&elsewhere).unwrap(), b"left behind", "what was there is as it was under its other name");
    assert_eq!(ids(&Launcher::read(folder.file())), ["c3"]);
    assert_eq!(folder.names(), ["computers.json", "elsewhere"], "nothing else is left");
}

/// The list that is in use can have the name `computers.json.tmp` as well.
/// Saving still ends with the new list in place.
#[test]
fn the_list_in_use_can_be_saved_when_it_has_the_other_name_too() {
    let folder = Folder::with("[]");
    fs::hard_link(folder.file(), folder.beside()).unwrap();
    let launcher = Launcher::read(folder.file());
    assert_eq!(launcher.notice(), None);

    launcher.store(&[computer("c3")]).expect("the new list is saved");

    assert_eq!(ids(&Launcher::read(folder.file())), ["c3"]);
    assert_eq!(folder.names(), ["computers.json"]);
}

/// A folder under the name `computers.json.tmp` cannot be put out of the
/// way. Nothing is saved then, and the folder and the list stay as they were.
#[test]
fn nothing_is_saved_when_the_other_name_cannot_be_cleared() {
    let folder = Folder::with("[]");
    fs::create_dir(folder.beside()).unwrap();
    fs::write(folder.beside().join("inside"), "kept").unwrap();
    let launcher = Launcher::read(folder.file());

    let refused = launcher.store(&[computer("c3")]).expect_err("not saved");

    assert!(!refused.trim().is_empty());
    assert_eq!(fs::read(folder.beside().join("inside")).unwrap(), b"kept");
    assert_eq!(fs::read(folder.file()).unwrap(), b"[]");
    assert_eq!(folder.names(), ["computers.json", "computers.json.tmp"]);
}

/// Another program has the file under the name `computers.json.tmp` open
/// and lets others write to it but not remove it. Nothing is saved, the
/// reason is the one for not removing it, and the file is not written into.
#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_removed_is_not_written_into() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;

    let folder = Folder::with("[]");
    let elsewhere = folder.0.join("elsewhere");
    fs::write(folder.beside(), "left behind").unwrap();
    fs::hard_link(folder.beside(), &elsewhere).unwrap();
    let held =
        fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(folder.beside()).unwrap();
    let launcher = Launcher::read(folder.file());
    let reason = fs::remove_file(folder.beside()).expect_err("it cannot be removed").to_string();

    let refused = launcher.store(&[computer("c3")]).expect_err("not saved");

    assert_eq!(refused, reason);
    assert_eq!(fs::read(&elsewhere).unwrap(), b"left behind", "it was not written into");
    assert_eq!(fs::read(folder.file()).unwrap(), b"[]", "the list is as it was");

    drop(held);
    launcher.store(&[computer("c3")]).expect("saved once the file is let go");
    assert_eq!(fs::read(&elsewhere).unwrap(), b"left behind");
    assert_eq!(ids(&Launcher::read(folder.file())), ["c3"]);
}

/// A save that was cut short leaves `computers.json.tmp` behind. The next
/// save is not stopped by it and does not leave it there.
#[test]
fn a_save_is_not_stopped_by_what_an_earlier_one_left() {
    let folder = Folder::with("[]");
    fs::write(folder.beside(), "[{\"half\":").unwrap();
    let launcher = Launcher::read(folder.file());
    assert_eq!(launcher.notice(), None);

    launcher.store(&[computer("c3")]).expect("the new list is saved");

    assert_eq!(ids(&Launcher::read(folder.file())), ["c3"]);
    assert_eq!(folder.names(), ["computers.json"]);
}
