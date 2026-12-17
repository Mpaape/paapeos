//! The built application, opened in a real Chromium that has none of a
//! television's interfaces: it must start, draw, and say what is missing.
//!
//! The test needs two things a plain `cargo test` does not have, so it
//! only runs when both are named:
//!
//! - `PAAPEOS_TV_DIST`: a directory with the page and the output of
//!   `wasm-bindgen` (see `docs/how-to/try-the-tv-prototype.md`);
//! - `PAAPEOS_TV_CHROMIUM`: a Chromium or Chrome program.
//!
//! CI names both in the job that builds the module. Without them the test
//! says it was skipped and passes: no other test of the workspace needs a
//! browser.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Serves the files of `dist`, and nothing else: any other path is `404`,
/// which is what a server that is not paapeOS answers.
fn serve(dist: PathBuf) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dist = dist.clone();
            std::thread::spawn(move || answer(stream, &dist));
        }
    });
    port
}

fn answer(mut stream: TcpStream, dist: &Path) {
    // The whole request is read before answering: closing a connection
    // with unread bytes resets it.
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut header = String::new();
    while matches!(reader.read_line(&mut header), Ok(n) if n > 2) {
        header.clear();
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let name = path
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_start_matches('/');
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    let (status, kind, body) = match std::fs::read(dist.join(name)) {
        Ok(body) if plain => {
            let kind = match name.rsplit('.').next() {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript",
                Some("css") => "text/css",
                Some("wasm") => "application/wasm",
                _ => "application/octet-stream",
            };
            ("200 OK", kind, body)
        }
        _ => ("404 Not Found", "text/plain", b"not here".to_vec()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

/// The page's document after the application had time to start.
fn document(chromium: &str, url: &str) -> String {
    let output = Command::new(chromium)
        .args([
            "--headless",
            "--no-sandbox",
            "--disable-gpu",
            "--window-size=1920,1080",
            "--virtual-time-budget=8000",
            "--dump-dom",
            url,
        ])
        .output()
        .expect("Chromium runs");
    assert!(
        output.status.success(),
        "Chromium failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_application_starts_in_a_browser_that_is_not_a_television() {
    let (Ok(dist), Ok(chromium)) = (
        std::env::var("PAAPEOS_TV_DIST"),
        std::env::var("PAAPEOS_TV_CHROMIUM"),
    ) else {
        eprintln!("skipped: PAAPEOS_TV_DIST and PAAPEOS_TV_CHROMIUM are not both set");
        return;
    };
    // Chromium 94 has no WebAssembly reference types: the glue must not
    // keep its values in a table of them (ADR 38).
    let glue = std::fs::read_to_string(Path::new(&dist).join("paapeos_tv.js")).expect("the glue");
    assert!(
        !glue.contains("externref"),
        "the module was built with reference types"
    );
    let port = serve(PathBuf::from(dist));
    let page = format!("http://127.0.0.1:{port}/index.html");

    // No server: the home screen says so, and the menu has focus.
    let home = document(&chromium, &page);
    assert!(
        !home.contains(r#"id="boot""#),
        "the module replaces the page's first words: {home}"
    );
    assert!(
        home.contains(r#"<div class="item tab focus" id="item-0-0">Overview</div>"#),
        "{home}"
    );
    assert!(home.contains("No paapeOS server"), "{home}");
    assert!(
        home.contains(r#"<span id="where">no server</span>"#),
        "{home}"
    );

    // The diagnosis page: what a browser has is measured, and what only a
    // television has is said to be absent, not failed.
    let server = format!("http://127.0.0.1:{port}");
    let diagnosis = document(
        &chromium,
        &format!("{page}?start=diagnosis&server={server}&media=https://media.example.org/a.mkv&app=org.example.player"),
    );
    let state = |name: &str| {
        let from = diagnosis
            .find(&format!(r#"<span class="name">{name}</span>"#))
            .unwrap_or_else(|| panic!("no check named {name}: {diagnosis}"));
        let rest = &diagnosis[from..];
        let rest = &rest[rest.find(r#"<span class="state">"#).expect("a state") + 20..];
        rest[..rest.find('<').expect("its end")].to_owned()
    };
    assert_eq!(state("Engine"), "OK");
    assert!(
        diagnosis.contains("tizen absent, webapis absent, avplay absent"),
        "{diagnosis}"
    );
    assert_eq!(state("Load time"), "OK");
    assert_eq!(state("Player (AVPlay)"), "NOT ON THIS DEVICE");
    assert_eq!(state("Open another app"), "NOT ON THIS DEVICE");
    // What answers at that address is not paapeOS, and not over https.
    assert_eq!(state("Server"), "FAILED");
    assert!(diagnosis.contains("answered 404 over http"), "{diagnosis}");
    assert!(
        diagnosis.contains(r#"id="item-0-0""#) && diagnosis.contains("focus"),
        "{diagnosis}"
    );

    // A server that answers, but not with a screen: the home screen says
    // what came back instead of showing rows.
    let refused = document(&chromium, &format!("{page}?server={server}"));
    assert!(refused.contains("The server answered 404."), "{refused}");
    assert!(!refused.contains(r#"class="band row""#), "{refused}");
}
