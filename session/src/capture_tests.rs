//! Which keyboard events the hook keeps from the local system.
//!
//! `takes(key, pressed, wanted, held_locally)`: `wanted` says that the session
//! window is in front and the key (or its combination) is one the remote
//! desktop captures. `held_locally` says that the local system already has
//! the key down, so it saw the press and has to see the release.

use crate::capture::Taken;

const WIN: u16 = 0x5B;
const RIGHT_WIN: u16 = 0x5C;
const TAB: u16 = 0x09;

#[test]
fn a_wanted_key_is_taken_until_it_is_released() {
    let mut taken = Taken::default();
    assert!(taken.takes(WIN, true, true, false));
    // Another window came to the front in between. The local system never
    // saw the press, so the release still goes to the remote desktop.
    assert!(taken.takes(WIN, false, false, false));
    assert!(!taken.takes(WIN, false, false, false));
}

#[test]
fn the_release_of_a_key_pressed_elsewhere_is_left_alone() {
    let mut taken = Taken::default();
    assert!(!taken.takes(WIN, true, false, false));
    // The session window came to the front before the release.
    assert!(!taken.takes(WIN, false, true, true));
}

#[test]
fn repeats_of_a_key_the_local_system_holds_are_left_alone() {
    let mut taken = Taken::default();
    assert!(!taken.takes(WIN, true, false, false));
    assert!(!taken.takes(WIN, true, true, true));
    assert!(!taken.takes(WIN, true, true, true));
    assert!(!taken.takes(WIN, false, true, true));
}

#[test]
fn a_key_held_since_before_the_hook_is_left_alone() {
    let mut taken = Taken::default();
    assert!(!taken.takes(TAB, true, true, true));
    assert!(!taken.takes(TAB, false, true, true));
}

#[test]
fn repeats_of_a_taken_key_stay_taken() {
    let mut taken = Taken::default();
    assert!(taken.takes(WIN, true, true, false));
    assert!(taken.takes(WIN, true, true, false));
    // Whatever the local system reports about a key it never saw go down.
    assert!(taken.takes(WIN, true, true, true));
    assert!(taken.takes(WIN, false, true, true));
    assert!(!taken.takes(WIN, false, true, false));
}

#[test]
fn a_taken_key_that_is_no_longer_wanted_goes_back_to_the_local_system() {
    let mut taken = Taken::default();
    assert!(taken.takes(TAB, true, true, false));
    // Alt was released, or another window came to the front, while Tab is held.
    assert!(!taken.takes(TAB, true, false, false));
    // The local system has seen the key go down now, so it gets the rest.
    assert!(!taken.takes(TAB, true, true, true));
    assert!(!taken.takes(TAB, false, true, true));
}

#[test]
fn a_missed_release_does_not_take_the_next_press_elsewhere() {
    let mut taken = Taken::default();
    assert!(taken.takes(WIN, true, true, false));
    // The release never arrived, for example because the screen was locked.
    assert!(!taken.takes(WIN, true, false, false));
    assert!(!taken.takes(WIN, false, false, true));
}

#[test]
fn keys_are_tracked_separately() {
    let mut taken = Taken::default();
    assert!(taken.takes(WIN, true, true, false));
    assert!(!taken.takes(RIGHT_WIN, true, false, false));
    assert!(!taken.takes(TAB, false, true, false));
    assert!(!taken.takes(RIGHT_WIN, false, true, true));
    assert!(taken.takes(WIN, false, true, false));
}

#[test]
fn a_key_can_be_taken_again_after_its_release() {
    let mut taken = Taken::default();
    for _ in 0..2 {
        assert!(taken.takes(WIN, true, true, false));
        assert!(taken.takes(WIN, false, true, false));
    }
}

#[test]
fn a_release_without_a_press_is_left_alone() {
    let mut taken = Taken::default();
    assert!(!taken.takes(WIN, false, true, false));
    assert!(!taken.takes(WIN, false, true, true));
}
