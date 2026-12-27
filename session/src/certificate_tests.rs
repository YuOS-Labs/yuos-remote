//! The remote desktop's TLS certificate is self-signed, so it is recognised
//! by its SHA-256 fingerprint, written the way `yuos-remote-desktop status`
//! prints it on the computer.

use crate::{CertificateStep, certificate_fingerprint, certificate_step};

const ABC: &str = "BA:78:16:BF:8F:01:CF:EA:41:41:40:DE:5D:AE:22:23:B0:03:61:A3:96:17:7A:9C:B4:10:FF:61:F2:00:15:AD";
const EMPTY: &str = "E3:B0:C4:42:98:FC:1C:14:9A:FB:F4:C8:99:6F:B9:24:27:AE:41:E4:64:9B:93:4C:A4:95:99:1B:78:52:B8:55";

#[test]
fn fingerprint_is_the_sha256_of_the_certificate_in_colon_separated_hex() {
    assert_eq!(certificate_fingerprint(b"abc"), ABC);
    assert_eq!(certificate_fingerprint(b""), EMPTY);
}

#[test]
fn fingerprint_has_32_upper_case_pairs() {
    let fingerprint = certificate_fingerprint(&[0u8; 1200]);
    assert_eq!(fingerprint.len(), 95);
    assert!(fingerprint.split(':').all(|pair| {
        pair.len() == 2 && pair.chars().all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c))
    }));
    assert_eq!(fingerprint.split(':').count(), 32);
}

#[test]
fn the_expected_certificate_is_accepted() {
    assert!(matches!(certificate_step(Some(ABC), ABC), CertificateStep::Accept));
}

#[test]
fn a_certificate_seen_for_the_first_time_is_asked_about() {
    assert!(matches!(certificate_step(None, ABC), CertificateStep::Ask));
}

#[test]
fn another_certificate_is_refused() {
    assert!(matches!(certificate_step(Some(ABC), EMPTY), CertificateStep::Refuse));
}

/// The expected value comes from the launcher's file. Anything that is not
/// exactly the fingerprint of the certificate is another certificate.
#[test]
fn the_comparison_is_exact() {
    let lower = ABC.to_lowercase();
    let bare = ABC.replace(':', "");
    for expected in [lower.as_str(), bare.as_str(), &ABC[..92], "", " ", "*"] {
        assert!(matches!(certificate_step(Some(expected), ABC), CertificateStep::Refuse), "{expected:?}");
    }
}
