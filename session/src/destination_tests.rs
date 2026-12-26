//! Where the RDP client connects: the host and the port must stay apart, so
//! an IPv6 address is never read together with the port as one address.

use crate::destination;

#[test]
fn compressed_ipv6_keeps_its_port() {
    let destination = destination("2001:db8::5", 3389);
    assert_eq!(destination.name(), "2001:db8::5");
    assert_eq!(destination.port(), 3389);
    assert_eq!(destination.to_string(), "[2001:db8::5]:3389");
}

#[test]
fn ipv6_loopback_with_another_port() {
    let destination = destination("::1", 13389);
    assert_eq!(destination.name(), "::1");
    assert_eq!(destination.port(), 13389);
    assert_eq!(destination.to_string(), "[::1]:13389");
}

#[test]
fn link_local_ipv6() {
    let destination = destination("fe80::1", 3389);
    assert_eq!(destination.name(), "fe80::1");
    assert_eq!(destination.port(), 3389);
}

#[test]
fn ipv4_address() {
    let destination = destination("192.0.2.7", 3390);
    assert_eq!(destination.name(), "192.0.2.7");
    assert_eq!(destination.port(), 3390);
    assert_eq!(destination.to_string(), "192.0.2.7:3390");
}

#[test]
fn host_name() {
    let destination = destination("desk.example", 3389);
    assert_eq!(destination.name(), "desk.example");
    assert_eq!(destination.port(), 3389);
    assert_eq!(destination.to_string(), "desk.example:3389");
}

#[test]
fn tunnel_end_on_this_computer() {
    let destination = destination("127.0.0.1", 50123);
    assert_eq!(destination.name(), "127.0.0.1");
    assert_eq!(destination.port(), 50123);
}

/// An IPv6 address written the way it appears before a port, in brackets,
/// is the same address. The name is used for TLS, which takes no brackets.
#[test]
fn ipv6_in_brackets() {
    let destination = destination("[2001:db8::5]", 3389);
    assert_eq!(destination.name(), "2001:db8::5");
    assert_eq!(destination.port(), 3389);
    assert_eq!(destination.to_string(), "[2001:db8::5]:3389");
}

#[test]
fn ipv6_loopback_in_brackets() {
    let destination = destination("[::1]", 13389);
    assert_eq!(destination.name(), "::1");
    assert_eq!(destination.port(), 13389);
    assert_eq!(destination.to_string(), "[::1]:13389");
}

/// Only brackets around an IPv6 address are dropped.
#[test]
fn brackets_around_anything_else_stay() {
    for host in ["[desk.example]", "[192.0.2.7]", "[2001:db8::5", "2001:db8::5]", "[]", "[[::1]]"] {
        let destination = destination(host, 3389);
        assert_eq!(destination.name(), host);
        assert_eq!(destination.port(), 3389);
    }
}
