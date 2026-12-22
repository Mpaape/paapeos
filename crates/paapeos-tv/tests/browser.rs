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
//! The browser is driven over its debugging connection, and every step waits
//! for what it expects to be on the page, in real time: how long a module
//! takes to compile depends on the machine, and no fixed wait is right.
//!
//! CI names both in the job that builds the module. Without them the test
//! says it was skipped and passes: no other test of the workspace needs a
//! browser.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the page posted, in order.
type Posted = Arc<Mutex<Vec<String>>>;

/// Serves the files of `dist` and a few fixed answers of the media routes;
/// any other path is `404`, which is what a server that is not paapeOS
/// answers.
fn serve(dist: PathBuf) -> (u16, Posted) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let posted = Posted::default();
    let kept = Arc::clone(&posted);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dist = dist.clone();
            let kept = Arc::clone(&kept);
            std::thread::spawn(move || answer(stream, &dist, &kept));
        }
    });
    (port, posted)
}

/// The answers to asking to watch and to what became of it.
fn watching(path: &str, body: &str) -> Option<&'static str> {
    Some(match path {
        "/api/v1/media/players" => {
            r#"{"sources":[{"id":"source-a","name":"Media source","players":[],"apps":[{"platform":"tizen","id":"org.example.films"}],"error":null}]}"#
        }
        "/api/v1/media/catalog/source-a/watch" if body.contains("film-b") => {
            r#"{"watch":"w_two","state":"waiting","app":{"platform":"tizen","id":"org.example.films"},"player":null,"wait_secs":25}"#
        }
        "/api/v1/media/catalog/source-a/watch" => {
            r#"{"watch":"w_one","state":"waiting","app":{"platform":"tizen","id":"org.example.films"},"player":null,"wait_secs":25}"#
        }
        "/api/v1/media/watch/w_one" => {
            r#"{"state":"playing","player":{"id":"p1","name":"Living room"}}"#
        }
        "/api/v1/media/watch/w_two" => {
            r#"{"state":"open","player":null,"reason":"several","players":[{"id":"p1","name":"Living room","product":"Films"},{"id":"p2","name":"Bedroom","product":"Films"}]}"#
        }
        _ => return None,
    })
}

fn answer(mut stream: TcpStream, dist: &Path, posted: &Posted) {
    // The whole request is read before answering: closing a connection
    // with unread bytes resets it.
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut header = String::new();
    let mut length = 0;
    while matches!(reader.read_line(&mut header), Ok(n) if n > 2) {
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
        header.clear();
    }
    let mut sent = vec![0; length];
    if reader.read_exact(&mut sent).is_err() {
        return;
    }
    let sent = String::from_utf8_lossy(&sent).into_owned();
    if line.starts_with("POST ") {
        posted.lock().expect("what was posted").push(sent.clone());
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
    let media = match path {
        "/api/v1/media/catalog" => Some(
            r#"{"sources":[{"id":"source-a","name":"Media source","libraries":[{"id":"library-a","title":"Films","kind":"movie"}]}]}"#,
        ),
        "/api/v1/media/catalog/source-a/library-a?offset=0&limit=30" => {
            Some(r#"{"items":[{"id":"film-a","title":"First film"}],"next_offset":30}"#)
        }
        "/api/v1/media/catalog/source-a/library-a?offset=30&limit=30" => {
            Some(r#"{"items":[{"id":"film-b","title":"Second film"}],"next_offset":null}"#)
        }
        _ => watching(path, &sent),
    };
    let (status, kind, body) = if let Some(body) = media {
        ("200 OK", "application/json", body.as_bytes().to_vec())
    } else {
        match std::fs::read(dist.join(name)) {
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
        }
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

/// How long a step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(60);

/// A headless Chromium and the debugging connection to its one page.
struct Browser {
    process: Child,
    profile: PathBuf,
    socket: Option<TcpStream>,
    sent: u64,
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

impl Browser {
    fn start(chromium: &str) -> Browser {
        let profile =
            std::env::temp_dir().join(format!("paapeos-tv-browser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile).expect("a profile directory");
        let process = Command::new(chromium)
            .args([
                "--headless",
                "--no-sandbox",
                "--disable-gpu",
                "--no-first-run",
                "--window-size=1920,1080",
                "--remote-debugging-port=0",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Chromium runs");
        // From here on, dropping `browser` stops the program.
        let mut browser = Browser {
            process,
            profile,
            socket: None,
            sent: 0,
        };
        // Chromium writes the port it chose into its profile.
        let port: u16 = eventually("the DevTools port", || {
            std::fs::read_to_string(browser.profile.join("DevToolsActivePort"))
                .ok()?
                .lines()
                .next()?
                .parse()
                .ok()
        });
        let path = eventually("the page's DevTools address", || {
            let listed: serde_json::Value = serde_json::from_str(&get(port, "/json/list")?).ok()?;
            let page = listed
                .as_array()?
                .iter()
                .find(|target| target["type"] == "page")?;
            let address = page["webSocketDebuggerUrl"].as_str()?;
            Some(address[address.find("/devtools/")?..].to_owned())
        });
        let mut socket = TcpStream::connect(("127.0.0.1", port)).expect("the DevTools port");
        // A step that hangs fails, instead of hanging the test.
        socket
            .set_read_timeout(Some(PATIENCE))
            .expect("a time limit");
        write!(
            socket,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: cGFhcGVvcy10di10ZXN0IQ==\r\n\r\n"
        )
        .expect("the upgrade is sent");
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).expect("the upgrade's answer");
            answer.push(byte[0]);
        }
        assert!(
            answer.starts_with(b"HTTP/1.1 101"),
            "{}",
            String::from_utf8_lossy(&answer)
        );
        browser.socket = Some(socket);
        browser
    }

    fn socket(&self) -> &TcpStream {
        self.socket.as_ref().expect("connected")
    }

    /// Sends one debugging command and waits for its answer.
    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.sent += 1;
        let id = self.sent;
        let message = serde_json::json!({"id": id, "method": method, "params": params}).to_string();
        // One text frame, masked as a client's must be (with a mask of
        // zeros, which leaves the bytes as they are).
        let mut frame = vec![0x81];
        match message.len() {
            length @ 0..=125 => frame.push(0x80 | u8::try_from(length).expect("small")),
            length @ 126..=65535 => {
                frame.push(0x80 | 126);
                frame.extend(u16::try_from(length).expect("fits").to_be_bytes());
            }
            length => {
                frame.push(0x80 | 127);
                frame.extend(u64::try_from(length).expect("fits").to_be_bytes());
            }
        }
        frame.extend([0; 4]);
        frame.extend(message.as_bytes());
        self.socket()
            .write_all(&frame)
            .expect("the command is sent");
        loop {
            let answer: serde_json::Value =
                serde_json::from_slice(&self.message()).expect("DevTools answers JSON");
            if answer["id"] == id {
                assert!(answer["error"].is_null(), "{method}: {answer}");
                return answer["result"].clone();
            }
        }
    }

    /// Reads one whole message, putting its frames together.
    fn message(&mut self) -> Vec<u8> {
        let mut socket = self.socket();
        let mut message = Vec::new();
        loop {
            let mut head = [0; 2];
            socket.read_exact(&mut head).expect("a frame");
            let length = match head[1] & 0x7f {
                126 => {
                    let mut bytes = [0; 2];
                    socket.read_exact(&mut bytes).expect("a length");
                    u64::from(u16::from_be_bytes(bytes))
                }
                127 => {
                    let mut bytes = [0; 8];
                    socket.read_exact(&mut bytes).expect("a length");
                    u64::from_be_bytes(bytes)
                }
                short => u64::from(short),
            };
            let mut payload = vec![0; usize::try_from(length).expect("fits")];
            socket.read_exact(&mut payload).expect("a payload");
            // Text and its continuations; pings and the like are skipped.
            if head[0] & 0x0f <= 1 {
                message.extend(payload);
                if head[0] & 0x80 != 0 {
                    return message;
                }
            }
        }
    }

    fn open(&mut self, url: &str) {
        self.call("Page.navigate", serde_json::json!({"url": url}));
    }

    /// What an expression of the page's language gives.
    fn evaluate(&mut self, expression: &str) -> serde_json::Value {
        self.call(
            "Runtime.evaluate",
            serde_json::json!({"expression": expression, "returnByValue": true}),
        )["result"]["value"]
            .clone()
    }

    /// The page's document as it is now.
    fn document(&mut self) -> String {
        self.evaluate("document.documentElement.outerHTML")
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// Waits until the page's document is as expected, and answers it.
    fn wait_for(&mut self, what: &str, expected: impl Fn(&str) -> bool) -> String {
        let started = Instant::now();
        loop {
            let document = self.document();
            if expected(&document) {
                return document;
            }
            assert!(
                started.elapsed() < PATIENCE,
                "the page never showed {what}: {document}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Presses a key of the remote control, by its code.
    fn press(&mut self, code: u32) {
        for kind in ["rawKeyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                serde_json::json!({"type": kind, "windowsVirtualKeyCode": code}),
            );
        }
    }
}

/// Tries until it gives something, for as long as [`PATIENCE`].
fn eventually<T>(what: &str, mut attempt: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = attempt() {
            return value;
        }
        assert!(started.elapsed() < PATIENCE, "never got {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The body of a plain `GET` to the browser's debugging port. The length
/// the answer names is read, since the browser keeps the connection open.
fn get(port: u16, path: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .ok()?;
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? <= 2 {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok()?;
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

/// The state drawn for the check called `name`.
fn state(document: &str, name: &str) -> String {
    let from = document
        .find(&format!(r#"<span class="name">{name}</span>"#))
        .unwrap_or_else(|| panic!("no check named {name}: {document}"));
    let rest = &document[from..];
    let rest = &rest[rest.find(r#"<span class="state">"#).expect("a state") + 20..];
    rest[..rest.find('<').expect("its end")].to_owned()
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
    let (port, posted) = serve(PathBuf::from(dist));
    let page = format!("http://127.0.0.1:{port}/index.html");
    let mut browser = Browser::start(&chromium);
    let focused =
        |id: &'static str| move |document: &str| document.contains(&format!(r#"focus" id="{id}""#));

    // No server: the module replaces the page's first words, the home
    // screen says there is no server, and the menu has focus.
    browser.open(&page);
    let home = browser.wait_for("the home screen", |document| {
        document.contains(r#"id="band-0""#)
    });
    assert!(!home.contains(r#"id="boot""#), "{home}");
    assert!(
        home.contains(r#"<div class="item tab focus" id="item-0-0">Library</div>"#),
        "{home}"
    );
    assert!(home.contains("No paapeOS server"), "{home}");
    assert!(
        home.contains(r#"<span id="where">no server</span>"#),
        "{home}"
    );

    // Home keeps playback, requests and apps within reach. Tools live
    // one level deeper and Return restores focus at both levels.
    assert!(home.contains(">More</div>"));
    assert!(!home.contains(">Activity</div>"));
    assert!(!home.contains(">System</div>"));
    assert!(!home.contains(">Diagnosis</div>"));
    browser.press(39);
    browser.wait_for("focus on the second tab", focused("item-0-1"));
    browser.press(39);
    browser.press(39);
    browser.wait_for("focus on More", focused("item-0-3"));
    browser.press(13);
    let more = browser.wait_for("the tools", |doc| doc.contains(">Diagnosis</div>"));
    assert!(more.contains(">Activity</div>") && more.contains(">System</div>"));
    assert!(focused("item-0-0")(&more));
    browser.press(39);
    browser.press(39);
    browser.wait_for("focus on Diagnosis", focused("item-0-2"));
    browser.press(13);
    let opened = browser.wait_for("the diagnosis page", |document| {
        document.contains(r#"<span id="title">Diagnosis</span>"#)
    });
    assert!(focused("item-0-0")(&opened), "{opened}");
    browser.press(40);
    browser.wait_for("focus on the second check", focused("item-1-0"));
    browser.press(10009);
    browser.wait_for("focus back on Diagnosis", |doc| {
        doc.contains(">Diagnosis</div>") && focused("item-0-2")(doc)
    });
    browser.press(10009);
    let back = browser.wait_for("the home screen again", |document| {
        document.contains(r#"<span id="title">Home</span>"#)
    });
    assert!(focused("item-0-3")(&back), "{back}");

    // The diagnosis page: what a browser has is measured, and what only a
    // television has is said to be absent, not failed. What answers at the
    // server's address is not paapeOS, and not over https.
    let server = format!("http://127.0.0.1:{port}");
    browser.open(&format!(
        "{page}?start=diagnosis&server={server}&media=https://media.example.org/a.mkv&app=org.example.player"
    ));
    let diagnosis = browser.wait_for("the server's check to finish", |document| {
        document.contains(r#"<span class="name">Server</span>"#)
            && !["WAITING", "RUNNING"].contains(&state(document, "Server").as_str())
    });
    assert_eq!(state(&diagnosis, "Engine"), "OK");
    assert!(
        diagnosis.contains("tizen absent, webapis absent, avplay absent"),
        "{diagnosis}"
    );
    assert_eq!(state(&diagnosis, "Load time"), "OK");
    assert_eq!(state(&diagnosis, "Player"), "NOT ON THIS DEVICE");
    assert_eq!(state(&diagnosis, "Open another app"), "NOT ON THIS DEVICE");
    assert_eq!(state(&diagnosis, "Server"), "FAILED");
    assert!(diagnosis.contains("answered 404 over http"), "{diagnosis}");
    assert!(focused("item-0-0")(&diagnosis), "{diagnosis}");

    // A server that answers, but not with a screen: the home screen says
    // what came back instead of showing rows.
    browser.open(&format!("{page}?server={server}"));
    let refused = browser.wait_for("the server's answer", |document| {
        document.contains("The server answered 404.")
    });
    assert!(!refused.contains(r#"class="band row""#), "{refused}");

    // A fixture catalogue is shown through the same navigation path as a
    // real server: source library, page of films, and a subsequent page.
    browser.wait_for("the Library tab", focused("item-0-0"));
    browser.press(13);
    browser.wait_for("the catalogue", |document| {
        document.contains("Media source") && document.contains("Films")
    });
    browser.press(13);
    browser.wait_for("the first library page", |document| {
        document.contains("First film") && document.contains("Next page")
    });
    browser.press(39);
    browser.wait_for("the next page control", focused("item-0-1"));
    browser.press(13);
    browser.wait_for("the second library page", |document| {
        document.contains("Second film") && !document.contains("Next page")
    });
    browser.press(13);
    browser.wait_for("details before playback", |document| {
        document.contains("Play") && document.contains("Second film")
    });
    // A film that cannot play here leaves the person on its details, with
    // the reason: there is no page of failure to come back from.
    // A browser has no application to hand the film to: it is played here,
    // and the screen says why before saying why it could not be.
    browser.press(13);
    let refused = browser.wait_for("TLS is required for playback", |document| {
        document.contains(
            "There is no application for this television: playing here. \
             An HTTPS server is required for playback.",
        )
    });
    assert!(
        refused.contains("Play</h3>") && refused.contains("Second film"),
        "{refused}"
    );
    browser.press(10009);
    browser.wait_for("the film list again", |document| {
        document.contains("Second film") && !document.contains("Play</h3>")
    });
    assert!(posted.lock().expect("what was posted").is_empty());

    handing_over(&mut browser, &page, &server, &posted);
}

/// A stand-in for what a television adds to a browser: enough to say whether
/// an application is installed and to be asked to open it.
const TELEVISION: &str = r"
window.tizen = { application: {
  getAppInfo: function (id) {
    if (location.search.indexOf('absent') >= 0) { throw new Error('NotFoundError'); }
    return { name: 'Films app' };
  },
  launch: function (id, opened) {
    document.documentElement.setAttribute('data-launched', id);
    opened();
  }
} };
";

/// From the home screen to the details of the first film of the library.
fn to_the_first_film(browser: &mut Browser, url: &str) {
    browser.open(url);
    browser.wait_for("the server's answer", |document| {
        document.contains("The server answered 404.")
    });
    browser.press(13);
    browser.wait_for("the catalogue", |document| {
        document.contains("Media source")
    });
    browser.press(13);
    browser.wait_for("the first library page", |document| {
        document.contains("First film") && document.contains("Next page")
    });
    browser.press(13);
    browser.wait_for("details before playback", |document| {
        document.contains("Play</h3>")
    });
}

/// Choosing a film on a television: the server is asked, the application is
/// opened, and what happened is said when the page comes back.
fn handing_over(browser: &mut Browser, page: &str, server: &str, posted: &Posted) {
    let back_in_front = "document.dispatchEvent(new Event('visibilitychange'))";
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": TELEVISION}),
    );

    to_the_first_film(browser, &format!("{page}?server={server}"));
    browser.press(13);
    let opened = browser.wait_for("the application opened", |document| {
        document.contains("Films app opened")
    });
    assert!(
        opened.contains("<h1>Opening Films app on this television…</h1>")
            && opened.contains(r#"data-launched="org.example.films""#),
        "{opened}"
    );
    assert_eq!(
        posted.lock().expect("what was posted").as_slice(),
        [r#"{"item":"film-a","own":true,"platform":"tizen","resume":true}"#]
    );
    browser.evaluate(back_in_front);
    browser.wait_for("what happened", |document| {
        document.contains("<h1>It is playing in Films app.</h1>") && document.contains("Play here")
    });
    let key = format!("localStorage.getItem('paapeos-tv-player:{server}|source-a')");
    assert_eq!(browser.evaluate(&key), "p1");

    // Back again after the film: the server no longer keeps the request.
    browser.evaluate("sessionStorage.setItem('paapeos-tv-watch', 'w_gone')");
    browser.evaluate(back_in_front);
    browser.wait_for("the application was opened, and no failure", |document| {
        document.contains(
            "<h1>Films app was opened. What came of the title there is no longer known.</h1>",
        )
    });

    // Return is in focus where it plays already: it leads to the details.
    browser.press(13);
    browser.wait_for("the details again", |document| {
        document.contains("Play</h3>") && !document.contains(r#"class="handover""#)
    });
    browser.press(10009);
    browser.wait_for("the film list", |document| document.contains("Next page"));
    browser.press(39);
    browser.press(13);
    browser.wait_for("the second page", |document| {
        document.contains("Second film") && !document.contains("Next page")
    });
    browser.press(13);
    browser.wait_for("its details", |document| document.contains("Play</h3>"));
    browser.press(13);
    browser.wait_for("the application opened", |document| {
        document.contains("Films app opened")
    });
    browser.evaluate(back_in_front);
    browser.wait_for("the players to choose from", |document| {
        document.contains("<h1>Which of these is this television?</h1>")
            && document.contains("Bedroom")
    });
    browser.press(39);
    browser.press(13);
    browser.wait_for("the film handed to the chosen player", |document| {
        document.contains("Films app opened")
    });
    assert_eq!(browser.evaluate(&key), "p2");
    let last = posted
        .lock()
        .expect("what was posted")
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(last.contains(r#""player":"p2""#), "{last}");

    // Not installed here: it plays here, without asking the server to watch.
    let asked = posted.lock().expect("what was posted").len();
    to_the_first_film(browser, &format!("{page}?server={server}&absent=1"));
    browser.press(13);
    browser.wait_for("playing here, and why", |document| {
        document.contains(
            "Media source is not installed on this television: playing here. \
             An HTTPS server is required for playback.",
        )
    });
    assert_eq!(posted.lock().expect("what was posted").len(), asked);
}
