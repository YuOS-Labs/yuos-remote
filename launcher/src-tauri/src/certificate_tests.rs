//! What the launcher does when a session reports the remote desktop's TLS
//! certificate.

use crate::{CertificateStep, certificate_step};

const CERT: &str = "BA:78:16:BF:8F:01:CF:EA:41:41:40:DE:5D:AE:22:23:B0:03:61:A3:96:17:7A:9C:B4:10:FF:61:F2:00:15:AD";
const OTHER: &str = "E3:B0:C4:42:98:FC:1C:14:9A:FB:F4:C8:99:6F:B9:24:27:AE:41:E4:64:9B:93:4C:A4:95:99:1B:78:52:B8:55";

#[test]
fn the_stored_certificate_is_trusted() {
    assert!(matches!(certificate_step(Some(CERT), CERT, true), CertificateStep::Trust));
    assert!(matches!(certificate_step(Some(CERT), CERT, false), CertificateStep::Trust));
}

/// Without SSH nothing has identified the computer yet, so the user is asked.
#[test]
fn a_direct_connection_asks_about_a_new_certificate() {
    assert!(matches!(certificate_step(None, CERT, false), CertificateStep::Ask));
}

/// Through the SSH tunnel the computer is already identified by its host
/// key, so the first certificate seen there is remembered without asking.
#[test]
fn the_ssh_tunnel_vouches_for_a_new_certificate() {
    assert!(matches!(certificate_step(None, CERT, true), CertificateStep::Remember));
}

#[test]
fn another_certificate_is_refused_with_or_without_ssh() {
    assert!(matches!(certificate_step(Some(CERT), OTHER, true), CertificateStep::Refuse));
    assert!(matches!(certificate_step(Some(CERT), OTHER, false), CertificateStep::Refuse));
}

/// Nothing that is not a SHA-256 fingerprint in the server's notation is
/// shown to the user or stored.
#[test]
fn what_is_not_a_fingerprint_is_refused() {
    let lower = CERT.to_lowercase();
    let bare = CERT.replace(':', "");
    let longer = format!("{CERT}:00");
    for seen in ["", " ", lower.as_str(), bare.as_str(), &CERT[..92], longer.as_str(), "SHA256:abc", "BA:78 16"] {
        for ssh in [true, false] {
            assert!(matches!(certificate_step(None, seen, ssh), CertificateStep::Refuse), "{seen:?}");
            assert!(matches!(certificate_step(Some(CERT), seen, ssh), CertificateStep::Refuse), "{seen:?}");
        }
    }
}

#[test]
fn a_stored_value_that_is_not_a_fingerprint_trusts_nothing() {
    assert!(matches!(certificate_step(Some(""), CERT, true), CertificateStep::Refuse));
    assert!(matches!(certificate_step(Some(""), CERT, false), CertificateStep::Refuse));
}
