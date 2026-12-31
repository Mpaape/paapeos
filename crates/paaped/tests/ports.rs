//! The ports the end-to-end tests give to the programs they start: one is of
//! one test until it is over, also while nothing listens on it.

#[path = "support/port.rs"]
mod port;

use port::{Port, END, FIRST};
use std::net::{TcpListener, TcpStream};

#[test]
fn a_port_is_of_one_test_until_it_is_over() {
    let port = Port::free();
    let number = port.number();
    assert!(Port::claim(number).is_none(), "two tests have {number}");

    // A server that was killed is started again where it was.
    for _ in 0..2 {
        drop(TcpListener::bind(port.authority()).expect("it is ours"));
        assert!(Port::claim(number).is_none(), "{number} was let go");
    }
    drop(port);

    // Let go, it is anybody's again: of a test of another process, it may be.
    let again = (0..10).any(|_| {
        let number = Port::free().number();
        Port::claim(number).is_some()
    });
    assert!(again, "no port was let go");
}

#[test]
fn a_port_something_listens_on_is_not_taken() {
    let port = Port::free();
    let number = port.number();
    let other = TcpListener::bind(port.authority()).expect("it is ours");
    drop(port);
    assert!(Port::claim(number).is_none());
    drop(other);
}

/// What the system gives to whoever names no port, to listen or to connect.
#[test]
fn the_system_gives_none_of_them_by_itself() {
    let held: Vec<(TcpListener, TcpStream)> = (0..200)
        .map(|_| {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
            let address = listener.local_addr().expect("its address");
            let stream = TcpStream::connect(address).expect("it listens");
            (listener, stream)
        })
        .collect();
    for (listener, stream) in &held {
        for address in [listener.local_addr(), stream.local_addr()] {
            let given = address.expect("an address").port();
            assert!(
                !(FIRST..END).contains(&given),
                "this system gives {given} by itself: a test's server may find its port taken"
            );
        }
    }
    assert!(Port::claim(FIRST - 1).is_none() && Port::claim(END).is_none());
}
