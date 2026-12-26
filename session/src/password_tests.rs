//! The password arrives as one line on standard input.

use std::io::{BufRead, Cursor};

use crate::read_password;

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
