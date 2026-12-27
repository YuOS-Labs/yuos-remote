//! Saving and removing a computer either happens or leaves everything as it
//! was: the list in memory, the list on disk and the stored password.
//!
//! `Launcher::save` and `Launcher::remove` reach the passwords through
//! `Passwords`, which is the system keychain in the app and `Keys` here.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::{Computer, Launcher, Passwords};

/// Passwords kept in memory, which can be told to fail.
#[derive(Default)]
struct Keys {
    stored: Mutex<BTreeMap<String, String>>,
    refuse_set: AtomicBool,
    refuse_delete: AtomicBool,
    sets: AtomicU32,
    /// Runs when a password is about to be stored or refused.
    on_set: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Keys {
    fn stored(&self) -> Vec<(String, String)> {
        self.stored.lock().unwrap().iter().map(|(id, password)| (id.clone(), password.clone())).collect()
    }

    fn of(&self, id: &str) -> Option<String> {
        self.stored.lock().unwrap().get(id).cloned()
    }
}

impl Passwords for Keys {
    fn set(&self, id: &str, password: &str) -> Result<(), String> {
        self.sets.fetch_add(1, Ordering::Relaxed);
        if let Some(first) = self.on_set.lock().unwrap().as_ref() {
            first();
        }
        if self.refuse_set.load(Ordering::Relaxed) {
            return Err("The keychain refused.".into());
        }
        self.stored.lock().unwrap().insert(id.to_owned(), password.to_owned());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        if self.refuse_delete.load(Ordering::Relaxed) {
            return Err("The keychain refused.".into());
        }
        self.stored.lock().unwrap().remove(id);
        Ok(())
    }
}

/// A folder of its own for one test, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("yuos-remote-save-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("computers.json")
    }

    /// From now on the list cannot be written: a folder is in its place.
    fn block(&self) {
        Self::block_file(&self.file());
    }

    fn block_file(file: &Path) {
        let _ = fs::remove_file(file);
        fs::create_dir(file).unwrap();
        fs::write(file.join("in the way"), "").unwrap();
    }

    /// The list can be written again.
    fn unblock(&self) {
        fs::remove_dir_all(self.file()).unwrap();
    }

    /// The computers a launcher started now would show.
    fn on_disk(&self) -> Vec<serde_json::Value> {
        let launcher = Launcher::read(self.file());
        assert_eq!(launcher.notice(), None, "the list on disk can be read");
        listed(&launcher)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn listed(launcher: &Launcher) -> Vec<serde_json::Value> {
    launcher.computers.lock().unwrap().iter().map(|computer| serde_json::to_value(computer).unwrap()).collect()
}

fn ids(launcher: &Launcher) -> Vec<String> {
    launcher.computers.lock().unwrap().iter().map(|computer| computer.id.clone()).collect()
}

/// What the dialog sends for a computer that is not saved yet.
fn new(host: &str) -> Computer {
    serde_json::from_value(serde_json::json!({
        "id": "",
        "name": "Desk",
        "host": host,
        "user": "yu",
        "ssh": true,
        "sshPort": 22,
        "rdpPort": 3389,
    }))
    .unwrap()
}

/// A launcher with two saved computers, both with a password and with the
/// fingerprints of a first connection.
fn saved(folder: &Folder) -> (Launcher, Keys) {
    let launcher = Launcher::read(folder.file());
    let keys = Keys::default();
    let studio = launcher.save(&keys, new("studio.example"), "studio password").unwrap();
    let laptop = launcher.save(&keys, new("10.0.0.7"), "laptop password").unwrap();
    {
        let mut computers = launcher.computers.lock().unwrap();
        for computer in computers.iter_mut() {
            computer.ssh_host_key = Some(format!("SHA256:{}", computer.host));
            computer.rdp_certificate = Some(format!("AA:{}", computer.host));
        }
        launcher.store(&computers).unwrap();
    }
    assert_eq!(ids(&launcher), [studio.id, laptop.id]);
    keys.sets.store(0, Ordering::Relaxed);
    (launcher, keys)
}

/// Why it was refused.
fn refusal<T>(result: Result<T, String>) -> String {
    match result {
        Ok(_) => panic!("it was done"),
        Err(refusal) => refusal,
    }
}

fn edited(launcher: &Launcher, index: usize) -> Computer {
    launcher.computers.lock().unwrap()[index].clone()
}

#[test]
fn a_new_computer_is_saved_with_its_password() {
    let folder = Folder::new();
    let launcher = Launcher::read(folder.file());
    let keys = Keys::default();

    let saved = launcher.save(&keys, new("studio.example"), "secret").expect("saved");

    assert!(!saved.id.is_empty());
    assert_eq!(saved.host, "studio.example");
    assert_eq!(ids(&launcher), [saved.id.clone()]);
    assert_eq!(folder.on_disk(), listed(&launcher));
    assert_eq!(keys.stored(), [(saved.id, "secret".to_owned())]);
}

#[test]
fn a_new_computer_gets_an_id_of_its_own() {
    let folder = Folder::new();
    let launcher = Launcher::read(folder.file());
    let keys = Keys::default();
    let first = launcher.save(&keys, new("a.example"), "one").unwrap();
    let second = launcher.save(&keys, new("b.example"), "two").unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(ids(&launcher), [first.id.clone(), second.id.clone()]);
    assert_eq!(keys.of(&first.id).as_deref(), Some("one"));
    assert_eq!(keys.of(&second.id).as_deref(), Some("two"));
}

/// A computer nobody connected to has no fingerprints, whatever was sent.
#[test]
fn a_new_computer_starts_without_fingerprints_and_with_a_name() {
    let folder = Folder::new();
    let launcher = Launcher::read(folder.file());
    let mut computer = new("studio.example");
    computer.name = "  ".into();
    computer.ssh_host_key = Some("SHA256:sent".into());
    computer.rdp_certificate = Some("AA:BB".into());

    let saved = launcher.save(&Keys::default(), computer, "secret").unwrap();

    assert_eq!(saved.name, "studio.example");
    assert_eq!(saved.ssh_host_key, None);
    assert_eq!(saved.rdp_certificate, None);
    let stored = edited(&launcher, 0);
    assert_eq!(stored.ssh_host_key, None);
    assert_eq!(stored.rdp_certificate, None);
}

/// The reported case: the keychain says no, the user tries again.
#[test]
fn a_new_computer_the_keychain_refuses_is_not_added() {
    let folder = Folder::new();
    let launcher = Launcher::read(folder.file());
    let keys = Keys::default();
    keys.refuse_set.store(true, Ordering::Relaxed);

    let refused = refusal(launcher.save(&keys, new("studio.example"), "secret"));

    assert_eq!(refused, "The keychain refused.", "the reason is passed on as it is");
    assert!(ids(&launcher).is_empty(), "nothing was added");
    assert!(folder.on_disk().is_empty(), "nothing was written");
    assert!(keys.stored().is_empty());

    keys.refuse_set.store(false, Ordering::Relaxed);
    let saved = launcher.save(&keys, new("studio.example"), "secret").expect("saved now");
    assert_eq!(ids(&launcher), [saved.id.clone()], "one computer, not two");
    assert_eq!(folder.on_disk(), listed(&launcher));
    assert_eq!(keys.stored(), [(saved.id, "secret".to_owned())]);
}

#[test]
fn a_new_computer_that_cannot_be_written_leaves_no_password() {
    let folder = Folder::new();
    let launcher = Launcher::read(folder.file());
    let keys = Keys::default();
    folder.block();

    let refused = refusal(launcher.save(&keys, new("studio.example"), "secret"));

    assert!(!refused.trim().is_empty());
    assert_eq!(refused, refusal(launcher.store(&[])), "the reason the list was not written is passed on");
    assert!(ids(&launcher).is_empty(), "nothing was added");
    assert!(keys.stored().is_empty(), "no password without a computer");
}

#[test]
fn a_change_is_saved_and_keeps_what_was_confirmed() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    let mut computer = edited(&launcher, 0);
    computer.name = "Studio upstairs".into();
    computer.user = "joy".into();
    // Whatever is sent, the fingerprints are the ones that were confirmed.
    computer.ssh_host_key = Some("SHA256:sent".into());
    computer.rdp_certificate = None;

    let saved = launcher.save(&keys, computer, "").expect("saved");

    assert_eq!(saved.name, "Studio upstairs");
    assert_eq!(saved.ssh_host_key.as_deref(), Some("SHA256:studio.example"));
    assert_eq!(saved.rdp_certificate.as_deref(), Some("AA:studio.example"));
    let now = listed(&launcher);
    assert_eq!(now.len(), 2);
    assert_eq!(now[0], serde_json::to_value(&saved).unwrap());
    assert_eq!(now[1], before[1], "the other computer is untouched");
    assert_eq!(folder.on_disk(), now);
    assert_eq!(keys.of(&saved.id).as_deref(), Some("studio password"), "an empty password keeps the stored one");
    assert_eq!(keys.sets.load(Ordering::Relaxed), 0, "the keychain is not written without a new password");
}

#[test]
fn a_new_password_replaces_the_stored_one() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let computer = edited(&launcher, 1);

    let saved = launcher.save(&keys, computer, "another").expect("saved");

    assert_eq!(keys.of(&saved.id).as_deref(), Some("another"));
    assert_eq!(keys.of(&ids(&launcher)[0]).as_deref(), Some("studio password"));
    assert_eq!(keys.stored().len(), 2);
}

/// Another address is another machine: what was confirmed for the old one
/// does not carry over.
#[test]
fn a_changed_address_drops_the_fingerprints_that_belong_to_the_old_one() {
    type Change = fn(&mut Computer);
    let cases: [(&str, Change, bool, bool); 5] = [
        ("host", |computer| computer.host = "elsewhere.example".into(), false, false),
        ("SSH port", |computer| computer.ssh_port = 2222, false, false),
        ("desktop port", |computer| computer.rdp_port = 3390, true, false),
        ("SSH off", |computer| computer.ssh = false, true, false),
        ("user", |computer| computer.user = "joy".into(), true, true),
    ];
    for (what, change, keeps_host_key, keeps_certificate) in cases {
        let folder = Folder::new();
        let (launcher, keys) = saved(&folder);
        let mut computer = edited(&launcher, 0);
        change(&mut computer);

        let saved = launcher.save(&keys, computer, "").expect("saved");

        assert_eq!(saved.ssh_host_key.is_some(), keeps_host_key, "host key after a change of {what}");
        assert_eq!(saved.rdp_certificate.is_some(), keeps_certificate, "certificate after a change of {what}");
        assert_eq!(listed(&launcher)[0], serde_json::to_value(&saved).unwrap());
        assert_eq!(folder.on_disk(), listed(&launcher));
    }
}

#[test]
fn a_change_the_keychain_refuses_changes_nothing() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    let passwords = keys.stored();
    let mut computer = edited(&launcher, 0);
    computer.name = "Studio upstairs".into();
    computer.host = "elsewhere.example".into();
    keys.refuse_set.store(true, Ordering::Relaxed);

    let refused = refusal(launcher.save(&keys, computer, "another"));

    assert_eq!(refused, "The keychain refused.", "the reason is passed on as it is");
    assert_eq!(listed(&launcher), before, "the list in memory is as it was");
    assert_eq!(folder.on_disk(), before, "the list on disk is as it was");
    assert_eq!(keys.stored(), passwords);
}

#[test]
fn a_change_that_cannot_be_written_changes_nothing() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    let passwords = keys.stored();
    let mut computer = edited(&launcher, 0);
    computer.name = "Studio upstairs".into();
    computer.host = "elsewhere.example".into();
    folder.block();

    refusal(launcher.save(&keys, computer.clone(), "another"));

    assert_eq!(listed(&launcher), before, "the list in memory is as it was");
    assert_eq!(keys.stored(), passwords, "the old password is still the one stored");

    // Also when the password stays.
    refusal(launcher.save(&keys, computer, ""));
    assert_eq!(listed(&launcher), before);
    assert_eq!(keys.stored(), passwords);
}

/// A saved computer whose password is missing, for example deleted in the
/// keychain by the user.
#[test]
fn a_change_that_cannot_be_written_leaves_no_new_password() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let computer = edited(&launcher, 0);
    keys.stored.lock().unwrap().remove(&computer.id);
    let passwords = keys.stored();
    folder.block();

    refusal(launcher.save(&keys, computer, "another"));

    assert_eq!(keys.stored(), passwords);
}

/// Only a connection the user confirmed puts a fingerprint in the list.
#[test]
fn fingerprints_are_never_taken_from_what_was_sent() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    {
        let mut computers = launcher.computers.lock().unwrap();
        computers[0].ssh_host_key = None;
        computers[0].rdp_certificate = None;
        launcher.store(&computers).unwrap();
    }
    let mut computer = edited(&launcher, 0);
    computer.ssh_host_key = Some("SHA256:sent".into());
    computer.rdp_certificate = Some("AA:sent".into());

    let saved = launcher.save(&keys, computer, "").expect("saved");

    assert_eq!(saved.ssh_host_key, None);
    assert_eq!(saved.rdp_certificate, None);
    let stored = edited(&launcher, 0);
    assert_eq!(stored.ssh_host_key, None);
    assert_eq!(stored.rdp_certificate, None);
    assert_eq!(folder.on_disk(), listed(&launcher));
}

/// As before: a computer sent with an id the list does not have is added
/// under that id, like a new one.
#[test]
fn a_computer_with_an_id_that_is_not_listed_is_added() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let mut computer = new("c.example");
    computer.id = "restored".into();
    computer.ssh_host_key = Some("SHA256:sent".into());

    let saved = launcher.save(&keys, computer, "third").expect("saved");

    assert_eq!(saved.id, "restored");
    assert_eq!(saved.ssh_host_key, None);
    assert_eq!(ids(&launcher).len(), 3);
    assert_eq!(ids(&launcher)[2], "restored");
    assert_eq!(folder.on_disk(), listed(&launcher));
    assert_eq!(keys.of("restored").as_deref(), Some("third"));
}

/// Nothing else can read or change the list between its being written and
/// the password being stored.
#[test]
fn the_list_stays_locked_while_the_password_is_stored() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let launcher = Arc::new(launcher);
    let locked = Arc::new(AtomicBool::new(false));
    let (inside, seen) = (launcher.clone(), locked.clone());
    *keys.on_set.lock().unwrap() =
        Some(Box::new(move || seen.store(inside.computers.try_lock().is_err(), Ordering::Relaxed)));

    launcher.save(&keys, new("c.example"), "third").expect("saved");

    assert_eq!(keys.sets.load(Ordering::Relaxed), 1);
    assert!(locked.load(Ordering::Relaxed));
}

/// The password is refused and, by then, the list cannot be put back either.
/// The launcher goes on showing the computers as they were, so that is the
/// list it keeps, and the next save writes it.
#[test]
fn a_change_that_could_not_be_put_back_is_still_not_made() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    let passwords = keys.stored();
    let mut computer = edited(&launcher, 0);
    computer.name = "Studio upstairs".into();
    keys.refuse_set.store(true, Ordering::Relaxed);
    let file = folder.file();
    let written = Arc::new(Mutex::new(None));
    let seen = written.clone();
    *keys.on_set.lock().unwrap() = Some(Box::new(move || {
        *seen.lock().unwrap() = Some(fs::read(&file).unwrap());
        Folder::block_file(&file);
    }));

    let refused = refusal(launcher.save(&keys, computer, "another"));

    assert_eq!(refused, "The keychain refused.", "the reason is passed on as it is");
    let written: Vec<serde_json::Value> =
        serde_json::from_slice(written.lock().unwrap().as_ref().expect("the password was asked for")).unwrap();
    assert_eq!(written[0]["name"], "Studio upstairs", "the list is written before the password");
    assert_eq!(listed(&launcher), before, "the list in memory is as it was");
    assert_eq!(keys.stored(), passwords);

    *keys.on_set.lock().unwrap() = None;
    keys.refuse_set.store(false, Ordering::Relaxed);
    folder.unblock();
    launcher.save(&keys, new("c.example"), "third").expect("saved");
    let now = folder.on_disk();
    assert_eq!(now.len(), 3);
    assert_eq!(now[..2], before[..], "the change that failed is not on disk either");
    assert_eq!(now, listed(&launcher));
}

/// The reported case at its worst: the keychain refuses the password of a
/// new computer and the list, already written with that computer, cannot be
/// put back because another program holds the file. Trying again still ends
/// with one new computer, not two.
#[cfg(windows)]
#[test]
fn trying_again_after_a_list_that_could_not_be_put_back_adds_one_computer() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;

    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    keys.refuse_set.store(true, Ordering::Relaxed);
    let file = folder.file();
    let held = Arc::new(Mutex::new(None));
    let holder = held.clone();
    *keys.on_set.lock().unwrap() = Some(Box::new(move || {
        let handle = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&file).unwrap();
        *holder.lock().unwrap() = Some(handle);
    }));

    let refused = refusal(launcher.save(&keys, new("c.example"), "third"));

    assert_eq!(refused, "The keychain refused.");
    assert_eq!(ids(&launcher).len(), 2, "the launcher shows no new computer");
    held.lock().unwrap().take();
    assert_eq!(folder.on_disk().len(), 3, "the list could not be put back");

    *keys.on_set.lock().unwrap() = None;
    keys.refuse_set.store(false, Ordering::Relaxed);
    let saved = launcher.save(&keys, new("c.example"), "third").expect("saved now");
    assert_eq!(ids(&launcher).len(), 3, "one new computer, not two");
    assert_eq!(folder.on_disk(), listed(&launcher));
    assert_eq!(keys.stored().len(), 3);
    assert_eq!(keys.of(&saved.id).as_deref(), Some("third"));
}

#[test]
fn a_removed_computer_is_gone_with_its_password() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    let all = ids(&launcher);

    launcher.remove(&keys, &all[0]).expect("removed");

    assert_eq!(listed(&launcher), [before[1].clone()]);
    assert_eq!(folder.on_disk(), listed(&launcher));
    assert_eq!(keys.stored(), [(all[1].clone(), "laptop password".to_owned())]);
}

#[test]
fn a_removal_that_cannot_be_written_removes_nothing() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    let passwords = keys.stored();
    let all = ids(&launcher);
    folder.block();

    let refused = refusal(launcher.remove(&keys, &all[0]));

    assert!(!refused.trim().is_empty());
    assert_eq!(refused, refusal(launcher.store(&[])), "the reason the list was not written is passed on");
    assert_eq!(listed(&launcher), before, "the computer is still listed");
    assert_eq!(keys.stored(), passwords, "and still has its password");
}

/// The computer is gone either way. Its password is then one nobody uses.
#[test]
fn a_password_the_keychain_will_not_forget_does_not_keep_the_computer() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let all = ids(&launcher);
    keys.refuse_delete.store(true, Ordering::Relaxed);

    launcher.remove(&keys, &all[1]).expect("removed");

    assert_eq!(ids(&launcher), [all[0].clone()]);
    assert_eq!(folder.on_disk(), listed(&launcher));
}

#[test]
fn removing_a_computer_that_is_not_listed_changes_nothing() {
    let folder = Folder::new();
    let (launcher, keys) = saved(&folder);
    let before = listed(&launcher);
    keys.stored.lock().unwrap().insert("no such computer".into(), "kept".into());
    let passwords = keys.stored();

    launcher.remove(&keys, "no such computer").expect("nothing to do");

    assert_eq!(listed(&launcher), before);
    assert_eq!(folder.on_disk(), before);
    assert_eq!(keys.stored(), passwords);

    // Nothing changes, so nothing is written: this works while the list cannot be.
    folder.block();
    launcher.remove(&keys, "no such computer").expect("nothing to write");
    assert_eq!(listed(&launcher), before);
    assert_eq!(keys.stored(), passwords);
}

/// The list could be neither read nor moved when the launcher started, so
/// nothing is saved in this run. A computer added then must not leave its
/// password behind either.
#[cfg(windows)]
#[test]
fn nothing_is_kept_of_a_computer_added_while_the_list_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;

    let folder = Folder::new();
    fs::write(folder.file(), "[]").unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(folder.file()).unwrap();
    let launcher = Launcher::read(folder.file());
    assert!(launcher.notice().is_some());
    drop(held);
    let keys = Keys::default();

    refusal(launcher.save(&keys, new("studio.example"), "secret"));

    assert!(ids(&launcher).is_empty());
    assert!(keys.stored().is_empty());
    assert_eq!(fs::read(folder.file()).unwrap(), b"[]");
}
