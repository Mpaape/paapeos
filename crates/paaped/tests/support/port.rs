//! The port of a program that a test starts.
//!
//! The address is written before the program listens: in its configuration
//! (`public_url`), in the one of the server that may reach it, in what an
//! agent keeps; and a server that is started again is looked for where it was.
//! So the port is chosen by the test, and nobody else may take it from then
//! until the test is over, whether something listens on it or not.
//!
//! A port the system picked and that was let go is not that: the next test
//! that asks for one may be given the same. These are outside what a system
//! hands out by itself (from 32768 on Linux, from 49152 on Windows and macOS),
//! so no socket that did not name one is ever on it; and among the tests of
//! every process of this computer, one is of whoever holds the UDP socket of
//! the same number, which the system gives once and takes back when its owner
//! ends, however it ends.

#![allow(dead_code)]

use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};

/// The first port a test may take.
pub const FIRST: u16 = 20_000;
/// The first after them.
pub const END: u16 = 30_000;

/// A port of the loopback interface, this test's until it is dropped.
#[derive(Debug)]
pub struct Port {
    number: u16,
    _claim: UdpSocket,
}

impl Port {
    /// One that nobody has.
    pub fn free() -> Port {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let count = u32::from(END - FIRST);
        // Two processes begin apart, so that they seldom ask for the same.
        let start = std::process::id().wrapping_mul(97) % count;
        (0..count)
            .find_map(|_| {
                let next = (start + NEXT.fetch_add(1, Ordering::Relaxed)) % count;
                Port::claim(FIRST + u16::try_from(next).expect("below the count"))
            })
            .expect("a free port")
    }

    /// This one, when it is among those of the tests and nobody has it.
    pub fn claim(number: u16) -> Option<Port> {
        if !(FIRST..END).contains(&number) {
            return None;
        }
        let claim = UdpSocket::bind((Ipv4Addr::LOCALHOST, number)).ok()?;
        // Of a program that is no test, and listens on it already.
        TcpListener::bind((Ipv4Addr::LOCALHOST, number)).ok()?;
        Some(Port {
            number,
            _claim: claim,
        })
    }

    /// Its number.
    pub fn number(&self) -> u16 {
        self.number
    }

    /// `127.0.0.1:<number>`.
    pub fn authority(&self) -> String {
        format!("{}:{}", Ipv4Addr::LOCALHOST, self.number)
    }
}
