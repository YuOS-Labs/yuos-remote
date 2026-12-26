//! What the launcher does when a session reports the computer's SSH host key.

use crate::{HostKeyStep, host_key_step};

const KEY: &str = "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8";
const OTHER: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

#[test]
fn a_computer_seen_for_the_first_time_is_asked_about() {
    assert!(matches!(host_key_step(None, KEY), HostKeyStep::Ask));
}

#[test]
fn the_trusted_key_gets_the_password() {
    assert!(matches!(host_key_step(Some(KEY), KEY), HostKeyStep::SendPassword));
}

#[test]
fn another_key_is_refused() {
    assert!(matches!(host_key_step(Some(KEY), OTHER), HostKeyStep::Refuse));
}

#[test]
fn fingerprints_are_case_sensitive() {
    let lower = KEY.to_lowercase();
    assert!(matches!(host_key_step(Some(KEY), &lower), HostKeyStep::Refuse));
}

#[test]
fn a_longer_or_shorter_fingerprint_is_another_key() {
    let longer = format!("{KEY}A");
    assert!(matches!(host_key_step(Some(KEY), &longer), HostKeyStep::Refuse));
    assert!(matches!(host_key_step(Some(KEY), &KEY[..KEY.len() - 1]), HostKeyStep::Refuse));
}

/// Nothing that is not a SHA-256 fingerprint is shown to the user or stored.
#[test]
fn what_is_not_a_fingerprint_is_refused() {
    for seen in ["", " ", "SHA256:", "nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8", "MD5:aa:bb", "SHA256:abc def"] {
        assert!(matches!(host_key_step(None, seen), HostKeyStep::Refuse), "{seen:?}");
        assert!(matches!(host_key_step(Some(KEY), seen), HostKeyStep::Refuse), "{seen:?}");
    }
}

/// A stored value that is not a fingerprint never matches.
#[test]
fn an_empty_stored_key_trusts_nothing() {
    assert!(matches!(host_key_step(Some(""), ""), HostKeyStep::Refuse));
    assert!(matches!(host_key_step(Some(""), KEY), HostKeyStep::Refuse));
}
