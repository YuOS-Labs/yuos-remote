//! What arrives on standard input: one line that confirms the SSH host key
//! of a computer seen for the first time, then the password as one line.

use std::io::{BufRead, Cursor};

use crate::{confirm_host_key, read_password};

const KEY: &str = "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8";
const OTHER: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

#[test]
fn one_line() {
    let mut input = Cursor::new(&b"hunter2\n"[..]);
    assert_eq!(read_password(&mut input).unwrap(), "hunter2");
}

#[test]
fn windows_line_ending() {
    let mut input = Cursor::new(&b"hunter2\r\n"[..]);
    assert_eq!(read_password(&mut input).unwrap(), "hunter2");
}

#[test]
fn spaces_are_part_of_the_password() {
    let mut input = Cursor::new(&b" two words \n"[..]);
    assert_eq!(read_password(&mut input).unwrap(), " two words ");
}

#[test]
fn empty_line_is_an_empty_password() {
    let mut input = Cursor::new(&b"\n"[..]);
    assert_eq!(read_password(&mut input).unwrap(), "");
}

#[test]
fn last_line_without_a_line_ending() {
    let mut input = Cursor::new(&b"hunter2"[..]);
    assert_eq!(read_password(&mut input).unwrap(), "hunter2");
}

/// The launcher closes the pipe without writing when the user does not trust
/// the computer. That is not an empty password.
#[test]
fn closed_input_is_not_a_password() {
    let mut input = Cursor::new(&b""[..]);
    assert!(read_password(&mut input).is_err());
}

#[test]
fn reads_one_line_only() {
    let mut input = Cursor::new(&b"hunter2\nnext\n"[..]);
    assert_eq!(read_password(&mut input).unwrap(), "hunter2");
    let mut rest = String::new();
    input.read_line(&mut rest).unwrap();
    assert_eq!(rest, "next\n");
}

#[test]
fn the_key_that_was_seen_is_confirmed() {
    let mut input = Cursor::new(format!("trust {KEY}\n").into_bytes());
    assert!(confirm_host_key(&mut input, KEY).is_ok());
    let mut input = Cursor::new(format!("trust {KEY}\r\n").into_bytes());
    assert!(confirm_host_key(&mut input, KEY).is_ok());
}

#[test]
fn another_key_is_not_confirmed() {
    let mut input = Cursor::new(format!("trust {OTHER}\n").into_bytes());
    assert!(confirm_host_key(&mut input, KEY).is_err());
}

/// A launcher that writes the password first, as it did before the host key
/// was confirmed, gets nowhere.
#[test]
fn a_password_is_not_a_confirmation() {
    for line in ["hunter2\n", "\n", "trust\n", "trust \n"] {
        let mut input = Cursor::new(line.as_bytes());
        assert!(confirm_host_key(&mut input, KEY).is_err(), "{line:?}");
    }
}

#[test]
fn the_confirmation_is_exact() {
    for line in [
        format!("TRUST {KEY}\n"),
        format!("trust  {KEY}\n"),
        format!(" trust {KEY}\n"),
        format!("trust {KEY} \n"),
        format!("trust {KEY}A\n"),
        format!("trust {}\n", KEY.to_lowercase()),
        format!("trust {}\n", &KEY[..KEY.len() - 1]),
    ] {
        let mut input = Cursor::new(line.clone().into_bytes());
        assert!(confirm_host_key(&mut input, KEY).is_err(), "{line:?}");
    }
}

#[test]
fn closed_input_is_not_a_confirmation() {
    let mut input = Cursor::new(&b""[..]);
    assert!(confirm_host_key(&mut input, KEY).is_err());
}

#[test]
fn the_password_follows_the_confirmation() {
    let mut input = Cursor::new(format!("trust {KEY}\nhunter2\n").into_bytes());
    confirm_host_key(&mut input, KEY).unwrap();
    assert_eq!(read_password(&mut input).unwrap(), "hunter2");
}

/// After a refused confirmation the rest of the input is left alone.
#[test]
fn a_refused_confirmation_reads_one_line_only() {
    let mut input = Cursor::new(format!("trust {OTHER}\nhunter2\n").into_bytes());
    assert!(confirm_host_key(&mut input, KEY).is_err());
    let mut rest = String::new();
    input.read_line(&mut rest).unwrap();
    assert_eq!(rest, "hunter2\n");
}
