//! What the launcher does with a line in which the session reports a
//! fingerprint: `ssh-host-key <fingerprint>` or `rdp-certificate <fingerprint>`.
//!
//! `awaiting_host_key`: the computer is reached through SSH and no host key
//! line has been handled yet, so the launcher still holds the password.
//! `pending`: the user is being asked about a fingerprint.

use crate::{RequestStep, request_step};

#[test]
fn the_first_host_key_is_handled() {
    assert!(matches!(request_step("ssh-host-key", true, false), RequestStep::HostKey));
    // Whether the user is being asked does not decide this.
    assert!(matches!(request_step("ssh-host-key", true, true), RequestStep::HostKey));
}

/// A session handles one host key. A repeated line changes nothing: the
/// question to the user stays open and the session keeps its input.
#[test]
fn a_repeated_host_key_is_ignored_while_the_user_is_asked() {
    assert!(matches!(request_step("ssh-host-key", false, true), RequestStep::Ignore));
}

/// Also the case for a direct connection, which never reports a host key.
#[test]
fn a_host_key_is_ignored_when_none_is_awaited() {
    assert!(matches!(request_step("ssh-host-key", false, false), RequestStep::Ignore));
}

/// Through SSH the certificate is remembered without asking because the
/// host key identified the computer first. Not the other way round.
#[test]
fn a_certificate_before_the_host_key_fails() {
    assert!(matches!(request_step("rdp-certificate", true, false), RequestStep::Fail(_)));
    assert!(matches!(request_step("rdp-certificate", true, true), RequestStep::Fail(_)));
}

#[test]
fn a_certificate_while_the_user_is_asked_fails() {
    assert!(matches!(request_step("rdp-certificate", false, true), RequestStep::Fail(_)));
}

#[test]
fn a_certificate_is_handled_once_ssh_is_done() {
    assert!(matches!(request_step("rdp-certificate", false, false), RequestStep::Certificate));
}

#[test]
fn other_lines_are_ignored() {
    for kind in ["", "connected", "trust", "ssh-host-keys", "SSH-HOST-KEY", "rdp-certificates", "RDP-CERTIFICATE"] {
        for (awaiting_host_key, pending) in [(false, false), (false, true), (true, false), (true, true)] {
            assert!(matches!(request_step(kind, awaiting_host_key, pending), RequestStep::Ignore), "{kind:?}");
        }
    }
}
