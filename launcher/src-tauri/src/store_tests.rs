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

/// The same for a list that is in use: another name for the file it is in
/// does not let a save that is under way change it before it is replaced.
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
