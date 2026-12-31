//! While the server restarts: what a person who opens a page sees, through a
//! proxy that answers in the server's place, and how the page comes back.

use super::{clear_windows, eventually, home, sign_in, Browser, Lab};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// The lab answers.
const THERE: u8 = 0;
/// It does not, and the proxy says "bad gateway".
const RESTARTS: u8 = 1;
/// The desktop's or the telephone's application did not reach it, and says so.
const NOT_REACHED: u8 = 2;

/// A reverse proxy before the lab, which `away` tells how to answer. Returns
/// its address.
fn proxy(lab: &str, away: Arc<AtomicU8>) -> String {
    let lab = lab.trim_start_matches("http://").to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let (lab, away) = (lab.clone(), Arc::clone(&away));
            std::thread::spawn(move || serve(client, &lab, &away));
        }
    });
    format!("http://{address}")
}

/// One request, and its answer: every connection is closed after it, so that
/// each request is asked while the proxy stands as it does now.
fn serve(mut client: TcpStream, lab: &str, away: &AtomicU8) {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let says = match away.load(Ordering::SeqCst) {
        THERE => None,
        NOT_REACHED => Some("x-paapeos-server: away\r\n"),
        _ => Some(""),
    };
    if let Some(says) = says {
        let _ = write!(client, "HTTP/1.1 502 Bad Gateway\r\n{says}Content-Type: text/plain\r\nContent-Length: 11\r\nConnection: close\r\n\r\nBad Gateway");
        return;
    }
    let Ok(mut server) = TcpStream::connect(lab) else {
        return;
    };
    let head = String::from_utf8_lossy(&head);
    let kept: String = head
        .trim_end()
        .split("\r\n")
        .filter(|line| !line.to_ascii_lowercase().starts_with("connection:"))
        .map(|line| format!("{line}\r\n"))
        .collect();
    if write!(server, "{kept}Connection: close\r\n\r\n").is_err() {
        return;
    }
    let (Ok(mut from_client), Ok(mut to_server)) = (client.try_clone(), server.try_clone()) else {
        return;
    };
    // What the request carries after its head.
    std::thread::spawn(move || std::io::copy(&mut from_client, &mut to_server));
    let _ = std::io::copy(&mut server, &mut client);
    let _ = client.shutdown(Shutdown::Both);
}

#[test]
fn while_the_server_restarts_the_page_says_so_and_comes_back() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let away = Arc::new(AtomicU8::new(THERE));
    let base = proxy(&lab.url, Arc::clone(&away));
    let mut browser = Browser::start(&chromium);
    for (width, height, phone) in [(1440, 900, false), (393, 851, true)] {
        away.store(THERE, Ordering::SeqCst);
        browser.emulate(width, height, phone, true);
        sign_in(&mut browser, &base, &lab.token);
        // A page of signing in installs the worker at this address.
        browser.open(&format!("{base}/offline"));
        eventually("the service worker at work", || {
            let at_work = browser.eval("!!navigator.serviceWorker.controller");
            (at_work == true).then_some(())
        });
        clear_windows(&mut browser);
        browser.open(&format!("{base}/shell"));
        home(&mut browser);
        browser.nothing_went_wrong(&format!("{width}: before the restart"));

        // The home that is open says it too, and an application that did not
        // reach the server claims no restart.
        for (how, begins) in [
            (RESTARTS, "paapeOS is restarting. No data since "),
            (NOT_REACHED, "No data since "),
        ] {
            away.store(how, Ordering::SeqCst);
            browser.eval("paapeosShell.poll()");
            browser.wait_for(
                begins,
                &format!("!document.querySelector('#offline').hidden && document.querySelector('#offline').textContent.startsWith('{begins}')"),
            );
        }

        away.store(RESTARTS, Ordering::SeqCst);
        clear_windows(&mut browser);
        browser.open(&format!("{base}/shell?from=restart"));
        browser.wait_for(
            "the page of a restart",
            "document.querySelector('[data-restarting]') && document.readyState === 'complete'",
        );
        assert_eq!(
            browser.eval("document.querySelector('h1').textContent"),
            "paapeOS is restarting",
            "{width}"
        );
        browser.shot(&format!("{width}-restarting"));

        // It comes back by itself, to the address that was asked for.
        away.store(THERE, Ordering::SeqCst);
        browser.wait_for(
            "the home again",
            "location.search === '?from=restart' && document.querySelector('#shell-data') && document.readyState === 'complete'",
        );
        home(&mut browser);
        // What the proxy refused meanwhile is in the console.
        browser.eval("1");
        browser.problems.retain(|problem| !problem.contains("502"));
        browser.nothing_went_wrong(&format!("{width}: after the restart"));
    }
}
