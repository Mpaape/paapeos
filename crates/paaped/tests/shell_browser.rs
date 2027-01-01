//! The visual shell in a real browser, at a desktop's size and a phone's,
//! in light and dark, with every module fed from fixtures: the home
//! screen, a group, a module's window, search, Settings and edit mode.
//! Any error in the browser's console, any script error, any request that
//! fails or answers `4xx` or `5xx` fails the test.
//!
//! Then the same shell as two members of the house, each with a private app
//! and the media server they share (ADR 49): each finds their own tiles and
//! no sign of the other's.
//!
//! The test needs a Chromium or Chrome program, named in
//! `PAAPEOS_SHELL_CHROMIUM`; without it the test says it was skipped and
//! passes, as no other test of the workspace needs a browser. CI names it.
//! With `PAAPEOS_SHELL_SHOTS` naming a directory, a screenshot of every step
//! is kept there (CI keeps them as an artefact).
//!
//! Last, the bookmarks example of `examples/apps` is built, run and
//! installed, and the chart it sends is looked for in its window; its form is
//! filled in wrong and corrected, in the shell and on the page without a
//! script.
//!
//! The lab is the `shell_lab` example of this crate (`cargo test` builds
//! it): one fake upstream answers as the products behind the adapters do,
//! from the adapters' fixtures, and the real server reads it. The browser
//! is driven over its debugging connection, and every step waits for what
//! it expects to be on the page.

#[path = "support/example_app.rs"]
mod example_app;
#[path = "shell_browser/passages.rs"]
mod passages;
#[path = "shell_browser/pictures.rs"]
mod pictures;
#[path = "support/port.rs"]
mod port;
#[path = "support/provider.rs"]
mod provider;
#[path = "shell_browser/readings.rs"]
mod readings;
#[path = "shell_browser/restart.rs"]
mod restart;
#[path = "shell_browser/stopped.rs"]
mod stopped;
#[path = "support/test_dir.rs"]
mod test_dir;
#[path = "shell_browser/two_steps.rs"]
mod two_steps;

use base64::Engine as _;
use port::Port;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

/// How long a step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(60);

/// How many actions the server takes from one person in a minute, which begins
/// at the first of them.
const ACTIONS: usize = 10;
const MINUTE: Duration = Duration::from_secs(60);
/// The most actions a walk asks for from one look at the home to the next.
const WALK: usize = 3;

/// An HTTPS address the lab is shown at: what the browser asks of it is
/// answered with the lab's pages, headers included.
const PUBLIC: &str = "https://paapeos.homelab.example";

/// The `shell_lab` example, running, and what it printed.
struct Lab {
    process: Child,
    /// Held open: the lab stops when it closes.
    input: Option<ChildStdin>,
    /// Where the server keeps its state: removed once the lab has ended.
    dir: test_dir::TestDir,
    url: String,
    token: String,
    /// The tokens of the members ana and bo.
    members: [String; 2],
}

impl Drop for Lab {
    fn drop(&mut self) {
        // Closing its input stops the lab, which stops the server.
        drop(self.input.take());
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if matches!(self.process.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Lab {
    /// The lab, which lets apps be installed from `app` when there is one.
    fn start(app: Option<&str>) -> Lab {
        Lab::started_with(app.map(|app| ("PAAPEOS_LAB_APP", app)), None)
    }

    /// The lab behind a reverse proxy that asks it about a wiki.
    fn behind_a_proxy() -> Lab {
        Lab::started_with(Some(("PAAPEOS_LAB_BEHIND_A_PROXY", PUBLIC)), None)
    }

    /// The lab with the machines of the day the figures are drawn with.
    fn on_a_day(day: &str) -> Lab {
        Lab::started_with(Some(("PAAPEOS_LAB_DAY", day)), None)
    }

    /// The lab in which a film plays and what was asked for is on its way,
    /// whose request manager serves pictures or `refused` to.
    fn with_pictures(how: &str) -> Lab {
        Lab::started_with(Some(("PAAPEOS_LAB_MEDIA", how)), None)
    }

    /// A server that was told of no cable, on a network that measures itself.
    fn measured() -> Lab {
        Lab::started_with(Some(("PAAPEOS_LAB_NETWORK", "measured")), None)
    }

    /// The lab with services that only its cluster reaches.
    fn with_places() -> Lab {
        Lab::started_with(Some(("PAAPEOS_LAB_PLACES", "1")), None)
    }

    /// A server with nothing on it but the pages of signing in, in one of
    /// the lab's states.
    fn at_the_door(state: &str) -> Lab {
        Lab::started_with(None, Some(state))
    }

    fn started_with(variable: Option<(&str, &str)>, door: Option<&str>) -> Lab {
        let server = PathBuf::from(env!("CARGO_BIN_EXE_paaped"));
        let name = format!("shell_lab{}", std::env::consts::EXE_SUFFIX);
        let program = server.parent().unwrap().join("examples").join(name);
        assert!(
            program.is_file(),
            "{} is missing: build it with cargo build -p paaped --examples",
            program.display()
        );
        let dir = test_dir::TestDir::new("paapeos-shell-browser-");
        let mut command = Command::new(program);
        command.envs(variable);
        // Each way of starting tells its address on a line of its own.
        let address = match door {
            Some(_) => "LOGIN_URL=",
            None => "SHELL_URL=",
        };
        let mut process = command
            .arg(dir.path())
            .arg("--until-stdin-closes")
            .args(door.into_iter().flat_map(|state| ["--door", state]))
            .env("PAAPED", &server)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("the lab starts");
        let input = process.stdin.take();
        let mut lines = BufReader::new(process.stdout.take().expect("its output")).lines();
        let (mut url, mut token, mut ana, mut bo) = (None, None, None, None);
        while url.is_none() || token.is_none() {
            let line = lines
                .next()
                .unwrap_or_else(|| {
                    // Its directory goes with this test: say what it holds.
                    let log = std::fs::read(dir.path().join("paaped.log")).unwrap_or_default();
                    panic!("the lab stopped:\n{}", String::from_utf8_lossy(&log))
                })
                .expect("a line");
            if let Some(at) = line.strip_prefix(address) {
                let at = at.trim_end_matches("/shell").trim_end_matches("/login");
                url = Some(at.to_owned());
            }
            for (key, kept) in [
                ("TOKEN=", &mut token),
                ("TOKEN_ANA=", &mut ana),
                ("TOKEN_BO=", &mut bo),
            ] {
                if let Some(value) = line.strip_prefix(key) {
                    *kept = Some(value.to_owned());
                }
            }
        }
        // The rest of what it prints is read and dropped, so it never
        // blocks on a full pipe.
        std::thread::spawn(move || for _ in lines {});
        Lab {
            process,
            input,
            dir,
            url: url.unwrap(),
            token: token.unwrap(),
            // The pages of signing in alone have no members.
            members: [ana, bo].map(|token| match door {
                None => token.expect("a member's token"),
                Some(_) => String::new(),
            }),
        }
    }
}

/// A headless Chromium, the debugging connection to its one page, and
/// what went wrong on the page since it was last asked.
struct Browser {
    process: Child,
    profile: test_dir::TestDir,
    socket: Option<TcpStream>,
    sent: u64,
    problems: Vec<String>,
    /// Every request the page made, as `DevTools` describes it.
    requests: Vec<String>,
    /// The minute the server counts actions in, as far as the page asked for
    /// them: when it began, and how many there were since.
    acted: Option<(Instant, usize)>,
    /// The port of the server that answers in the place of [`PUBLIC`].
    behind: u16,
    /// What every other request that is held is answered with.
    held: (u16, &'static str),
}

impl Drop for Browser {
    fn drop(&mut self) {
        test_dir::close_browser(&mut self.process, self.socket.as_ref());
    }
}

impl Browser {
    fn start(chromium: &str) -> Browser {
        Browser::start_with(chromium, None)
    }

    /// The same with `preferences` of its own, as somebody who changed the
    /// settings has. The server's public name is this computer's.
    fn start_with(chromium: &str, preferences: Option<&str>) -> Browser {
        let profile = test_dir::TestDir::new("paapeos-shell-chromium-");
        if let Some(preferences) = preferences {
            let first = profile.path().join("Default");
            std::fs::create_dir_all(&first).expect("the profile");
            std::fs::write(first.join("Preferences"), preferences).expect("its settings");
        }
        let process = Command::new(chromium)
            .args([
                "--headless",
                // What is read on a page is in English, whatever this computer speaks.
                "--lang=en-US",
                "--no-sandbox",
                "--disable-gpu",
                "--no-first-run",
                "--hide-scrollbars",
                "--remote-debugging-port=0",
                // What is asked for over http is asked for over http.
                "--disable-features=HttpsUpgrades",
            ])
            .arg(format!(
                "--host-resolver-rules=MAP {} 127.0.0.1",
                PUBLIC.trim_start_matches("https://")
            ))
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Chromium runs");
        let mut browser = Browser {
            process,
            profile,
            socket: None,
            sent: 0,
            problems: Vec::new(),
            requests: Vec::new(),
            acted: None,
            behind: 0,
            held: (502, ""),
        };
        let port: u16 = eventually("the DevTools port", || {
            std::fs::read_to_string(browser.profile.path().join("DevToolsActivePort"))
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
        socket
            .set_read_timeout(Some(PATIENCE))
            .expect("a time limit");
        write!(
            socket,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: cGFhcGVvcy1zaGVsbC10ZQ==\r\n\r\n"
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
        for domain in ["Page", "Runtime", "Log", "Network"] {
            browser.call(&format!("{domain}.enable"), serde_json::json!({}));
        }
        browser
    }

    fn socket(&self) -> &TcpStream {
        self.socket.as_ref().expect("connected")
    }

    /// Sends one debugging command and waits for its answer; the events
    /// that come before it are looked at on the way.
    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let answer = self.answer(method, &params);
        assert!(answer["error"].is_null(), "{method}: {answer}");
        answer["result"].clone()
    }

    /// The same, with the error when that is the answer.
    fn answer(&mut self, method: &str, params: &serde_json::Value) -> serde_json::Value {
        let id = self.send(method, params);
        loop {
            let answer: serde_json::Value =
                serde_json::from_slice(&self.message()).expect("DevTools answers JSON");
            if answer["id"] == id {
                return answer;
            }
            self.event(&answer);
        }
    }

    /// Sends one debugging command and gives its number.
    fn send(&mut self, method: &str, params: &serde_json::Value) -> u64 {
        self.sent += 1;
        let id = self.sent;
        let message = serde_json::json!({"id": id, "method": method, "params": params}).to_string();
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
        id
    }

    /// Keeps what an event says went wrong.
    fn event(&mut self, event: &serde_json::Value) {
        let params = &event["params"];
        match event["method"].as_str() {
            Some("Network.requestWillBeSent") => {
                let mut request = params["request"].clone();
                // Told apart by DevTools because it is never sent.
                request["urlFragment"].take();
                // The one body that may hold an invitation's ticket (ADR 86).
                let url = request["url"].as_str().unwrap_or_default();
                if url.ends_with("/device/enrol/name") {
                    request["postData"].take();
                    request["postDataEntries"].take();
                }
                let path = url_path(request["url"].as_str().unwrap_or_default());
                let acts = path == "/api/v1/commands" || path.starts_with("/api/v1/apps/");
                if acts && request["method"] != "GET" {
                    let going = self.acted.filter(|(first, _)| first.elapsed() < MINUTE);
                    let (first, count) = going.unwrap_or((Instant::now(), 0));
                    self.acted = Some((first, count + 1));
                }
                self.requests.push(request.to_string());
            }
            Some("Fetch.requestPaused") => {
                let asked = params["request"]["url"].as_str().unwrap_or_default();
                let Some(path) = asked.strip_prefix(PUBLIC) else {
                    let (status, body) = self.held;
                    let answer = serde_json::json!({
                        "requestId": params["requestId"],
                        "responseCode": status,
                        "body": base64::engine::general_purpose::STANDARD.encode(body),
                    });
                    self.send("Fetch.fulfillRequest", &answer);
                    return;
                };
                let path = path.split('#').next().unwrap_or_default();
                let form = params["request"]["postData"].as_str();
                let (headers, body) = asked_of(self.behind, path, form).expect("the lab answers");
                let headers: Vec<_> = headers
                    .iter()
                    .map(|(name, value)| serde_json::json!({"name": name, "value": value}))
                    .collect();
                let answer = serde_json::json!({
                    "requestId": params["requestId"],
                    "responseCode": 200,
                    "responseHeaders": headers,
                    "body": base64::engine::general_purpose::STANDARD.encode(body),
                });
                self.send("Fetch.fulfillRequest", &answer);
            }
            _ => {}
        }
        let problem = match event["method"].as_str() {
            Some("Runtime.consoleAPICalled")
                if matches!(params["type"].as_str(), Some("error" | "warning")) =>
            {
                Some(format!("console.{}: {}", params["type"], params["args"]))
            }
            Some("Runtime.exceptionThrown") => Some(format!(
                "script error: {}",
                params["exceptionDetails"]["exception"]["description"]
            )),
            Some("Log.entryAdded") if params["entry"]["level"] == "error" => Some(format!(
                "console: {} {}",
                params["entry"]["text"], params["entry"]["url"]
            )),
            Some("Network.responseReceived")
                if params["response"]["status"].as_u64().unwrap_or(0) >= 400 =>
            {
                Some(format!(
                    "answered {}: {}",
                    params["response"]["status"], params["response"]["url"]
                ))
            }
            // A request the page itself gave up on (a navigation away) is
            // not a failure.
            Some("Network.loadingFailed") if params["canceled"] != true => Some(format!(
                "request failed: {} {}",
                params["errorText"], params["requestId"]
            )),
            _ => None,
        };
        if let Some(problem) = problem {
            self.problems.push(problem);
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
            if head[0] & 0x0f <= 1 {
                message.extend(payload);
                if head[0] & 0x80 != 0 {
                    return message;
                }
            }
        }
    }

    /// Goes to `url`, and returns once the page that was there is gone: what
    /// is asked next is answered by the new one, not by the one before it.
    fn open(&mut self, url: &str) {
        self.eval_unless_it_left("window.wasHere = true");
        self.call("Page.navigate", serde_json::json!({"url": url}));
        // What is a file, or a place on the same page, leaves the page there.
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(3) {
            let new = self.eval_unless_it_left("!!document.documentElement && !window.wasHere");
            if new == Some(serde_json::Value::Bool(true)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The value of a script run on the page.
    fn eval(&mut self, expression: &str) -> serde_json::Value {
        self.eval_unless_it_left(expression)
            .unwrap_or_else(|| panic!("the page was left during {expression}"))
    }

    /// The same, or nothing when the page was left before it answered.
    fn eval_unless_it_left(&mut self, expression: &str) -> Option<serde_json::Value> {
        let answer = self.answer(
            "Runtime.evaluate",
            &serde_json::json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
            }),
        );
        let error = &answer["error"];
        if error["message"] == "Inspected target navigated or closed" {
            return None;
        }
        assert!(error.is_null(), "{expression}: {answer}");
        let result = &answer["result"];
        assert!(
            result["exceptionDetails"].is_null(),
            "{expression}: {}",
            result["exceptionDetails"]
        );
        Some(result["result"]["value"].clone())
    }

    /// Waits until `condition`, a script, is true on the page.
    #[track_caller]
    fn wait_for(&mut self, what: &str, condition: &str) {
        let started = Instant::now();
        loop {
            // A page on its way to the next one is asked again there, and for
            // a moment the next one is a document with nothing in it.
            let asked =
                self.eval_unless_it_left(&format!("!!(document.documentElement && ({condition}))"));
            if asked == Some(serde_json::Value::Bool(true)) {
                return;
            }
            if started.elapsed() >= PATIENCE {
                let there = self.eval_unless_it_left(
                    "location.href + ' | ' + document.readyState + ' | ' \
                     + (document.querySelector('h1')?.textContent || 'no title') + ' | windows: ' \
                     + [...document.querySelectorAll('#wins>*')].map(w => w.innerText.slice(0, 80)).join(' / ') \
                     + ' | focus: ' + (document.activeElement?.outerHTML || '').slice(0, 160)",
                );
                panic!("the page never showed {what} ({condition}): {there:?}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Returns once the server takes `more` actions of whoever is signed in:
    /// now, or when the minute it counts them in is over. The walks of one
    /// person after another ask for more than it takes when the computer is
    /// fast enough.
    fn room_for(&mut self, more: usize) {
        // What was asked for since the last answer is read first.
        self.eval_unless_it_left("1");
        if let Some((first, count)) = self.acted {
            if count + more > ACTIONS {
                // The server heard of the first a little later than this did.
                let over = MINUTE + Duration::from_secs(1);
                std::thread::sleep(over.saturating_sub(first.elapsed()));
                self.acted = None;
            }
        }
    }

    /// Leaves for a page of no server: one whose server goes first would ask
    /// it in vain.
    fn leave(&mut self) {
        self.open("about:blank");
        self.wait_for("a blank page", "location.href === 'about:blank'");
    }

    /// Ends every session of this browser, once the page that has one is left:
    /// a page asks its server every few seconds, and would be refused.
    fn forget(&mut self) {
        self.leave();
        self.call("Network.clearBrowserCookies", serde_json::json!({}));
    }

    /// Clicks the element `selector` finds, as a person would.
    fn click(&mut self, what: &str, selector: &str) {
        let selector = serde_json::to_string(selector).expect("a string");
        self.wait_for(what, &format!("document.querySelector({selector})"));
        self.eval(&format!(
            "(() => {{ const el = document.querySelector({selector}); el.scrollIntoView({{block: 'nearest', inline: 'nearest'}}); el.click(); }})()"
        ));
    }

    /// Moves the mouse over the element `selector` finds.
    fn hover(&mut self, what: &str, selector: &str) {
        let selector = serde_json::to_string(selector).expect("a string");
        self.wait_for(what, &format!("document.querySelector({selector})"));
        let at = self.eval(&format!(
            "(() => {{ const r = document.querySelector({selector}).getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }})()"
        ));
        self.call(
            "Input.dispatchMouseEvent",
            serde_json::json!({"type": "mouseMoved", "x": at[0], "y": at[1]}),
        );
    }

    /// Presses one key.
    fn key(&mut self, key: &str, code: u32, modifiers: u32) {
        for kind in ["rawKeyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                serde_json::json!({
                    "type": kind, "key": key,
                    "windowsVirtualKeyCode": code, "modifiers": modifiers,
                }),
            );
        }
    }

    /// Presses Enter in a field, which sends its form.
    fn enter(&mut self) {
        for (kind, text) in [("keyDown", "\r"), ("keyUp", "")] {
            self.call(
                "Input.dispatchKeyEvent",
                serde_json::json!({
                    "type": kind, "key": "Enter", "code": "Enter", "text": text,
                    "windowsVirtualKeyCode": 13,
                }),
            );
        }
    }

    /// Touches the screen once, at this point.
    fn tap(&mut self, x: f64, y: f64) {
        for (kind, points) in [
            ("touchStart", serde_json::json!([{ "x": x, "y": y }])),
            ("touchEnd", serde_json::json!([])),
        ] {
            self.call(
                "Input.dispatchTouchEvent",
                serde_json::json!({ "type": kind, "touchPoints": points }),
            );
        }
    }

    /// Slides a finger from one point to another, and lifts it unless it
    /// `stays` there.
    fn slide(&mut self, from: (f64, f64), to: (f64, f64), stays: bool) {
        let touch = |browser: &mut Browser, kind: &str, points: serde_json::Value| {
            browser.call(
                "Input.dispatchTouchEvent",
                serde_json::json!({ "type": kind, "touchPoints": points }),
            );
        };
        touch(
            self,
            "touchStart",
            serde_json::json!([{ "x": from.0, "y": from.1 }]),
        );
        for step in 1..=4 {
            let along = |a: f64, b: f64| a + (b - a) * f64::from(step) / 4.0;
            let (x, y) = (along(from.0, to.0), along(from.1, to.1));
            touch(self, "touchMove", serde_json::json!([{ "x": x, "y": y }]));
        }
        if !stays {
            touch(self, "touchEnd", serde_json::json!([]));
        }
    }

    /// Answers what the page asks of these addresses with [`Browser::held`],
    /// or lets everything through again.
    fn hold(&mut self, patterns: &[&str]) {
        self.call("Fetch.disable", serde_json::json!({}));
        if patterns.is_empty() {
            return;
        }
        let patterns: Vec<_> = patterns
            .iter()
            .map(|pattern| serde_json::json!({ "urlPattern": pattern }))
            .collect();
        self.call("Fetch.enable", serde_json::json!({ "patterns": patterns }));
    }

    fn type_text(&mut self, text: &str) {
        self.call("Input.insertText", serde_json::json!({"text": text}));
    }

    /// The page's size, touch and colour scheme.
    fn emulate(&mut self, width: u32, height: u32, phone: bool, dark: bool) {
        self.call(
            "Emulation.setDeviceMetricsOverride",
            serde_json::json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": phone}),
        );
        self.call(
            "Emulation.setTouchEmulationEnabled",
            serde_json::json!({"enabled": phone}),
        );
        self.call(
            "Emulation.setEmulatedMedia",
            serde_json::json!({"features": [{"name": "prefers-color-scheme", "value": if dark { "dark" } else { "light" }}]}),
        );
    }

    /// The language the browser asks pages in. A header added to its
    /// requests is lost where one page leads on to another.
    fn speak(&mut self, language: &str) {
        let agent = self.eval("navigator.userAgent");
        self.call(
            "Emulation.setUserAgentOverride",
            serde_json::json!({"userAgent": agent, "acceptLanguage": language}),
        );
    }

    /// Keeps a picture of the page, when `PAAPEOS_SHELL_SHOTS` names
    /// where.
    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("PAAPEOS_SHELL_SHOTS") else {
            return;
        };
        // What was just opened finishes moving first.
        std::thread::sleep(Duration::from_millis(400));
        let picture = self.call(
            "Page.captureScreenshot",
            serde_json::json!({"format": "png"}),
        );
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(picture["data"].as_str().expect("a picture"))
            .expect("base64");
        let dir = Path::new(&dir);
        std::fs::create_dir_all(dir).expect("the directory of the pictures");
        std::fs::write(dir.join(format!("{name}.png")), bytes).expect("the picture is kept");
    }

    /// Forgets what went wrong on purpose since the last look: every
    /// problem must be the one that was caused, named by `cause`.
    fn only_this_went_wrong(&mut self, step: &str, cause: &str) {
        self.eval("1");
        let problems = std::mem::take(&mut self.problems);
        assert!(!problems.is_empty(), "{step}: nothing failed");
        let others: Vec<_> = problems.iter().filter(|p| !p.contains(cause)).collect();
        assert!(others.is_empty(), "{step}: {others:?}");
    }

    /// Cuts the page from the network, or gives it back.
    fn offline(&mut self, offline: bool) {
        self.call(
            "Network.emulateNetworkConditions",
            serde_json::json!({"offline": offline, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1}),
        );
    }

    /// Fails with everything that went wrong since the last look.
    fn nothing_went_wrong(&mut self, step: &str) {
        // Events that came after the last answer are read too.
        self.eval("1");
        let problems = std::mem::take(&mut self.problems);
        assert!(problems.is_empty(), "{step}:\n  {}", problems.join("\n  "));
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

/// The body of a plain `GET` to the browser's debugging port.
fn get(port: u16, path: &str) -> Option<String> {
    String::from_utf8(fetch(port, path)?.1).ok()
}

type Headers = Vec<(String, String)>;

/// The headers and the body that answer a plain `GET` to `port`.
fn fetch(port: u16, path: &str) -> Option<(Headers, Vec<u8>)> {
    asked_of(port, path, None)
}

/// The same, or what answers a `POST` of `form`.
fn asked_of(port: u16, path: &str, form: Option<&str>) -> Option<(Headers, Vec<u8>)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    let (method, form) = form.map_or(("GET", ""), |form| ("POST", form));
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    )
    .ok()?;
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? <= 2 {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok()?;
            }
            headers.push((name.to_owned(), value.trim().to_owned()));
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((headers, body))
}

/// The path of an address, without what comes after it.
fn url_path(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = after.find('/').map_or("", |at| &after[at..]);
    path.split(['?', '#']).next().unwrap_or(path)
}

/// Waits for the home screen and its script: the page is drawn by the
/// server, and the script that makes it work fills in the clock. A walk begins
/// here, with room for the actions it asks for.
fn home(browser: &mut Browser) {
    browser.room_for(WALK);
    browser.wait_for(
        "the home screen and its script",
        "document.readyState === 'complete' && document.querySelector('#dock .di') && document.querySelector('#clock').textContent !== ''",
    );
}

/// Forgets the windows a reload would bring back, as a fresh visit does:
/// closes what is open and removes what this browser kept for the session.
fn clear_windows(browser: &mut Browser) {
    browser.eval(
        "(() => { const S = window.paapeosShell; \
         if (S && S.window) for (const w of [...S.window.W.values()]) { try { S.window.closeWin(w, true); } catch (e) { } } \
         try { for (let i = localStorage.length - 1; i >= 0; i--) { const k = localStorage.key(i); \
           if (k === 'paapeos.shell.windows' || (k && k.startsWith('paapeos.shell.windows.'))) localStorage.removeItem(k); } } catch (e) { } })()",
    );
}

/// Gives whoever is signed in a home of their own hand: every group, in an
/// order the server does not give, six to a page. The home shows the groups a
/// person made something of, and nobody else's.
fn arrange_by_hand(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    let kept = browser.eval(
        "(ids => paapeosShell.savePrefs(prefs => { const pages = []; while (ids.length) pages.push(ids.splice(0, 6)); prefs.arrangement = { pages }; }))\
         ([...document.querySelectorAll('template[id^=group-]')].map(t => t.id.slice(6)).reverse())",
    );
    assert_eq!(kept, true, "the home arranged by hand is kept");
}

/// One walk through the shell at one size and colour scheme.
fn walk(browser: &mut Browser, base: &str, size: &str, phone: bool) {
    let shot = |browser: &mut Browser, step: &str| browser.shot(&format!("{size}-{step}"));
    arrange_by_hand(browser, base);
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    // A browser's session installs the shell's worker (ADR 5).
    eventually("the service worker", || {
        let found =
            browser.eval("navigator.serviceWorker.getRegistration('/').then(found => !!found)");
        (found == true).then_some(())
    });
    browser.nothing_went_wrong(&format!("{size}: home"));
    shot(browser, "1-home");

    // Every icon of the dock is in sight: none runs off the screen.
    let cut = browser.eval(
        "[...document.querySelectorAll('#dock .di')].filter(d => getComputedStyle(d).display !== 'none')\
         .filter(d => { const r = d.getBoundingClientRect(); return r.left < 0 || r.right > innerWidth; }).length",
    );
    assert_eq!(cut, 0, "{size}: dock icons cut at the screen's edge");

    // The groups a person arranged are on the home at every size, each with
    // its name.
    let groups = browser.eval(
        "[...document.querySelectorAll('#pages [data-group]')].filter(g => g.offsetParent !== null && g.querySelector('.nm').textContent.trim()).length",
    );
    assert!(
        groups.as_u64().unwrap_or(0) > 0,
        "{size}: the home screen shows no group"
    );
    // The dock holds the places of every day, what is pinned and what is
    // open, not every group; each of its icons has a name, and on a desktop a
    // tooltip says it.
    let unnamed = browser.eval(
        "[...document.querySelectorAll('#dock .di')].filter(d => !(d.getAttribute('aria-label') || '').trim()).length",
    );
    assert_eq!(unnamed, 0, "{size}: a dock icon has no name");
    let named_visibly = browser.eval(
        "[...document.querySelectorAll('#dock .di')].filter(d => getComputedStyle(d).display !== 'none').every(d => { \
           const label = (d.getAttribute('aria-label') || '').trim(); \
           return [...d.querySelectorAll('.nm,.tip')].some(n => { const s = getComputedStyle(n), r = n.getBoundingClientRect(), text = n.textContent.trim(); \
             return s.display !== 'none' && s.visibility !== 'hidden' && r.width > 0 && r.height > 0 && text !== '' && label.includes(text); }); })",
    );
    if phone {
        assert_eq!(
            named_visibly, true,
            "{size}: a dock icon has no visible name"
        );
    }
    let rail = browser.eval("document.querySelectorAll('#dock [data-group]').length");
    assert_eq!(rail, 0, "{size}: the dock repeats the groups");
    let small_bar = browser.eval(
        "[...document.querySelectorAll('#bar .bb, #b-bell')].filter(b => b.offsetParent !== null && getComputedStyle(b).visibility !== 'hidden') \
           .filter(b => { const r = b.getBoundingClientRect(); return r.width < 43.5 || r.height < 43.5; }).length",
    );
    assert_eq!(
        small_bar, 0,
        "{size}: a control of the bar is smaller than 44 px"
    );
    if !phone {
        browser.hover("All apps in the dock", "#dock [data-sys='launcher']");
        browser.wait_for(
            "the dock's tooltip",
            "(document.querySelector('body > .tip') || {}).textContent === document.querySelector('#dock [data-sys=\"launcher\"]').getAttribute('aria-label')",
        );
        shot(browser, "1-dock-tooltip");
        if browser.eval("!!document.querySelector('#dock .di[data-key]')") == true {
            browser.hover("a dock icon", "#dock .di[data-key]");
            browser.wait_for(
                "the tooltip of a dock icon",
                "(() => { const d = document.querySelector('#dock .di[data-key]'), t = (document.querySelector('body > .tip') || {}).textContent || ''; return t !== '' && d.getAttribute('aria-label').includes(t); })()",
            );
        }
        browser.hover("the wallpaper", "#bar");
    }

    // The keyboard reaches the bar first, and every stop has a name.
    browser.key("Tab", 9, 0);
    let named = browser.eval(
        "(() => { const a = document.activeElement; return !!a && a !== document.body && !!(a.getAttribute('aria-label') || a.textContent.trim()); })()",
    );
    assert_eq!(named, true, "{size}: the first Tab stop has no name");

    // A group: one icon, its apps in a panel; one of one app opens the app.
    browser.click(
        "a group",
        "#pages [data-group='media'][aria-haspopup='dialog']",
    );
    browser.wait_for(
        "the group's apps",
        "document.querySelector('#layers .pop .gi')",
    );
    shot(browser, "2-group");
    browser.nothing_went_wrong(&format!("{size}: a group"));

    // A module's window, drawn from the API, with its back or close.
    browser.click(
        "a module's app",
        "#layers .pop .gi[data-open^='module:'], #layers .pop .gi[data-open^='section:']",
    );
    browser.wait_for(
        "the module's screen",
        "document.querySelector('#wins .wb .scr')",
    );
    let back = browser.eval(
        "[...document.querySelectorAll('#wins .wc')].some(b => !b.hidden && b.offsetParent !== null)",
    );
    assert_eq!(back, true, "{size}: the window has no way out");
    browser.wait_for("the window at rest", AT_REST);
    let small_win = browser.eval(
        "[...document.querySelectorAll('#wins .wc, #wins .bk, #wins .cab .bk')].filter(b => b.offsetParent !== null && getComputedStyle(b).visibility !== 'hidden') \
           .filter(b => { const r = b.getBoundingClientRect(); return r.width < 43.5 || r.height < 43.5; }).length",
    );
    assert_eq!(
        small_win, 0,
        "{size}: a control of the window is smaller than 44 px"
    );
    shot(browser, "3-window");
    browser.nothing_went_wrong(&format!("{size}: a module's window"));

    // Search: Ctrl K on a desktop, the dock's magnifier on a phone.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    if phone {
        browser.click("search", "#dock [data-sys='search']");
    } else {
        browser.key("k", 75, 2);
    }
    browser.wait_for("the search field", "document.querySelector('#search-res')");
    browser.type_text("med");
    browser.wait_for(
        "what search found",
        "document.querySelectorAll('#search-res .r').length > 0",
    );
    shot(browser, "4-search");
    browser.key("Enter", 13, 0);
    browser.wait_for(
        "what search opened",
        "document.querySelector('#wins .wb .scr')",
    );
    browser.nothing_went_wrong(&format!("{size}: search"));

    // Settings: one name in the window's bar, the menu beside every section on
    // a computer, and on a phone a list of the sections in groups, each a page
    // with a way back to the list.
    clear_windows(browser);
    browser.open(&format!("{base}/shell?settings#settings"));
    let active =
        |part: &str| format!("document.querySelector('#wins .cfg .pane > [data-pane=\"{part}\"]')");
    let list = "document.querySelector('#wins .cfg[data-view=\"list\"] .side') && getComputedStyle(document.querySelector('#wins .cfg .pane')).display === 'none'";
    if phone {
        browser.wait_for("the list of Settings", list);
        assert_eq!(
            browser.eval(
                "(() => { const side = document.querySelector('#wins .cfg .side'), bs = [...side.querySelectorAll('.sb')]; \
                 return [bs.length, bs.every(b => b.querySelector('.ic') && b.textContent.trim()), \
                   new Set(bs.map(b => Math.round(b.getBoundingClientRect().left))).size === 1, \
                   bs.every(b => b.getBoundingClientRect().right <= innerWidth), side.scrollWidth <= side.clientWidth + 1, \
                   [...side.querySelectorAll('.sdh')].map(h => h.textContent)]; })()"
            ),
            serde_json::json!([
                15,
                true,
                true,
                true,
                true,
                ["Personal", "System", "Network and access"]
            ]),
            "{size}: the sections of Settings in groups"
        );
    } else {
        browser.wait_for("Settings", &active("appearance"));
        assert_eq!(
            browser.eval(
                "getComputedStyle(document.querySelector('#wins .cfg .side')).display !== 'none' && document.querySelectorAll('#wins .cfg .side .sb').length === 15"
            ),
            true,
            "{size}: the menu of Settings beside Appearance"
        );
    }
    assert_eq!(
        browser.eval("document.querySelector('#wins .on .tb .tt').textContent"),
        "Settings",
        "{size}: the name of the window of Settings"
    );
    shot(browser, "5-settings");
    for part in ["home", "about", "appearance"] {
        browser.click(
            "a part of Settings",
            &format!("#wins .sb[data-cat='{part}']"),
        );
        browser.wait_for("the part", &active(part));
        if phone {
            let page = browser.eval(
                "(() => { const c = document.querySelector('#wins .cfg'); return [c.dataset.view, getComputedStyle(c.querySelector('.side')).display === 'none', getComputedStyle(document.querySelector('#wins .pe .bk')).display !== 'none']; })()",
            );
            assert_eq!(
                page,
                serde_json::json!(["page", true, true]),
                "{size}: {part} as a page"
            );
            browser.click("back to the list of Settings", "#wins .pe .bk");
            browser.wait_for("the list of Settings again", list);
        } else {
            assert_eq!(
                browser.eval(
                    "getComputedStyle(document.querySelector('#wins .cfg .side')).display !== 'none'"
                ),
                true,
                "{size}: the menu stays beside {part}"
            );
        }
    }
    if phone {
        browser.click("Appearance", "#wins .sb[data-cat='appearance']");
        browser.wait_for("Appearance", &active("appearance"));
    }
    for theme in ["dark", "auto"] {
        browser.click("a theme", &format!("#wins .tm[data-theme='{theme}']"));
        browser.wait_for(
            "the theme kept",
            &format!("document.querySelector('#wins .tm[data-theme=\"{theme}\"][aria-pressed=\"true\"]')"),
        );
    }
    // Colour, wallpaper and transparency start from the theme, and the person can return to it.
    for (choice, theme, name) in [
        (
            "#wins [data-accent]:not([data-accent='theme'])",
            "#wins [data-accent='theme']",
            "color",
        ),
        (
            "#wins [data-wall]:not([data-wall='theme'])",
            "#wins [data-wall='theme']",
            "wallpaper",
        ),
        (
            "#wins [data-tr]:not([data-tr='theme'])",
            "#wins [data-tr='theme']",
            "transparency",
        ),
    ] {
        let pressed = |selector: &str, on: bool| {
            format!(
                "document.querySelector({:?}).getAttribute('aria-pressed') === '{}'",
                selector, on
            )
        };
        browser.wait_for(&format!("{name} from the theme"), &pressed(theme, true));
        browser.click(&format!("a {name} choice"), choice);
        browser.wait_for(&format!("the {name} choice"), &pressed(choice, true));
        browser.wait_for(&format!("{name} off the theme"), &pressed(theme, false));
        browser.click("the theme's own choice", theme);
        browser.wait_for(&format!("{name} back on the theme"), &pressed(theme, true));
    }
    browser.nothing_went_wrong(&format!("{size}: Settings"));

    // Every part of the server's settings, each drawn in Settings' window.
    let parts = browser
        .eval("[...document.querySelectorAll('#wins .sb[data-place]')].map(b => b.dataset.place)");
    let parts: Vec<String> = serde_json::from_value(parts).expect("the parts");
    assert!(
        !parts.is_empty(),
        "{size}: the operator sees no part of the server's settings"
    );
    for part in &parts {
        // An address that differs from the last one, or the browser only
        // moves to its fragment and draws nothing again.
        clear_windows(browser);
        browser.open(&format!("{base}/shell?settings={part}#settings"));
        if phone {
            browser.wait_for("the list of Settings", list);
        }
        browser.click(
            "a part of the server's settings",
            &format!("#wins .sb[data-place='{part}']"),
        );
        browser.wait_for(
            &format!("the server's settings: {part}"),
            "document.querySelector('#wins .cfg .pane .scr')",
        );
        assert_eq!(
            browser.eval("document.querySelector('#wins .on .tb .tt').textContent"),
            "Settings",
            "{size}: Settings > {part} keeps its name"
        );
        // The section title is there once, not repeated as a block heading.
        assert_eq!(
            browser.eval(
                "(() => { const scr = document.querySelector('#wins .cfg .pane .scr'); \
                 const h = scr.querySelector(':scope>.h1'), hero = scr.querySelector('.hero .eb'); \
                 const title = h ? h.textContent : hero ? hero.textContent : ''; \
                 return [[...scr.querySelectorAll(':scope>.h1')].length <= 1, \
                   [...scr.querySelectorAll('.bh')].every(b => b.textContent !== title)]; })()"
            ),
            serde_json::json!([true, true]),
            "{size}: the title of {part} once"
        );
        if phone {
            let page = browser.eval(
                "(() => { const c = document.querySelector('#wins .cfg'); const pane = c.querySelector('.pane'); \
                 const h = pane.querySelector('.scr>.h1, .scr .hero .eb') || pane.querySelector('.h1, .cab .h'); \
                 const r = h ? h.getBoundingClientRect() : null; \
                 return [c.dataset.view, getComputedStyle(c.querySelector('.side')).display === 'none', \
                   !!r && r.left >= 0 && r.right <= innerWidth && h.scrollWidth <= h.clientWidth + 1, \
                   getComputedStyle(document.querySelector('#wins .pe .bk')).display !== 'none']; })()"
            );
            assert_eq!(
                page,
                serde_json::json!(["page", true, true, true]),
                "{size}: Settings > {part} on a phone"
            );
            // The name of a row is read in words, not a letter a line.
            assert_eq!(
                browser.eval(
                    "[...document.querySelectorAll('#wins .cfg .pane tbody th')] \
                     .filter(t => { const r = document.createRange(); r.selectNodeContents(t); \
                       const lines = new Set([...r.getClientRects()].filter(b => b.width).map(b => Math.round(b.top))).size; \
                       return lines > 3 && t.textContent.length < lines * 3; }) \
                     .map(t => t.textContent)"
                ),
                serde_json::json!([]),
                "{size}: the names of the rows of {part}"
            );
        } else {
            let marked = format!(
                "(() => {{ const c = document.querySelector('#wins .cfg'); \
                 return [c.dataset.view, getComputedStyle(c.querySelector('.side')).display !== 'none', \
                   c.querySelectorAll('.side .sb').length, \
                   c.querySelector(`.sb[data-place='{part}'][aria-current='true']`) !== null]; }})()"
            );
            assert_eq!(
                browser.eval(&marked),
                serde_json::json!(["page", true, 15, true]),
                "{size}: the menu of Settings beside {part}"
            );
            assert_eq!(
                browser.eval(
                    "(() => { const mark = document.querySelector('#wins .on .tb').firstElementChild.getBoundingClientRect(); \
                     const side = document.querySelector('#wins .cfg .side'), room = side.getBoundingClientRect(); \
                     const first = side.querySelector('.sdh').getBoundingClientRect(), on = side.querySelector('[aria-current=true]').getBoundingClientRect(); \
                     const inside = getComputedStyle(side).overflowY === 'auto'; \
                     const top = inside ? Math.max(room.top, first.top) : first.top; \
                     return [top >= mark.bottom || first.left >= mark.right, on.top >= room.top - 1 && on.bottom <= room.bottom + 1, \
                       room.bottom <= document.querySelector('#wins .on').getBoundingClientRect().bottom, \
                       document.querySelector('#wins .on .wb').scrollTop]; })()"
                ),
                serde_json::json!([true, true, true, 0]),
                "{size}: the menu of Settings beside {part}: under the mark of the window, \
                 with the chosen part in sight, inside the window, and the part from its title"
            );
        }
        shot(browser, &format!("6-settings-{part}"));
        browser.nothing_went_wrong(&format!("{size}: Settings > {part}"));
        if phone {
            // Back returns to the list, not out of Settings.
            browser.click("back to the list of Settings", "#wins .pe .bk");
            browser.wait_for("the list of Settings", list);
        }
    }

    // The window of every module and every section All apps lists, each
    // drawn from the API without an error.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    let apps = browser.eval(
        "(() => { const q = '[data-open^=\"module:\"], [data-open^=\"section:\"], [data-open^=\"place:\"], [data-open^=\"network:\"]'; \
         const all = [...document.querySelectorAll(q), ...[...document.querySelectorAll('template')].flatMap(t => [...t.content.querySelectorAll(q)])]; \
         return [...new Set(all.map(a => a.dataset.open))]; })()",
    );
    let apps: Vec<String> = serde_json::from_value(apps).expect("the apps");
    for wanted in [
        "module:security",
        "module:network",
        "module:infra",
        "section:projects",
        "section:files",
        "section:updates",
        "network:map",
    ] {
        assert!(
            apps.iter().any(|app| app == wanted),
            "{size}: {wanted} is not among the apps: {apps:?}"
        );
    }
    for app in &apps {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        let open = serde_json::to_string(app).expect("a string");
        browser.eval(&format!(
            "window.paapeosShell.open({open}, document.querySelector('[data-open=' + JSON.stringify({open}) + ']'))"
        ));
        browser.wait_for(
            &format!("the window of {app}"),
            // The files draw themselves (ADR 93).
            "document.querySelector('#wins .wb .scr, #wins .fxw .fx-scroll [data-id]')",
        );
        shot(browser, &format!("8-{}", app.replace(':', "-")));
        browser.nothing_went_wrong(&format!("{size}: {app}"));
    }

    // The network is one window: from the machines to the map by its tabs, and
    // each of the four from before opens the tab it is.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    for (module, tab) in [
        ("infra", 1),
        ("network", 2),
        ("networking", 3),
        ("monitoring", 4),
    ] {
        browser.eval(&format!(
            "window.paapeosShell.open('module:{module}', null, null)"
        ));
        browser.wait_for(
            &format!("the tab of {module}"),
            &format!("[...document.querySelectorAll('#wins .netw .pbar button')].findIndex(b => b.getAttribute('aria-current') === 'page') === {tab}"),
        );
        assert_eq!(
            browser.eval("document.querySelectorAll('#wins>*').length"),
            1,
            "{size}: {module} opened a window of its own"
        );
        // A window opens from nine tenths of its size: measured when it stands.
        browser.wait_for("the window at rest", AT_REST);
        let small_tab = browser.eval(
            "[...document.querySelectorAll('#wins .netw .pbar button')].filter(b => b.offsetParent !== null) \
               .filter(b => { const r = b.getBoundingClientRect(); return r.width < 43.5 || r.height < 43.5; }).length",
        );
        assert_eq!(
            small_tab, 0,
            "{size}: a tab of the network is smaller than 44 px"
        );
    }
    browser.click("the map", "#wins .netw .pbar button:first-child");
    browser.wait_for(
        "the machines on the map",
        "document.querySelectorAll('#wins .fr .k-map .alvos [data-open^=\"machine:\"]').length > 1",
    );
    shot(browser, "10-map");
    // A machine opens its own screen over it, and back is the map.
    browser.eval("document.querySelector('#wins .k-map .alvos [data-open^=\"machine:\"]').dispatchEvent(new MouseEvent('click', { bubbles: true }))");
    browser.wait_for(
        "a machine of the map",
        "document.querySelector('#wins .fr .fig:not(.k-map)') && !document.querySelector('#wins .fr .cab .pbar')",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the map again",
        "document.querySelector('#wins .fr .k-map')",
    );
    browser.nothing_went_wrong(&format!("{size}: the network"));

    // One repository of packages has a figure of its own, and not the one of
    // the place it was opened from (ADR 91). The server reads them by itself.
    browser.eval(
        "(() => { const ask = () => fetch('/api/v1/packages', { credentials: 'same-origin' }).then(r => r.json()).then(all => { window.packagesRead = all.repositories.every(one => one.read); if (!window.packagesRead) setTimeout(ask, 250); }); ask(); })()",
    );
    browser.wait_for("every repository read", "window.packagesRead === true");
    browser.eval("paapeosShell.open('section:packages', null, null)");
    browser.wait_for(
        "the packages",
        "document.querySelector('#wins .fr .k-load svg [data-open], #wins .fr .k-load svg text')",
    );
    shot(browser, "10-packages");
    browser.eval(
        "paapeosShell.window.openPlace({ kind: 'packages', repository: 'cloud-images' }, [...paapeosShell.window.W.values()].pop())",
    );
    browser.wait_for(
        "the figure of one repository",
        "(all => all.includes('reader') && !all.includes('photos'))([...document.querySelectorAll('#wins .fr .k-load svg text')].map(t => t.textContent.trim()))",
    );
    shot(browser, "10-packages-one");
    // The lines of a device are of one system at a time, each with its button.
    browser.eval(
        "paapeosShell.window.openPlace({ kind: 'package_ways', repository: 'git' }, [...paapeosShell.window.W.values()].pop())",
    );
    browser.wait_for(
        "the lines of the first system",
        "(all => all.length > 0 && all.every(line => !line.includes('podman')))([...document.querySelectorAll('#wins .guide pre')].map(line => line.textContent))",
    );
    browser.eval(
        "[...document.querySelectorAll('#wins .guide nav button')].find(one => one.textContent.startsWith('Debian')).click()",
    );
    browser.wait_for(
        "the lines of APT",
        "(all => all.some(line => line.startsWith('deb ')) && document.querySelectorAll('#wins .guide li button').length === all.length)([...document.querySelectorAll('#wins .guide pre')].map(line => line.textContent))",
    );
    shot(browser, "10-packages-lines");
    browser.nothing_went_wrong(&format!("{size}: the packages"));

    // All apps: few groups by what a person does, each place once, and one way
    // to the tools. Of the programs of the registry only those a person goes
    // to stand there, beside the media, and the search finds every other.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.click("All apps", "#dock [data-sys='launcher']");
    browser.wait_for("All apps", "document.querySelector('#layers .lpw .gi')");
    let clipped = browser.eval(
        "[...document.querySelectorAll('#layers .lpw .gi .nm')].filter(n => { const s = getComputedStyle(n); \
           return s.textOverflow === 'ellipsis' || n.scrollWidth > n.clientWidth + 1 || n.scrollHeight > n.clientHeight + 1; }).length",
    );
    assert_eq!(clipped, 0, "{size}: a name is cut in the menu");
    let long_names = browser.eval(
        "(() => { const ns = [...document.querySelectorAll('#layers .lpw .gi .nm')]; if (ns.length < 2) return false; \
           const was = ns.map(n => n.textContent); ns[0].textContent = 'Sonarr (animes)'; ns[1].textContent = 'Armazenamento'; \
           const ok = ns.slice(0, 2).every(n => n.scrollWidth <= n.clientWidth + 1 && !getComputedStyle(n).textOverflow.includes('ellipsis') && !getComputedStyle(n).overflow.includes('hidden')); \
           was.forEach((t, i) => { ns[i].textContent = t; }); return ok; })()",
    );
    assert_eq!(
        long_names, true,
        "{size}: a long name does not fit in the menu"
    );
    shot(browser, "11-all-apps");
    let shelves = browser.eval(
        "Object.fromEntries([...document.querySelectorAll('#layers .lpw .shelf')].map(s => [s.dataset.area, [...s.querySelectorAll('.gi[data-key]')].map(a => a.dataset.key)]))",
    );
    let shelves: std::collections::BTreeMap<String, Vec<String>> =
        serde_json::from_value(shelves).expect("the groups");
    assert!((3..=6).contains(&shelves.len()), "{size}: {shelves:?}");
    for (group, key) in [
        ("media", "m:media"),
        ("files", "s:files"),
        ("network", "sys:network"),
        ("system", "sys:services"),
        ("system", "sys:settings"),
    ] {
        assert!(
            shelves
                .get(group)
                .is_some_and(|keys| keys.iter().any(|one| one == key)),
            "{size}: {key} is not in its group: {shelves:?}"
        );
    }
    let all: Vec<&String> = shelves.values().flatten().collect();
    let once: std::collections::BTreeSet<&String> = all.iter().copied().collect();
    assert_eq!(all.len(), once.len(), "{size}: a place twice: {shelves:?}");
    // A program stands there only by what it does for a person, and says it.
    let programs = browser.eval(
        "[...document.querySelectorAll('#layers .lpw .shelf .gi:is([data-key^=\"svc:\"], [data-key^=\"web:\"])')].filter(a => !(a.closest('[data-area=media]') && a.querySelector('.does')?.textContent.trim())).map(a => a.dataset.key).join()",
    );
    assert_eq!(
        programs, "",
        "{size}: a program among the places: {shelves:?}"
    );
    // And none is in the folder as well.
    let twice = browser.eval(
        "[...document.querySelectorAll('#layers .lpw .folder .gi[data-key]')].map(a => a.dataset.key).filter(key => document.querySelector(`#layers .lpw .shelf .gi[data-key=\"${key}\"]`)).join()",
    );
    assert_eq!(twice, "", "{size}: in the menu and in the folder");
    browser.click("the tools", "#layers .lpw .tools");
    browser.wait_for(
        "the folder of the tools",
        "[...document.querySelectorAll('#layers .lpw .folder .gi')].filter(one => one.offsetParent).length > 10",
    );
    browser.click("all of the tools", "#layers .lpw .folder .lnk");
    browser.wait_for(
        "the window of the tools",
        "document.querySelectorAll('#wins .sv').length > 10",
    );
    // One that is used every day goes to the dock by its menu, and out of it.
    let docked = "document.querySelector('#dock .di.mv[data-key^=\"svc:\"]')";
    for (from, word, then) in [
        ("#wins .sv[data-key^='svc:']", "pin", docked.to_string()),
        (
            "#dock .di.mv[data-key^='svc:']",
            "unpin",
            format!("!{docked}"),
        ),
    ] {
        browser.eval(&format!(
            "document.querySelector(\"{from}\").dispatchEvent(new MouseEvent('contextmenu', {{ bubbles: true, cancelable: true }}))"
        ));
        browser.eval(&format!(
            "[...document.querySelectorAll('#layers .cm [role=menuitem]')].find(b => b.textContent === JSON.parse(document.getElementById('shell-data').textContent).texts.{word}).click()"
        ));
        browser.wait_for(&format!("a tool after {word}"), &then);
    }
    browser.nothing_went_wrong(&format!("{size}: All apps"));

    // Health, then notifications: each a layer of the bar.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    // The ring says it round the moon, and the bar anywhere else.
    browser.eval(
        "document.querySelector(document.querySelector('#os').hasAttribute('data-moon') ? '#ring .hit' : '#b-health').dispatchEvent(new MouseEvent('click', { bubbles: true }))",
    );
    browser.wait_for(
        "the state in sentences",
        "document.querySelector('#layers .hb :is(.hl, .none)')",
    );
    shot(browser, "12-health");
    browser.nothing_went_wrong(&format!("{size}: health"));
    browser.key("Escape", 27, 0);
    browser.click("notifications", "#b-bell");
    browser.wait_for(
        "the notifications",
        "document.querySelector('#layers .nl .n') || [...document.querySelectorAll('#layers .nl .none')].some(p => p.textContent !== DATA_LOADING)"
            .replace("DATA_LOADING", "JSON.parse(document.getElementById('shell-data').textContent).texts.loading")
            .as_str(),
    );
    shot(browser, "13-notifications");
    browser.nothing_went_wrong(&format!("{size}: notifications"));

    // The system menu, on a desktop's bar.
    if !phone {
        browser.key("Escape", 27, 0);
        browser.click("the system menu", "#b-brand");
        browser.wait_for(
            "the menu",
            "document.querySelector('#layers [role=\"menu\"] [role=\"menuitem\"]')",
        );
        shot(browser, "14-menu");
        browser.nothing_went_wrong(&format!("{size}: the system menu"));
        browser.click(
            "Get the applications",
            "#layers [role='menuitem'][data-act='place:programs']",
        );
        browser.wait_for(
            "the applications",
            "document.querySelector('#wins .wb .scr')",
        );
        shot(browser, "14-get-the-applications");
        browser.nothing_went_wrong(&format!("{size}: the applications"));
    }

    // The Services explorer, and a service's sheet.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval("window.paapeosShell.services(null)");
    browser.wait_for(
        "the Services explorer",
        "document.querySelector('#wins .sv')",
    );
    shot(browser, "15-services");
    browser.click("a service", "#wins .sv");
    browser.wait_for(
        "a service's sheet",
        "document.querySelector('#wins .fit .h1')",
    );
    shot(browser, "16-service-sheet");
    browser.nothing_went_wrong(&format!("{size}: Services"));

    // Edit mode, from Settings, and out of it.
    clear_windows(browser);
    browser.open(&format!("{base}/shell?edit#settings"));
    browser.click("Home screen and Dock", "#wins .sb[data-cat='home']");
    browser.click(
        "Edit home screen",
        "#wins [data-pane='home'] [data-act='edit']",
    );
    browser.wait_for(
        "edit mode",
        "document.querySelector('#b-done') && !document.querySelector('#b-done').hidden",
    );
    shot(browser, "7-edit");
    browser.click("Done", "#b-done");
    browser.wait_for("edit mode left", "document.querySelector('#b-done').hidden");
    browser.nothing_went_wrong(&format!("{size}: edit mode"));
}

/// What a window shows when something goes wrong (ADR 60): a service that
/// does not answer, then the whole server gone and back.
fn walk_failures(browser: &mut Browser, base: &str, size: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.wait_for(
        "the words for failures kept",
        "localStorage.getItem('paapeos.shell.failures')",
    );
    browser.nothing_went_wrong(&format!("{size}: before anything fails"));

    browser.held = (502, "no answer from the service");
    browser.call(
        "Fetch.enable",
        serde_json::json!({"patterns": [{"urlPattern": "*/api/v1/ui/media*"}]}),
    );
    browser.eval("window.paapeosShell.open('module:media', null, null)");
    browser.wait_for(
        "the service's sentence",
        "document.querySelector('#wins .fail[data-kind=\"service\"]')",
    );
    // The words are the server's own, with the window's name in them.
    let told = browser.eval(
        "(() => { const S = window.paapeosShell, k = S.failures().kinds.find(k => k.kind === 'service'); \
         const name = document.querySelector('#wins [role=\"dialog\"]').getAttribute('aria-label'); \
         return document.querySelector('#wins .fail h2').textContent === k.title.replaceAll('{service}', name); })()",
    );
    assert_eq!(told, true, "{size}: the title of the failure");
    let code = "document.querySelector('#wins .fail .fcode code').textContent";
    assert_eq!(browser.eval(code), "W-SVC-502", "{size}");
    // The first action is in front, and the arrows reach the others.
    let focused = "document.activeElement.dataset.do";
    assert_eq!(browser.eval(focused), "status", "{size}");
    browser.key("ArrowRight", 39, 0);
    assert_eq!(browser.eval(focused), "retry", "{size}");
    // What the machine said waits behind Details.
    let said = "(p => p.hidden ? '' : p.textContent)(document.querySelector('#wins .fail .said'))";
    assert_eq!(browser.eval(said), "", "{size}");
    browser.shot(&format!("{size}-17-service-failed"));
    browser.click("Details", "#wins .fail [data-do='details']");
    assert_eq!(
        browser.eval(said),
        "HTTP 502\nno answer from the service",
        "{size}"
    );
    // The report: all that would be sent, a line of one's own, and sent.
    browser.click("Report", "#wins .fail [data-do='report']");
    browser.wait_for(
        "what would be sent",
        "document.querySelector('#layers .report dd')",
    );
    let shown = browser.eval(
        "Object.fromEntries([...document.querySelectorAll('#layers .report dd')].map(d => [d.dataset.field, d.textContent]))",
    );
    assert_eq!(shown["code"], "W-SVC-502", "{size}");
    assert_eq!(shown["place"], "media", "{size}");
    assert_eq!(shown["steps"], "media", "{size}: the windows opened");
    for field in ["application", "version", "system", "time"] {
        assert_ne!(shown[field], "", "{size}: {field}");
    }
    browser.click("the note", "#layers .report textarea");
    browser.type_text("it stopped twice");
    browser.shot(&format!("{size}-17-report"));
    browser.click("Send", "#layers .report button[type='submit']");
    browser.wait_for(
        "that it was sent",
        "!document.querySelector('#layers .report') && document.querySelector('#toast').textContent === window.paapeosShell.failures().sent",
    );
    browser.call("Fetch.disable", serde_json::json!({}));
    browser.click("Try again", "#wins .fail [data-do='retry']");
    browser.wait_for("the screen", "document.querySelector('#wins .wb .scr')");
    browser.only_this_went_wrong(&format!("{size}: a service"), "502");

    // The server gone: said from what was kept, and over by itself.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.nothing_went_wrong(&format!("{size}: before the server goes"));
    browser.offline(true);
    browser.eval("window.paapeosShell.open('module:network', null, null)");
    browser.wait_for(
        "that the server does not answer",
        "document.querySelector('#wins .fail[data-kind=\"unreachable\"]') && !document.querySelector('#offline').hidden",
    );
    assert_eq!(browser.eval(code), "W-NET-000", "{size}");
    assert_eq!(browser.eval(focused), "retry", "{size}");
    browser.shot(&format!("{size}-18-server-gone"));
    // On a desktop the person goes on in another window meanwhile.
    let elsewhere =
        browser.eval("(S => !S.phone() && S.open('services', null, null))(window.paapeosShell)");
    browser.offline(false);
    browser.wait_for(
        "the window back by itself",
        "document.querySelector('#wins .wb .scr') && !document.querySelector('#wins .fail') && document.querySelector('#offline').hidden",
    );
    browser.only_this_went_wrong(
        &format!("{size}: the server gone"),
        "ERR_INTERNET_DISCONNECTED",
    );
    if elsewhere == true {
        let stayed = browser.eval(
            "(w => w.classList.contains('on') && w.contains(document.activeElement))(window.paapeosShell.window.W.get('sys:services').el)",
        );
        assert_eq!(
            stayed, true,
            "{size}: the window that came back took the focus"
        );
    }

    // Nothing there, and still coming: quiet lines, not failures.
    let empty = browser.eval(
        "(() => { const S = window.paapeosShell, el = S.window.screen({title: 'x', blocks: []}, null); \
         return el.querySelector('p.note').textContent === S.failures().empty && !el.querySelector('.fail'); })()",
    );
    assert_eq!(empty, true, "{size}: an empty place");
    browser.eval(
        "window.fetch = () => new Promise(() => {}); window.paapeosShell.open('module:infra', null, null)",
    );
    browser.wait_for(
        "that it is still coming",
        "[...document.querySelectorAll('#wins .wb > p.note')].some(p => p.textContent === window.paapeosShell.failures().slow)",
    );
    assert_eq!(
        browser.eval("!!document.querySelector('#wins .fail')"),
        false,
        "{size}: a slow place"
    );
}

/// A browser that opens paapeOS for the first time while a proxy answers
/// 502: it has no words for failures yet.
fn walk_first_failures(browser: &mut Browser, base: &str, size: &str) {
    let first = |browser: &mut Browser| {
        // Forgotten on a page that never asks for them: the shell starts with
        // the words it kept, and keeps them again when its own answer comes.
        clear_windows(browser);
        browser.open(&format!("{base}/monitoring"));
        browser.wait_for(
            "a page without the shell",
            "document.readyState === 'complete' && !window.paapeosShell",
        );
        browser.eval("localStorage.removeItem('paapeos.shell.failures')");
        browser.held = (502, "<h1>Bad Gateway</h1>");
        browser.hold(&["*/api/v1/*"]);
        clear_windows(browser);
        browser.open(&format!("{base}/shell?first"));
        home(browser);
        assert_eq!(
            browser.eval("window.paapeosShell.failures()"),
            serde_json::Value::Null
        );
    };
    // Only what the window asks fails: it waits for the words, and says it.
    first(browser);
    browser.hold(&["*/api/v1/ui/*"]);
    browser.eval("window.paapeosShell.open('module:network', null, null)");
    browser.wait_for(
        "the failure in words, with what to do",
        "document.querySelector('#wins .fail[data-kind=\"service\"] [data-do=\"retry\"]')",
    );
    browser.hold(&[]);
    browser.only_this_went_wrong(&format!("{size}: a first visit, a service"), "502");

    // Everything fails: one line, and it is over by itself.
    first(browser);
    browser.eval("window.paapeosShell.open('module:network', null, null)");
    browser.wait_for(
        "that it failed",
        "(p => p && p.textContent === window.paapeosShell.T.failed)(document.querySelector('#wins .wb > p[role=\"alert\"]'))",
    );
    browser.hold(&[]);
    browser.wait_for(
        "the window by itself",
        "document.querySelector('#wins .wb .scr')",
    );
    browser.only_this_went_wrong(&format!("{size}: a first visit"), "502");
}

/// The phone's way back, one step at a time: a view in a window, a secret
/// nobody took, a notice that leads somewhere, a view that failed, and an
/// answer that never comes.
fn walk_back(browser: &mut Browser, base: &str) {
    // A tab holds 50 steps, and past them the browser drops first the pages
    // nobody touched, as those of this walk: it starts with none.
    browser.call("Page.resetNavigationHistory", serde_json::json!({}));
    let back = |browser: &mut Browser| {
        browser.eval("history.back()");
    };
    let start = |browser: &mut Browser, open: &str| {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, open);
        browser.wait_for(open, "document.querySelector('#wins .wb .scr')");
    };
    // Nothing of the shell's is left in the history once it is all closed.
    let closed = |browser: &mut Browser, what: &str| {
        browser.wait_for(
            what,
            "!document.querySelector('#wins > *') && !document.querySelector('#layers > *') && history.state === null && location.pathname === '/shell'",
        );
    };
    let views = "window.paapeosShell.window.W.values().next().value.views.length";
    let card = "#wins .fr .k-map .alvos [data-open^='machine:']";
    let press = |browser: &mut Browser, what: &str| {
        browser.wait_for(what, &format!("document.querySelector(\"{card}\")"));
        browser.eval(&format!(
            "document.querySelector(\"{card}\").dispatchEvent(new MouseEvent('click', {{ bubbles: true }}))"
        ));
    };

    start(browser, "network:map");
    press(browser, "a view in the window");
    browser.wait_for("the view", &format!("{views} === 2"));
    back(browser);
    browser.wait_for(
        "the view under it",
        &format!("{views} === 1 && document.querySelector(\"{card}\")"),
    );
    back(browser);
    closed(browser, "the window closed");

    // The second view fails: back leaves the failure, not the window.
    browser.held = (502, "no answer from the service");
    start(browser, "network:map");
    browser.wait_for("the map", &format!("document.querySelector(\"{card}\")"));
    browser.hold(&["*/api/v1/ui/open*"]);
    press(browser, "a view that fails");
    browser.wait_for("the failure", "document.querySelector('#wins .fail')");
    back(browser);
    browser.wait_for(
        "the view under the failure",
        &format!("!document.querySelector('#wins .fail') && document.querySelector(\"{card}\")"),
    );
    back(browser);
    closed(browser, "the window closed after a failure");
    browser.hold(&[]);
    browser.only_this_went_wrong("back from a failure", "502");

    // A secret is asked about before it is left, and then it is gone.
    start(browser, "place:enrolment_form");
    browser.click("creating the code", "#wins .wb form button[type='submit']");
    let secret = "document.querySelector('#wins .wb .secret pre')";
    browser.wait_for("the secret", secret);
    let text = browser.eval(&format!("{secret}.textContent.trim()"));
    for answer in ["[...document.querySelectorAll('#wins .leave .btn')].find(b => !b.classList.contains('danger'))", "document.querySelector('#wins .leave .btn.danger')"] {
        back(browser);
        browser.wait_for("the question before leaving a secret", answer);
        assert_eq!(browser.eval(&format!("!!{secret}")), true, "a secret was left unasked");
        browser.eval(&format!("{answer}.click()"));
        browser.wait_for("the answer taken", "!document.querySelector('#wins .leave')");
    }
    browser.wait_for("the secret gone", &format!("!{secret}"));
    let kept = format!(
        "[document.documentElement.outerHTML, JSON.stringify(history.state), ...Object.values(localStorage), ...Object.values(sessionStorage)].some(t => t && t.includes({text}))"
    );
    assert_eq!(browser.eval(&kept), false, "something keeps the secret");
    if browser.eval("!!document.querySelector('#wins > *')") == true {
        back(browser);
    }
    closed(browser, "the window of the secret closed");

    // The notice's window takes the step of the list it was in.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.click("the bell", "#b-bell");
    browser.wait_for("the notices", "document.querySelector('#layers .nl .n')");
    // The task's may be past the newest five.
    browser.eval("if (!document.querySelector('#layers button.n')) document.querySelector('#layers .nl .lnk')?.click()");
    browser.click("a notice that leads somewhere", "#layers button.n");
    browser.wait_for("its window", "document.querySelector('#wins .wb .scr')");
    back(browser);
    closed(browser, "the notice's window closed");

    // Loaded again on a step, as when somebody comes back from another page:
    // the steps of the page before are no ways back of this one.
    start(browser, "module:network");
    browser.wait_for("its step", "history.state?.shell >= 1");
    browser.eval("window.before = true; location.reload()");
    browser.wait_for(
        "the page loaded again, on its first step",
        "!window.before && document.readyState === 'complete' && window.paapeosShell && history.state === null",
    );
    home(browser);
    open_window(browser, "module:network");
    browser.wait_for("its step again", "history.state?.shell === 1");
    back(browser);
    closed(browser, "the window closed in the page loaded again");
    browser.nothing_went_wrong("back on a phone");

    // An answer that never comes: the page's own limit, reached at once.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval(
        "(() => { const real = window.fetch; window.limits = []; \
         AbortSignal.timeout = ms => { window.limits.push(ms); return AbortSignal.abort(new DOMException('', 'TimeoutError')); }; \
         window.fetch = (path, options) => options && options.signal && options.signal.aborted ? Promise.reject(options.signal.reason) : real(path, options); })()",
    );
    open_window(browser, "module:infra");
    browser.wait_for(
        "that it took too long",
        "document.querySelector('#wins .fail[data-kind=\"slow\"]')",
    );
    assert_eq!(
        browser.eval("window.limits.includes(45000)"),
        true,
        "a window waits 45 seconds"
    );
}

/// The search forms of the shell: what is typed and Enter open the place with
/// those words; and what can be asked for there is asked for without red.
fn walk_searches(browser: &mut Browser, base: &str) {
    let search = |browser: &mut Browser, open: &str, field: &str, words: &str| {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, open);
        let input = format!("document.querySelector('#wins .wb input[name=\"{field}\"]')");
        browser.wait_for("the search form", &input);
        browser.eval(&format!("window.old = {input}; window.old.focus()"));
        browser.type_text(words);
        browser.enter();
        browser.wait_for(
            "the place with the words asked for",
            &format!("{input} && {input} !== window.old && {input}.value === '{words}' && document.querySelector('#wins .wb .scr')"),
        );
        browser.nothing_went_wrong(&format!("the search of {open}"));
    };
    search(browser, "section:games", "search", "sonic");
    search(browser, "place:media_requests", "q", "matrix");
    browser.click("asking for a title", "#wins .wb td button.btn");
    browser.wait_for(
        "its question",
        "document.querySelector('#wins .wb .confirm .cq')",
    );
    let plain = browser.eval(
        "(q => !q.querySelector('.danger, .note') && q.querySelector('.btn.acc').textContent === q.parentElement.querySelector(':scope > .btn').textContent)(document.querySelector('#wins .wb .confirm'))",
    );
    assert_eq!(
        plain, true,
        "asking for a title warns as if it ended something"
    );
    browser.shot("searches-ask");
    browser.nothing_went_wrong("asking for a title");
}

/// Two taps at one point of a phone's screen: the second lands on what the
/// first brought under the finger, and sends nothing.
fn walk_double_tap(browser: &mut Browser, base: &str) {
    for gap in [150, 700] {
        clear_windows(browser);
        browser.open(&format!("{base}/shell?gap={gap}"));
        home(browser);
        // The section's screen leads to a list of things to do, both answered
        // here: one that is done leaves it, and the next takes its place.
        browser.eval(
            "(() => { const real = window.fetch; window.ran = []; window.left = ['a', 'b', 'c']; \
             const answer = body => Promise.resolve(new Response(JSON.stringify(body), { headers: { 'content-type': 'application/json' } })); \
             const list = () => ({ title: 'To do', blocks: [{ type: 'table', title: '', columns: [{ label: 'What' }, { label: '' }], \
               rows: window.left.map(id => [{ type: 'text', text: id }, { type: 'command', label: 'Done', command: { action: 'call', id: 'app.todo.done', arguments: { id } } }]) }] }); \
             const door = { title: 'Home', blocks: [{ type: 'table', title: '', columns: [{ label: 'What' }], \
               rows: [[{ type: 'open', text: 'To do', target: { kind: 'notifications' } }]] }] }; \
             window.fetch = (path, options) => { \
               if (String(path).endsWith('/sections/home/screen')) return answer(door); \
               if (String(path).endsWith('/api/v1/ui/open')) return answer(list()); \
               if (!String(path).endsWith('/api/v1/commands')) return real(path, options); \
               const id = JSON.parse(options.body).command.arguments.id; \
               window.ran.push(id); window.left = window.left.filter(x => x !== id); \
               return answer({ outcome: 'screen', screen: { title: 'Done', blocks: [{ type: 'notice', tone: 'good', title: '', text: 'Done' }] } }); }; })()",
        );
        open_window(browser, "section:home");
        let door = "document.querySelector('#wins .wb th button')";
        let button = "document.querySelector('#wins .wb td button')";
        let point = |browser: &mut Browser, of: &str| {
            let at = browser.eval(&format!(
                "(r => [r.left + r.width / 2, r.top + r.height / 2])({of}.getBoundingClientRect())"
            ));
            (at[0].as_f64().expect("x"), at[1].as_f64().expect("y"))
        };
        let ran = |browser: &mut Browser| browser.eval("window.ran.join()");
        browser.wait_for("what leads to the list", door);
        // What opens finishes moving first: the taps go to a point.
        browser.wait_for("the window at rest", AT_REST);
        // The first tap leads to a view, and brings its button there.
        let (x, y) = point(browser, door);
        browser.tap(x, y);
        browser.wait_for("the first thing to do", button);
        let (x, y) = point(browser, button);
        browser.tap(x, y);
        assert_eq!(ran(browser), "", "a tap on what just came");
        std::thread::sleep(Duration::from_secs(1));
        let first = Instant::now();
        browser.tap(x, y);
        browser.wait_for(
            "the next one in its place",
            "document.querySelectorAll('#wins .wb td button').length === 2",
        );
        let wait = Duration::from_millis(gap).saturating_sub(first.elapsed());
        std::thread::sleep(wait);
        browser.tap(x, y);
        assert_eq!(ran(browser), "a", "{gap} ms apart");
        // The keyboard is not held back, and a later tap is meant.
        std::thread::sleep(Duration::from_secs(1));
        browser.tap(x, y);
        browser.wait_for("the tap that was meant", "window.ran.join() === 'a,b'");
        browser.wait_for(
            "the last one in its place",
            "document.querySelectorAll('#wins .wb td button').length === 1",
        );
        browser.eval(&format!("{button}.focus()"));
        browser.enter();
        browser.wait_for("the key pressed at once", "window.ran.join() === 'a,b,c'");
        browser.nothing_went_wrong(&format!("two taps {gap} ms apart"));
    }
}

/// The page a phone opens to join the pool: its token goes from the address
/// to the line, and stays with the tab.
fn walk_phone_enrolment(browser: &mut Browser, base: &str) {
    let token = format!(
        "paapeos_enrol_{}",
        "0123456789abcdefghijklmnopqrstuvwxyzABCDEFG"
    );
    let ready = "document.readyState === 'complete' && document.querySelector('[data-phone]')";
    let shown = "[document.querySelector('[data-phone] code').textContent.includes('{token}'), !document.querySelector('[data-phone] button').disabled, document.querySelector('[data-phone-missing]').hidden, location.href]"
        .replace("{token}", &token);
    let page = format!("{base}/pool/phone");
    browser.leave();
    browser.requests.clear();

    browser.open(&format!("{page}#paapeos_enrol_short"));
    browser.wait_for("the page", ready);
    assert_eq!(
        browser.eval(&shown),
        serde_json::json!([false, false, false, page])
    );
    // Another code in the same tab changes the fragment alone.
    browser.eval(&format!("location.hash = '{token}'"));
    let filled = serde_json::json!([true, true, true, page]);
    browser.wait_for("the token in the line", &format!("{ready} && ({shown})[0]"));
    assert_eq!(browser.eval(&shown), filled);
    browser.shot("phone-enrolment");

    browser.eval("window.old = true");
    browser.call("Page.reload", serde_json::json!({}));
    browser.wait_for("the page again", &format!("!window.old && {ready}"));
    assert_eq!(browser.eval(&shown), filled, "after a reload");
    for lang in ["es", "en"] {
        browser.click("another language", &format!("a[href='/lang/{lang}']"));
        browser.wait_for(
            "the page in it",
            &format!("document.documentElement.lang === '{lang}' && {ready}"),
        );
        assert_eq!(browser.eval(&shown), filled, "in {lang}");
    }
    // One of another shape does not take its place, and it ends in time.
    browser.eval("window.old = true; location.hash = 'paapeos_enrol_\"; rm'");
    browser.wait_for("the page once more", &format!("!window.old && {ready}"));
    assert_eq!(
        browser.eval(&shown),
        filled,
        "after a token of another shape"
    );
    browser.eval(&format!(
        "window.old = true; sessionStorage.setItem('paapeos.enrolment', JSON.stringify({{ token: '{token}', seen: Date.now() - 901000 }}))"
    ));
    browser.call("Page.reload", serde_json::json!({}));
    browser.wait_for(
        "the page after 15 minutes",
        &format!("!window.old && {ready}"),
    );
    assert_eq!(
        browser.eval(&shown),
        serde_json::json!([false, false, false, page])
    );
    assert_eq!(
        browser.eval("sessionStorage.getItem('paapeos.enrolment')"),
        serde_json::Value::Null
    );
    assert!(!browser.requests.is_empty(), "the page was asked for");
    for request in &browser.requests {
        assert!(!request.contains(&token), "{request}");
    }
    browser.nothing_went_wrong("the page of a phone that joins the pool");
}

/// Signs in with `token` as a person does, whoever was signed in before, and
/// goes to the shell: the overview at `/` is not for members.
fn sign_in(browser: &mut Browser, base: &str, token: &str) {
    browser.forget();
    clear_windows(browser);
    browser.open(&format!("{base}/login?with=token&next=/shell"));
    browser.wait_for("the sign-in form", "document.querySelector('#token')");
    let token = serde_json::to_string(token).expect("a string");
    browser.eval(&format!(
        "document.querySelector('#token').value = {token}; document.querySelector('#token').form.requestSubmit()"
    ));
    browser.wait_for("signing in", "location.pathname === '/shell'");
}

/// Films and series from the shell: what was being watched, large, and rows
/// that slide inside the window; then a series, a season, an episode and back.
fn walk_titles(browser: &mut Browser, base: &str, size: &str) {
    let step = |browser: &mut Browser, name: &str, condition: &str| {
        browser.wait_for(name, condition);
        browser.wait_for(
            "its pictures",
            // Those in the part of the window that is in sight: one further
            // on is asked for when somebody goes there.
            "(seen => [...document.querySelectorAll('#wins .ci')].filter(i => { const r = i.getBoundingClientRect(); return r.top < Math.min(innerHeight, seen.bottom) && r.left < Math.min(innerWidth, seen.right); }).every(i => i.complete && i.naturalWidth > 0))(document.querySelector('#wins .wb').getBoundingClientRect())",
        );
        // Neither the page nor the window grows wider than what it is in.
        let wide = browser.eval(
            "[document.documentElement, document.querySelector('#wins .wb')].some(e => e.scrollWidth > e.clientWidth + 1)",
        );
        assert_eq!(wide, false, "{size}: {name} is wider than its window");
        browser.shot(&format!("{size}-titles-{name}"));
        browser.nothing_went_wrong(&format!("{size}: {name}"));
    };
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.click("All apps", "#dock [data-sys='launcher']");
    browser.click("films and series", "#layers .gi[data-key='sys:titles']");
    step(
        browser,
        "home",
        "document.querySelector('#wins .c-feature .card .ci') && document.querySelectorAll('#wins .c-shelf').length >= 2 && document.querySelector('#wins .c-still')",
    );
    // A poster with its picture is named, though not in sight.
    let named = browser.eval(
        "[...document.querySelectorAll('#wins .c-shelf .card')].every(c => c.textContent.trim() !== '')",
    );
    assert_eq!(named, true, "{size}: a poster has no name");
    browser.click(
        "all of a library",
        "#wins .c-shelf .card[data-kind='media_library']",
    );
    step(
        browser,
        "library",
        "document.querySelector('#wins .c-poster .ci')",
    );
    browser.click("a film", "#wins .c-poster .card");
    step(
        browser,
        "film",
        "document.querySelector('#wins .c-feature div.card')",
    );
    for _ in 0..2 {
        browser.click("back", "#wins .wc.bk");
    }
    browser.click("what was being watched", "#wins .c-feature button.card");
    step(
        browser,
        "episode",
        "document.querySelector('#wins .c-feature div.card .bar') && document.querySelectorAll('#wins .c-still .card').length === 7",
    );
    // She may only read the source: the way to the server's own page, one
    // sentence and no button that names another device.
    let offered = browser.eval(
        "Boolean(document.querySelector('#wins .cw a.lnk[href^=\"https://films.example.org/web/\"]')) && !document.querySelector('#wins .frm') && !document.querySelector('#wins .wb').textContent.includes('Living room')",
    );
    assert_eq!(offered, true, "{size}: what an episode offers a reader");
    browser.click("its season", "#wins .c-still .card:last-child");
    step(
        browser,
        "season",
        "document.querySelectorAll('#wins tbody tr').length === 8",
    );
    // The same place on the pages, from their own navigation.
    clear_windows(browser);
    browser.open(&format!("{base}/sessions"));
    browser.click("films and series", "a.nav-link[href='/media/titles']");
    browser.wait_for(
        "the page of films and series",
        "document.querySelector('.feature .card-art') && document.querySelector('.posters.slide .poster')",
    );
    let wide = browser
        .eval("document.documentElement.scrollWidth > document.documentElement.clientWidth + 1");
    assert_eq!(wide, false, "{size}: the page is wider than the screen");
    browser.shot(&format!("{size}-titles-page"));
    browser.nothing_went_wrong(&format!("{size}: the page of films"));
}

/// What a member of the house finds: a tile for `own` and one for the media
/// server, in sight in All apps and in search, and nothing of `other`.
fn walk_member(browser: &mut Browser, base: &str, size: &str, phone: bool, own: &str, other: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    // The page as the server drew it, the parts not opened yet included.
    let named = browser.eval(&format!(
        "fetch('/shell').then(r => r.text()).then(t => ['{own}', 'svc:player', '{other}'].map(n => t.includes(n)))"
    ));
    assert_eq!(
        named,
        serde_json::json!([true, true, false]),
        "{size}: {own}, the media server, {other}"
    );
    browser.shot(&format!("{size}-1-home"));
    browser.nothing_went_wrong(&format!("{size}: home"));

    browser.click("All apps", "#dock [data-sys='launcher']");
    browser.wait_for("All apps", "document.querySelector('#layers .lpw .gi')");
    let tiles = browser.eval(
        "[...new Set([...document.querySelectorAll('#layers .lpw .gi[data-key^=\"svc:\"]')].filter(t => t.offsetParent !== null).map(t => t.dataset.key))].sort()",
    );
    let mut wanted = [format!("svc:{own}"), "svc:player".to_owned()];
    wanted.sort();
    assert_eq!(tiles, serde_json::json!(wanted), "{size}: the tiles");
    browser.shot(&format!("{size}-2-all-apps"));
    browser.nothing_went_wrong(&format!("{size}: All apps"));

    // Search finds their own by its name, and not the other's.
    for (id, found) in [(own, true), (other, false)] {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        if phone {
            browser.click("search", "#dock [data-sys='search']");
        } else {
            browser.key("k", 75, 2);
        }
        browser.wait_for("the search field", "document.querySelector('#search-res')");
        browser.type_text(id);
        browser.wait_for(
            "the words searched",
            &format!("[...document.querySelectorAll('input')].some(i => i.value === '{id}')"),
        );
        let result = "document.querySelector('#search-res .r')";
        if found {
            browser.wait_for("what search found", result);
        } else {
            std::thread::sleep(Duration::from_millis(400));
            assert_eq!(browser.eval(&format!("!!{result}")), false, "{size}: {id}");
        }
    }
    browser.nothing_went_wrong(&format!("{size}: search"));
}

/// A series asked for season by season, and a request that can be taken back.
fn walk_requests(browser: &mut Browser, base: &str, size: &str) {
    let step = |browser: &mut Browser, name: &str, condition: &str| {
        browser.wait_for(name, condition);
        let wide = browser.eval(
            "[document.documentElement, document.querySelector('#wins .wb')].some(e => e.scrollWidth > e.clientWidth + 1)",
        );
        assert_eq!(wide, false, "{size}: {name} is wider than its window");
        browser.shot(&format!("{size}-requests-{name}"));
    };
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "place:media_requests");
    step(
        browser,
        "list",
        "document.querySelector('#wins .c-row .cw > .btn')",
    );
    browser.click("cancelling", "#wins .c-row .cw > .btn");
    step(
        browser,
        "question",
        "document.querySelector('#wins .cw .confirm').textContent.includes('is not deleted')",
    );
    browser.click("not now", "#wins .cw .confirm .btn:not(.danger)");
    browser.eval(
        "document.querySelector('#wins input[name=q]').value = 'series'; document.querySelector('#wins .frm button').click()",
    );
    browser.click("the series", "#wins .lnk[data-kind='media_wanted']");
    step(
        browser,
        "seasons",
        "document.querySelectorAll('#wins .many input[type=checkbox]:checked').length === 3",
    );
    browser.click("one season less", "#wins .many label:nth-of-type(2)");
    let sent = browser.eval("document.querySelector('#wins input[name=seasons]').value");
    assert_eq!(sent, "2,4", "{size}: the seasons chosen");
    browser.nothing_went_wrong(&format!("{size}: asking for a series"));
}

/// The window of `open`, asked of the shell as its icon would.
fn open_window(browser: &mut Browser, open: &str) {
    let open = serde_json::to_string(open).expect("a string");
    browser.eval(&format!(
        "window.paapeosShell.open({open}, document.querySelector('[data-open=' + JSON.stringify({open}) + ']'))"
    ));
}

/// The page of a video converter, from its console in the games: a filter
/// turned off, everything put back as the slot was saved, each asked first.
fn walk_converter(browser: &mut Browser, base: &str, size: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "section:games");
    let console = "[...document.querySelectorAll('#wins .wb tr .lnk')].find(b => b.textContent === 'Mega Drive')";
    browser.wait_for("a console of the games", console);
    browser.eval(&format!("{console}.click()"));
    let filter = "[...document.querySelectorAll('#wins .wb tr')].find(r => r.cells.length === 3 && r.cells[0].textContent === 'Line filter')";
    let is = |state: &str| format!("({filter}) && ({filter}).cells[1].textContent === '{state}'");
    browser.wait_for("the filter, on", &is("On"));
    browser.shot(&format!("{size}-converter"));
    browser.eval(&format!("({filter}).querySelector('button').click()"));
    browser.wait_for(
        "the question",
        "document.querySelector('#wins .wb td .confirm .cq').textContent.startsWith('Turn off: Line filter?')",
    );
    assert_eq!(browser.eval(&is("On")), true, "changed before the answer");
    browser.click("the answer yes", "#wins .wb td .confirm .btn.acc");
    browser.wait_for("the filter, off", &is("Off"));
    browser.nothing_went_wrong(&format!("{size}: a filter changed"));

    // What is sent is what the form holds when the answer is yes.
    let form = "[...document.querySelectorAll('#wins .wb form')].find(f => f.querySelector('select[name=value]'))";
    let choose = |value: &str| format!("({form}).querySelector('select').value = '{value}'");
    browser.eval(&choose("720p"));
    browser.eval(&format!(
        "({form}).querySelector('button[type=submit]').click()"
    ));
    browser.wait_for(
        "the question of a form",
        "document.querySelector('#wins .wb form > .confirm .cq').textContent.startsWith('Change the resolution?')",
    );
    browser.eval(&choose("960p"));
    browser.click(
        "the answer yes to the resolution",
        "#wins .wb form > .confirm .btn.acc",
    );
    browser.wait_for(
        "the resolution chosen last",
        "[...document.querySelectorAll('#wins .wb tr')].some(r => r.cells.length === 3 && r.cells[0].textContent === 'Resolution' && r.cells[1].textContent === '960p')",
    );

    let back = "[...document.querySelectorAll('#wins .wb form button[type=submit]')].find(b => b.textContent === 'Put back as it was')";
    browser.eval(&format!("({back}).click()"));
    browser.click(
        "the answer yes to a form",
        "#wins .wb form > .confirm .btn.acc",
    );
    browser.wait_for("the filter as it was", &is("On"));
    browser.shot(&format!("{size}-converter-back"));
    browser.nothing_went_wrong(&format!("{size}: a converter put back"));
}

/// Asks the server from the page as a television does: with a credential of
/// its own, or with none, and never the page's session.
fn as_a_television(
    browser: &mut Browser,
    path: &str,
    credential: &str,
    body: Option<&str>,
) -> serde_json::Value {
    let mut headers = serde_json::json!({});
    if !credential.is_empty() {
        headers["Authorization"] = format!("Bearer {credential}").into();
    }
    let mut asked = serde_json::json!({ "credentials": "omit", "headers": {} });
    if let Some(body) = body {
        asked["method"] = "POST".into();
        asked["body"] = body.into();
        headers["Content-Type"] = if body.starts_with('{') {
            "application/json".into()
        } else {
            "application/x-www-form-urlencoded".into()
        };
    }
    asked["headers"] = headers;
    browser.eval(&format!(
        "fetch('{path}', {asked}).then(r => r.text()).then(t => t ? JSON.parse(t) : null)"
    ))
}

/// What was played last is first in the games; it is sent to a television,
/// played here by this test, and the window says by itself what became of it.
fn walk_sending(browser: &mut Browser, base: &str, size: &str, token: &str) {
    let name = format!("Television {size}");
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    let form = format!("device_name={}", name.replace(' ', "+"));
    let waiting = as_a_television(browser, "/api/v1/device/code", "", Some(&form));
    let approve = serde_json::json!({ "code": waiting["user_code"] }).to_string();
    as_a_television(browser, "/api/v1/device/approve", token, Some(&approve));
    let form = format!(
        "grant_type=urn:ietf:params:oauth:grant-type:device_code&device_code={}",
        waiting["device_code"].as_str().expect("a device code")
    );
    let signed_in = as_a_television(browser, "/api/v1/device/token", "", Some(&form));
    let credential = signed_in["access_token"].as_str().expect("a credential");
    let sent = "/api/v1/games/sent";
    // It asks once, and is known for a television from then on.
    assert!(as_a_television(browser, sent, credential, None)["sent"].is_null());

    open_window(browser, "section:games");
    let first = "document.querySelector('#wins .wb .card')";
    browser.wait_for(
        "the game played last, before every other",
        &format!("{first} && {first}.closest('.c-shelf') && {first}.textContent.includes('Advance Wars')"),
    );
    browser.shot(&format!("{size}-games-played"));
    browser.eval(&format!("{first}.click()"));
    let button = format!("[...document.querySelectorAll('#wins .wb td button')].find(b => b.textContent.trim() === 'Play on {name}')");
    browser.wait_for("the television's button", &button);
    browser.shot(&format!("{size}-send"));
    for (answers, said) in [
        (&["not_now"][..], format!("Declined on {name}.")),
        (
            &["play", "opened"][..],
            format!("Advance Wars was opened on {name}."),
        ),
    ] {
        browser.wait_for("the button again", &button);
        browser.eval(&format!("{button}.click()"));
        browser.wait_for(
            "that it waits",
            &format!("document.querySelector('#wins .wb').textContent.includes('Waiting for an answer on {name}')"),
        );
        let waits = as_a_television(browser, sent, credential, None);
        assert_eq!(waits["sent"]["what"]["name"], "Advance Wars", "{waits}");
        let id = waits["sent"]["id"].as_str().expect("its id");
        for answer in answers {
            let answer = serde_json::json!({ "answer": answer }).to_string();
            let path = format!("{sent}/{id}");
            as_a_television(browser, &path, credential, Some(&answer));
        }
        // The window is read again by itself.
        browser.wait_for(
            "what became of it",
            &format!("document.querySelector('#wins .wb').textContent.includes('{said}')"),
        );
    }
    browser.shot(&format!("{size}-sent"));
    browser.nothing_went_wrong(&format!("{size}: a game sent to a television"));
}

/// A game of two gaming computers: the free one is chosen and the busy one
/// said, the window leads to the player, and gives the computer back.
fn walk_playing(browser: &mut Browser, base: &str, size: &str) {
    fn the_game(browser: &mut Browser, base: &str) {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, "section:games");
        let card = "[...document.querySelectorAll('#wins .wb .card')].find(c => c.textContent.includes('Night Rally'))";
        browser.wait_for("the game of the computers", card);
        browser.eval(&format!("{card}.scrollIntoView()"));
        browser.eval(&format!("{card}.click()"));
        browser.wait_for(
            "the other computers",
            "document.querySelector('#wins .wb').textContent.includes('Change computer')",
        );
    }
    let says = |words: &str| {
        format!("document.querySelector('#wins .wb').textContent.includes('{words}')")
    };
    let button = |words: &str| {
        format!("[...document.querySelectorAll('#wins .wb td button')].find(b => b.textContent.trim() === '{words}')")
    };
    the_game(browser, base);
    browser.wait_for("where it is played", &says("On Attic, which is free"));
    browser.wait_for(
        "why not on the other",
        &says("Tower is in use by another user"),
    );
    browser.shot(&format!("{size}-play"));
    browser.eval(&format!("{}.click()", button("Play on Attic")));
    let player = "[...document.querySelectorAll('#wins .wb td a')].find(a => a.textContent.trim() === 'Open Moonlight')";
    browser.wait_for("the way to the player", player);
    let leads = browser.eval(&format!(
        "new URL({player}.href).pathname + new URL({player}.href).search"
    ));
    assert_eq!(leads, "/games/computers/attic/play?app=1");
    browser.shot(&format!("{size}-play-ready"));

    // The player opened, which nobody sees here: the computer is in use.
    let computers = ask(browser, "GET", "/api/v1/games/computers", "undefined");
    let address = computers["computers"][0]["address"]
        .as_str()
        .expect("where it answers");
    let mut stream = std::net::TcpStream::connect(address).expect("the computer");
    let start = format!(
        "GET /sunshine/attic/start HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    );
    std::io::Write::write_all(&mut stream, start.as_bytes()).expect("asked");
    std::io::Read::read_to_end(&mut stream, &mut Vec::new()).expect("answered");
    the_game(browser, base);
    browser.wait_for("where it was left", &says("On Attic, where you left it"));
    browser.shot(&format!("{size}-play-left"));
    browser.eval(&format!("{}.click()", button("Give it back")));
    browser.wait_for("that it is free", &button("Play on Attic"));
    browser.nothing_went_wrong(&format!("{size}: a game played and a computer given back"));
}

/// What the shell asks of the server itself, from the page.
fn ask(browser: &mut Browser, method: &str, path: &str, body: &str) -> serde_json::Value {
    browser.eval(&format!(
        "window.paapeosShell.api('{method}', '{path}', {body}).then(r => r.body)"
    ))
}

/// A secret with its code, a form's headings, a window kept true and a form
/// left alone, a network action's question, a notice that leads to its task,
/// and the page as the desktop application opens it.
fn walk_blocks(browser: &mut Browser, base: &str, token: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    ask(
        browser,
        "PUT",
        "/api/v1/notifications/subscriptions",
        "{topics: ['tasks']}",
    );

    // The code that enrols a phone: shown, with its picture and its copy.
    open_window(browser, "place:enrolment_form");
    browser.click("creating the code", "#wins .wb form button[type='submit']");
    browser.wait_for(
        "the secret's picture and its copy button",
        "document.querySelector('#wins .wb .secret .qrc svg path') && document.querySelector('#wins .wb .secret .acts button') && document.querySelector('#wins .wb .secret pre').textContent !== ''",
    );
    browser.shot("blocks-secret");
    browser.nothing_went_wrong("the secret");

    // A form's groups have their headings; what is typed stays.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "place:task_form");
    browser.wait_for(
        "the headings of the form",
        "document.querySelectorAll('#wins .wb .frm fieldset legend').length > 1",
    );
    browser.shot("blocks-form");
    browser.eval("document.querySelector('#wins .wb .frm input[type=text]').focus()");
    browser.type_text("being typed");

    // A window left open shows what changed behind it once it comes back.
    open_window(browser, "module:pool");
    browser.wait_for(
        "the pool's machines and when they were read",
        "document.querySelector('#wins .win.on .tray .rw') && !document.querySelector('#wins .win.on .foot').hidden",
    );
    let rows = "[...document.querySelectorAll('#wins .win.on .tray .rw')].map(row => row.textContent.replace(/[0-9]+[a-z]+ ago/, '')).join()";
    let before = browser.eval(rows);
    // Longer than its sheet, and scrolled: it stays where it was.
    browser.eval("document.styleSheets[0].insertRule('#wins .tray .pb { flex: none; height: 90px; overflow: auto }'); document.querySelector('#wins .win.on .tray .pb').scrollTop = 40");
    // So does a table wider than its window, in another one.
    browser.eval(
        "(() => { const real = window.fetch; window.read = 'before'; \
         const wide = () => ({ title: 'Wide', blocks: [{ type: 'table', title: '', columns: [{ label: 'What' }], rows: [[{ type: 'text', text: window.read }]] }] }); \
         window.fetch = (path, options) => String(path).endsWith('/sections/home/screen') \
           ? Promise.resolve(new Response(JSON.stringify(wide()), { headers: { 'content-type': 'application/json' } })) : real(path, options); })()",
    );
    open_window(browser, "section:home");
    browser.wait_for(
        "the wide table",
        "document.querySelector('#wins .win.on .tw')",
    );
    browser.eval("document.styleSheets[0].insertRule('#wins .tw table { width: 3000px }'); document.querySelector('#wins .win.on .tw').scrollLeft = 120; window.read = 'after'");
    let machine = ask(browser, "GET", "/api/v1/pool/machines", "undefined");
    let first = &machine["machines"][0];
    let id = first["id"]
        .as_u64()
        .or_else(|| first["machine"]["id"].as_u64())
        .unwrap_or_else(|| panic!("a machine's id: {machine}"));
    let drain = format!("/api/v1/pool/machines/{id}/drain");
    ask(browser, "POST", &drain, "{drain: true}");
    // Older than the shell takes for fresh.
    std::thread::sleep(Duration::from_secs(16));
    browser.click("the form's icon", "#dock .di[data-key='place:task_form']");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        browser.eval("[...document.querySelectorAll('#wins .win.on .frm input')].some(i => i.value === 'being typed')"),
        true,
        "a form being typed in was replaced"
    );
    browser.click("the pool's icon", "#dock .di[data-key='m:pool']");
    browser.wait_for(
        "the change made behind the window",
        &format!("{rows} !== {before}"),
    );
    assert_eq!(
        browser.eval("document.querySelector('#wins .win.on .tray .pb').scrollTop"),
        40,
        "a list read again lost its place"
    );
    browser.click("the wide window's icon", "#dock .di[data-key='s:home']");
    browser.wait_for(
        "the table read again",
        "document.querySelector('#wins .win.on .tw').textContent.includes('after')",
    );
    assert_eq!(
        browser.eval("document.querySelector('#wins .win.on .tw').scrollLeft"),
        120,
        "a table read again lost its place"
    );
    ask(browser, "POST", &drain, "{drain: false}");
    browser.shot("blocks-reread");
    browser.nothing_went_wrong("a window read again");

    // Pausing a filter asks with what it does.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval("window.paapeosShell.go({kind: 'network_filter', source: 'dns-filter'}, null)");
    browser.wait_for(
        "the filter's buttons",
        "document.querySelector('#wins .wb td button')",
    );
    browser.eval("document.querySelector('#wins .wb td button').click()");
    browser.wait_for(
        "the question with its consequence",
        "document.querySelector('#wins .wb .confirm .cq').textContent.startsWith(window.paapeosShell.T.net.pause_filtering.split('{')[0])",
    );
    browser.nothing_went_wrong("a network action's question");

    // A finished task's notice opens the task.
    let list = ask(browser, "GET", "/api/v1/tasks", "undefined");
    let first = list["tasks"]
        .as_array()
        .and_then(|tasks| tasks.last())
        .and_then(|task| task["id"].as_u64())
        .unwrap_or_else(|| panic!("a task: {list}"));
    let detail = ask(
        browser,
        "GET",
        &format!("/api/v1/tasks/{first}"),
        "undefined",
    );
    let task = &detail["task"];
    let request = serde_json::json!({
        "name": "walk-notice",
        "kind": task["kind"],
        "profile": task["profile"],
        "spec": task["spec"],
        "requirements": task["requirements"],
    });
    let sent = ask(browser, "POST", "/api/v1/tasks", &request.to_string());
    // Both the lab's task and this one: the bell is read once, when opened.
    let second = sent["task"]["id"].as_u64().or_else(|| sent["id"].as_u64());
    let second = second.unwrap_or_else(|| panic!("the task sent: {sent}"));
    eventually("the notice of the finished task", || {
        let told = ask(
            browser,
            "GET",
            "/api/v1/notifications?limit=20",
            "undefined",
        );
        told["notifications"]
            .as_array()?
            .iter()
            .any(|n| n["event"]["kind"] == "task_finished" && n["event"]["task"] == second)
            .then_some(())
    });
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.click("the bell", "#b-bell");
    // In the reader's language, whatever the browser's is.
    let notice = format!(
        "[...document.querySelectorAll('#layers button.n')].find(b => b.querySelector('.tx').textContent.startsWith(window.paapeosShell.T.task_finished.replace('{{task}}', '{second}')))"
    );
    browser.wait_for("a notice that leads to its task", &notice);
    browser.shot("blocks-notices");
    browser.eval(&format!("{notice}.click()"));
    browser.wait_for(
        "the task's window",
        "document.querySelector('#wins .wb .scr') && document.querySelector('#wins .wb').textContent.includes('walk-notice')",
    );
    browser.nothing_went_wrong("a notice that leads somewhere");

    walk_choices(browser, base);
    walk_app_buttons(browser, base);
    walk_as_a_program(browser, base, token);
}

/// From the bell's foot to the switches of what to be told of, in Settings, on
/// a phone too: each subject has its switch, and what is pressed is kept at
/// once. The place of the notices has the news first and the same switches.
fn walk_choices(browser: &mut Browser, base: &str) {
    for (phone, topic, name) in [
        (false, "attention", "Maintenance"),
        (true, "media", "Films and series"),
    ] {
        let (width, height) = if phone { (390, 844) } else { (1440, 900) };
        browser.emulate(width, height, phone, true);
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        browser.click("the bell", "#b-bell");
        browser.wait_for(
            "a notice, and the way to the choices",
            "document.querySelector('#layers .nl .n') && document.querySelector('#layers .nts>div>.lnk')",
        );
        browser.click("choosing what to be told", "#layers .nts>div>.lnk");
        // The switch of the subject, by the name that stands beside it.
        let switch = format!(
            "[...document.querySelectorAll('#wins .wb .tgb')].find(b => document.getElementById(b.getAttribute('aria-labelledby'))?.textContent === '{name}')"
        );
        browser.wait_for(
            "the choices in Settings",
            &format!("document.querySelector('#wins .cfg .tgs') && {switch}"),
        );
        browser.wait_for("the window at rest", AT_REST);
        browser.shot(if phone {
            "blocks-choices-phone"
        } else {
            "blocks-choices"
        });
        assert_eq!(
            browser.eval("[...document.querySelectorAll('#wins .tgb')].every(b => b.getAttribute('role') === 'switch' && ['true', 'false'].includes(b.getAttribute('aria-checked')) \
                 && document.getElementById(b.getAttribute('aria-labelledby')).textContent.trim() !== '' && b.getBoundingClientRect().height >= 43.5)"),
            true,
            "a subject without its switch, its name or room for a finger"
        );
        // What is pressed is sent as it is: there is nothing to save.
        assert_eq!(
            browser.eval(
                "document.querySelectorAll('#wins .blk:has(.tgs) button[type=submit]').length"
            ),
            0,
            "a button that saves beside the switches"
        );
        assert_eq!(
            browser.eval(&format!("{switch}.getAttribute('aria-checked')")),
            "false",
            "{topic}"
        );
        browser.eval(&format!(
            "(b => {{ b.scrollIntoView({{ block: 'center' }}); b.click(); }})({switch})"
        ));
        eventually("the choice kept", || {
            let kept = ask(
                browser,
                "GET",
                "/api/v1/notifications/subscriptions",
                "undefined",
            );
            let kept = kept["topics"].as_array()?.clone();
            (kept.contains(&topic.into()) && kept.contains(&"tasks".into())).then_some(())
        });
        browser.shot(if phone {
            "blocks-chosen-phone"
        } else {
            "blocks-chosen"
        });
        // The place of the notices: the news, then the same choices as kept.
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        // Looked at in the bell, what is new is read.
        browser.click("the bell", "#b-bell");
        browser.wait_for("the notices", "document.querySelector('#layers .nl .n')");
        eventually("what was shown is read", || {
            let new = "/api/v1/notifications?unread=true&limit=1";
            let left = ask(browser, "GET", new, "undefined");
            left["notifications"].as_array()?.is_empty().then_some(())
        });
        browser.key("Escape", 27, 0);
        open_window(browser, "place:notifications");
        browser.wait_for(
            "the news and the choices",
            &format!(
                "document.querySelector('#wins .c-news .card .ct') && {switch}?.getAttribute('aria-checked') === 'true'"
            ),
        );
        assert_eq!(
            browser.eval("!!(document.querySelector('#wins .c-news').compareDocumentPosition(document.querySelector('#wins .tgs')) & Node.DOCUMENT_POSITION_FOLLOWING)"),
            true,
            "the choices before the news"
        );
        // What is shown is read already, so nothing asks to mark it.
        assert_eq!(
            browser.eval("[...document.querySelectorAll('#wins .btn')].filter(b => b.textContent.trim() === 'Mark all as read').length"),
            0,
            "a button to mark what was read"
        );
        browser.shot(if phone {
            "blocks-news-phone"
        } else {
            "blocks-news"
        });
        browser.nothing_went_wrong("choosing what to be told");
    }
    browser.emulate(1440, 900, false, false);
}

/// An app's own button, in the window of its section: whose it is, its
/// question, what the app says once it ran, and the row gone.
fn walk_app_buttons(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "module:apps");
    let row = "[...document.querySelectorAll('#wins .wb tr')].find(r => r.textContent.includes('recipes.example.org'))";
    browser.wait_for("the app's row", row);
    assert_eq!(
        browser.eval(&format!(
            "{row}.querySelector('td button').textContent.trim()"
        )),
        "Remove"
    );
    assert_eq!(
        browser.eval("[...document.querySelectorAll('#wins .wb .tw')].some(t => t.getAttribute('aria-label') === 'Bookmarks: Addresses')"),
        true,
        "the table does not say whose it is"
    );
    browser.eval(&format!("{row}.querySelector('td button').click()"));
    browser.wait_for(
        "the question, with the app's name",
        "document.querySelector('#wins .wb .confirm .cq').textContent === 'Bookmarks: Remove Recipes?'",
    );
    browser.shot("blocks-app-button");
    browser.click("the answer yes", "#wins .wb .confirm .btn.danger");
    browser.wait_for(
        "the app's own sentence",
        "document.querySelector('#toast.on') && document.querySelector('#toast').textContent === 'Recipes was removed'",
    );
    browser.wait_for("the row gone", &format!("!({row})"));
    browser.nothing_went_wrong("an app's button");
    walk_app_form(browser);
}

/// An app's own form, below its table: whose it is, its question, what is
/// wrong beside the field, and the new row once it is right.
fn walk_app_form(browser: &mut Browser) {
    let form = "document.querySelector('#wins .wb .frm')";
    let press = "#wins .wb .frm button[type='submit']";
    let write = |name: &str, value: &str| {
        format!(
            "(() => {{ const i = {form}.querySelector('[name=\"{name}\"]'); i.value = '{value}'; \
             i.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
        )
    };
    browser.wait_for(
        "the app's form",
        "[...document.querySelectorAll('#wins .wb .blk')].some(b => b.querySelector('.frm') && b.textContent.includes('Bookmarks: Add a bookmark'))",
    );
    browser.eval(&write("p.title", "Maps"));
    let asked = "document.querySelector('#wins .wb .confirm .cq')";
    let yes = "#wins .wb .confirm .btn.acc";
    browser.click("the form's button", press);
    browser.wait_for(
        "the form's question",
        &format!("{asked} && {asked}.textContent.startsWith('Bookmarks: ')"),
    );
    // Pressed again, it is asked once.
    browser.click("the form's button again", press);
    assert_eq!(
        browser.eval("document.querySelectorAll('#wins .wb .confirm').length"),
        1
    );
    browser.shot("blocks-app-form");
    browser.click("yes, with a field left empty", yes);
    browser.wait_for(
        "what is wrong, beside its field",
        &format!("{form} && {form}.querySelector('[name=\"p.url\"][aria-invalid]') && {form}.querySelector('[name=\"p.title\"]').value === 'Maps'"),
    );
    browser.eval(&write("p.url", "https://maps.example.org/"));
    browser.click("the form's button, filled in", press);
    browser.wait_for("the question again", asked);
    browser.click("yes", yes);
    browser.wait_for(
        "what the app said of it",
        "document.querySelector('#toast.on') && document.querySelector('#toast').textContent === 'Maps was added'",
    );
    browser.wait_for(
        "the new row, on the screen the form was on",
        "[...document.querySelectorAll('#wins .wb tr')].some(r => r.textContent.includes('maps.example.org'))",
    );
    browser.only_this_went_wrong("an app's form", "422");
}

/// The page opened as the desktop application's proxy does: a bearer
/// credential and no cookie.
fn walk_as_a_program(browser: &mut Browser, base: &str, token: &str) {
    browser.forget();
    browser.call(
        "Network.setBypassServiceWorker",
        serde_json::json!({"bypass": true}),
    );
    browser.call(
        "Network.setExtraHTTPHeaders",
        serde_json::json!({"headers": {"Authorization": format!("Bearer {token}")}}),
    );
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.wait_for(
        "the page of a program",
        "document.querySelector('meta[name=\"paapeos-bearer\"]')",
    );
    open_window(browser, "section:home");
    let switch = "[...document.querySelectorAll('#wins .wb td button')].find(b => (b.getAttribute('aria-label') || '').endsWith('Kitchen light'))";
    browser.wait_for("a light's button", switch);
    browser.eval(&format!("{switch}.click()"));
    // It ran where the person is: a sentence, and no notice over the window.
    browser.wait_for(
        "what the command said",
        "document.querySelector('#toast.on') && document.querySelector('#toast').textContent !== ''",
    );
    browser.wait_for(
        "the same window",
        "document.querySelector('#wins .wb td button') && !document.querySelector('#wins .wb .notice.t-good')",
    );
    browser.nothing_went_wrong("a command of a page without a cookie");

    // A command sent while the window is being read again: what is read may
    // be from before it, so it is read once more.
    browser.eval(
        "(() => { const real = window.fetch; window.readings = 0; window.held = []; window.fetch = (path, options) => { if (!String(path).endsWith('/sections/home/screen')) return real(path, options); window.readings += 1; return window.readings === 1 ? new Promise(go => window.held.push(go)).then(() => real(path, options)) : real(path, options); }; })()",
    );
    let sent = "performance.getEntriesByType('resource').filter(e => e.name.endsWith('/api/v1/commands')).length";
    let before = browser.eval(sent);
    browser.eval(&format!("{switch}.click()"));
    browser.wait_for("the window being read", "window.readings === 1");
    // One that asks first gives the focus back to its button.
    let asks = "[...document.querySelectorAll('#wins .wb td button')].find(b => (b.getAttribute('aria-label') || '').endsWith('Front door'))";
    browser.eval(&format!("{asks}.click()"));
    browser.click("the answer yes", "#wins .wb .confirm .btn.danger");
    assert_eq!(
        browser.eval(&format!("document.activeElement === {asks}")),
        true,
        "the focus was lost with the question"
    );
    browser.wait_for("both commands", &format!("{sent} === {before} + 2"));
    std::thread::sleep(Duration::from_millis(300));
    browser.eval("window.held.forEach(go => go())");
    browser.wait_for("a second reading", "window.readings === 2");
    assert_eq!(
        browser.eval("performance.now() - performance.getEntriesByType('resource').filter(e => e.name.endsWith('/api/v1/commands')).pop().responseEnd < 10000"),
        true,
        "the second reading was only the one of every 30 seconds"
    );
    browser.nothing_went_wrong("two commands at once");

    // With neither a session nor a credential, nothing is sent.
    let before = browser.eval(sent);
    browser.eval("window.paapeosShell.bearer = false; window.paapeosShell.csrf = ''; document.querySelector('#toast').textContent = ''");
    browser.eval(&format!("{switch}.click()"));
    browser.wait_for(
        "the refusal to send",
        "document.querySelector('#toast').textContent !== ''",
    );
    assert_eq!(browser.eval(sent), before, "a command was sent");
    // Without the credential its page would be refused too.
    browser.leave();
    browser.call(
        "Network.setExtraHTTPHeaders",
        serde_json::json!({"headers": {}}),
    );
    browser.call(
        "Network.setBypassServiceWorker",
        serde_json::json!({"bypass": false}),
    );
}

/// The bookmarks example, running, with bookmarks added today and on the
/// days before.
struct Bookmarks {
    _app: example_app::Running,
    dir: test_dir::TestDir,
    authority: String,
    /// The day, in UTC and counted since 1970, the last one was added on.
    last: u64,
    _port: Port,
}

fn bookmarks() -> Bookmarks {
    let dir = test_dir::TestDir::new("paapeos-shell-bookmarks-");
    let source = example_app::root().join("examples/apps/bookmarks");
    let binary = example_app::build(&source, &dir.path().join("build"), "bookmarks");
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    let items: Vec<serde_json::Value> = [0u64, 1, 1, 3, 8, 8, 8]
        .iter()
        .enumerate()
        .map(|(n, days)| {
            serde_json::json!({
                "title": format!("Page {n}"),
                "url": format!("https://example.org/{n}"),
                "added": today - days * 86_400,
            })
        })
        .collect();
    let file = dir.path().join("bookmarks.json");
    std::fs::write(&file, serde_json::Value::from(items).to_string()).expect("written");
    let port = Port::free();
    let authority = port.authority();
    let app = example_app::run_bookmarks(&binary, &authority, &dir.path().join("secret"), &file);
    eventually("the app", || TcpStream::connect(&authority).ok());
    Bookmarks {
        _app: app,
        dir,
        authority,
        last: today / 86_400,
        _port: port,
    }
}

/// What a person gives an app without typing a format, at 360 by 640: a choice
/// as buttons, a day, a measure on a ruler moved by the keys, and a picture,
/// which comes back covered. In Portuguese, as the walk before left it.
fn walk_fields(browser: &mut Browser, base: &str, app: &Bookmarks, since: Instant) {
    // One person's actions are counted by the minute, and the walks before
    // this one took of theirs.
    std::thread::sleep(Duration::from_secs(61).saturating_sub(since.elapsed()));
    browser.emulate(360, 640, true, false);
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "module:apps");
    let form = |field: &str| {
        format!("document.querySelector('#wins .wb [name=\"p.{field}\"]')?.closest('form')")
    };
    let plan = form("folder");
    browser.wait_for(
        "the form with a ruler",
        &format!("{plan}?.querySelector('.rul')"),
    );
    let see = |browser: &mut Browser, of: &str| {
        browser.eval(&format!("({of}).scrollIntoView({{ block: 'center' }})"));
        std::thread::sleep(Duration::from_millis(200));
    };
    let holds = |browser: &mut Browser, what: &str, condition: &str| {
        assert_eq!(browser.eval(condition), true, "{what}: {condition}");
    };

    // Two to a row, one pressed at a time.
    let choices = format!("{plan}.querySelectorAll('.pick label')");
    holds(
        browser,
        "the choices are buttons, two to a row",
        &format!(
            "(l => l.length === 3 && l[0].getBoundingClientRect().top === l[1].getBoundingClientRect().top \
             && l[2].getBoundingClientRect().top > l[1].getBoundingClientRect().top \
             && l[1].textContent === 'Estudo' && l[0].getBoundingClientRect().height >= 56)([...{choices}])"
        ),
    );
    see(browser, &format!("{choices}[1]"));
    tap_on(browser, &format!("{choices}[1]"));
    holds(
        browser,
        "the one touched is chosen",
        &format!("{plan}.querySelector('.pick :checked').value === 'study'"),
    );
    browser.eval(&format!(
        "(d => {{ d.value = '2027-01-31'; d.dispatchEvent(new Event('input', {{ bubbles: true }})); }})({plan}.querySelector('[type=date]'))"
    ));

    // The ruler starts at the last value, and the keys move it.
    let ruler = format!("{plan}.querySelector('[role=slider]')");
    browser.eval(&format!("{ruler}.focus()"));
    for (key, code, value) in [
        ("ArrowRight", 39, "35"),
        ("PageUp", 33, "85"),
        ("PageDown", 34, "35"),
        ("End", 35, "600"),
        ("ArrowRight", 39, "600"),
        ("Home", 36, "0"),
        ("ArrowUp", 38, "5"),
    ] {
        browser.key(key, code, 0);
        holds(
            browser,
            key,
            &format!("{ruler}.getAttribute('aria-valuetext') === '{value} min' && {ruler}.getAttribute('aria-valuenow') === '{value}'"),
        );
    }
    for _ in 0..8 {
        browser.key("ArrowRight", 39, 0);
    }
    holds(
        browser,
        "the ruler fills the field and sends nothing",
        &format!("{plan}.querySelector('[name=\"p.minutes\"]').value === '45' && !document.querySelector('#wins .wb .confirm')"),
    );
    see(browser, &ruler);
    browser.shot("360-fields-ruler");
    let send = |browser: &mut Browser, form: &str| {
        let press = format!("{form}.querySelector('button[type=submit]')");
        see(browser, &press);
        std::thread::sleep(Duration::from_millis(1100));
        tap_on(browser, &press);
        let yes = "document.querySelector('#wins .wb .confirm .btn.acc')";
        browser.wait_for("the question", yes);
        see(browser, yes);
        tap_on(browser, yes);
    };
    // A mark of thousands is refused, and what was typed is still there.
    let price = format!("{plan}.querySelector('[name=\"p.price\"]')");
    browser.eval(&format!("{price}.focus()"));
    browser.type_text("1.234,5");
    send(browser, &plan);
    browser.wait_for(
        "why the number was refused",
        &format!("{price}?.closest('.fl').querySelector('.err')?.textContent === 'Escreva o número sem separador de milhar.'"),
    );
    holds(
        browser,
        "the number as it was typed, and the measure that was set",
        &format!("{price}.value === '1.234,5' && {plan}.querySelector('[name=\"p.minutes\"]').value === '45'"),
    );
    browser.only_this_went_wrong("a number with a mark of thousands", "422");
    browser.eval(&format!("{price}.focus(); {price}.select()"));
    browser.type_text("12,5");
    see(browser, &price);
    browser.shot("360-fields-numbers");
    send(browser, &plan);
    browser.wait_for(
        "the plan, as it was given",
        "[...document.querySelectorAll('#wins .wb .card')].some(c => c.textContent.includes('45 min') && c.textContent.includes('12.5 EUR') && c.textContent.includes('Estudo'))",
    );
    browser.nothing_went_wrong("a plan saved");

    // A file is sent when it is chosen, and says so.
    let cover = form("bookmark");
    holds(
        browser,
        "nine bookmarks are a list",
        &format!("{cover}.querySelectorAll('select[name=\"p.bookmark\"] option:not([value=\"\"])').length === 9"),
    );
    // A browser reads no file whose path has a step up.
    let picture = app.dir.path().join("cover.png");
    let icon = example_app::root().join("crates/paapeos-web/assets/icon-192.png");
    std::fs::copy(icon, &picture).expect("a picture");
    browser.eval(&format!(
        "(f => {{ (s => {{ s.value = [...s.options].find(o => o.textContent === 'Page 0').value; }})(f.querySelector('[name=\"p.bookmark\"]')); f.querySelector('[name=\"p.private\"][value=true]').click(); \
         f.querySelector('[type=file]').setAttribute('data-walk', 'file'); }})({cover})"
    ));
    let choose = |browser: &mut Browser, path: &Path| {
        let document = browser.call("DOM.getDocument", serde_json::json!({}));
        let found = browser.call(
            "DOM.querySelector",
            serde_json::json!({ "nodeId": document["root"]["nodeId"], "selector": "[data-walk=file]" }),
        );
        browser.call(
            "DOM.setFileInputFiles",
            serde_json::json!({ "nodeId": found["nodeId"], "files": [path.to_string_lossy()] }),
        );
    };
    // A page that calls itself a picture.
    let page = app.dir.path().join("cat.png");
    std::fs::write(&page, "<html>").expect("written");
    choose(browser, &page);
    browser.wait_for(
        "why it was refused, beside the field",
        &format!("{cover}.querySelector('.fbox .err').textContent === 'Este arquivo não é aceito. Aceitos: imagem.'"),
    );
    browser.only_this_went_wrong("a page sent as a picture", "415");
    choose(browser, &picture);
    // The state, or why not: a failure here says which.
    let said = format!(
        "((f, w) => f.textContent.trim() && f.textContent !== 'Enviando o arquivo.' ? f.textContent : w.hidden ? '' : w.textContent)\
         ({cover}.querySelector('.fbox [role=status]'), {cover}.querySelector('.fbox .err'))"
    );
    browser.wait_for("how the file went", &said);
    assert_eq!(browser.eval(&said), "Arquivo recebido.");
    holds(
        browser,
        "the form can be sent",
        &format!("!{cover}.querySelector('[type=submit]').disabled"),
    );
    see(browser, &format!("{cover}.querySelector('.fbox')"));
    browser.shot("360-fields-file");
    send(browser, &cover);

    // Nothing of a private picture is asked for before somebody presses it.
    let covered = "document.querySelector('#wins .wb .covb')";
    browser.wait_for("the covered picture", covered);
    see(browser, covered);
    browser.shot("360-picture-covered");
    holds(
        browser,
        "it is named, and not in the page",
        &format!("{covered}.getAttribute('aria-label') === 'Imagem coberta: Capa de Page 0' && !document.querySelector('#wins .wb .cov img') && !performance.getEntriesByType('resource').some(e => e.name.includes('/pictures/'))"),
    );
    browser.eval(&format!("{covered}.focus()"));
    browser.enter();
    browser.wait_for(
        "the picture",
        "(i => i && i.complete && i.naturalWidth === 192 && i.alt === 'Capa de Page 0')(document.querySelector('#wins .wb .cov img'))",
    );
    browser.shot("360-picture-shown");
    holds(
        browser,
        "the focus is on what covers it",
        "document.activeElement.textContent === 'Cobrir'",
    );
    browser.enter();
    browser.wait_for(
        "covered again",
        &format!("{covered} && !document.querySelector('#wins .wb .cov img')"),
    );
    browser.nothing_went_wrong("a picture sent and shown");
}

/// The app is installed, and the chart of its screen is drawn in the window
/// of its section, with its numbers in words.
fn walk_chart(browser: &mut Browser, base: &str, token: &str, app: &Bookmarks) {
    browser.emulate(1440, 900, false, false);
    // The last walk left the page without its session.
    sign_in(browser, base, token);
    home(browser);
    // It takes the place of the lab's app, which answers in its name.
    ask(
        browser,
        "DELETE",
        "/api/v1/apps/installed/bookmarks",
        "null",
    );
    let installed = ask(
        browser,
        "POST",
        "/api/v1/apps/installed",
        &format!(
            "{{endpoint: 'http://{}', grants: {{ actions: ['add', 'remove', 'plan', 'cover', 'import'] }}}}",
            app.authority
        ),
    );
    let secret = installed["secret"]
        .as_str()
        .unwrap_or_else(|| panic!("the app was not installed: {installed}"));
    std::fs::write(app.dir.path().join("secret"), secret).expect("the app's secret");
    for (size, width, height, phone) in [("desktop", 1440, 900, false), ("phone", 390, 844, true)] {
        browser.emulate(width, height, phone, false);
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, "module:apps");
        // Three on the fullest day, in any language, and today what was added
        // today: one, until the day turns with the window open. The day is the
        // one in UTC, which is written under the chart.
        browser.wait_for(
            "the chart of the bookmarks and its words, as they are today",
            &format!(
                "(chart => {{ const now = Date.now(), last = Math.floor(now / 864e5) === {} ? '1' : '0'; \
                   return chart?.querySelector('svg.plot.bars path.ser0')?.getAttribute('d') \
                     && /\\D (\\d+), .+ 3\\.$/.exec(chart.parentElement.querySelector('.chart + p.note')?.textContent)?.[1] === last \
                     && (() => {{ const d = new Date(new Date(now).toISOString().slice(0, 10) + 'T00:00:00Z'), lang = document.documentElement.lang || 'en'; const t = new Intl.DateTimeFormat(lang, {{ hour: '2-digit', minute: '2-digit' }}).format(d), diff = now - d.getTime(); const label = diff >= 0 && diff < 3600000 ? new Intl.RelativeTimeFormat(lang, {{ style: 'short' }}).format(-Math.max(1, Math.floor(diff / 60000)), 'minute') : d.toDateString() === new Date(now).toDateString() ? new Intl.RelativeTimeFormat(lang, {{ style: 'short', numeric: 'auto' }}).format(0, 'day') + ' ' + t : new Intl.DateTimeFormat(lang, {{ day: 'numeric', month: 'short' }}).format(d) + ' ' + t; return chart.querySelector('.chart-times span:last-child').textContent === label; }})(); }})\
                 (document.querySelector('.scr .chart'))",
                app.last
            ),
        );
        browser.eval("document.querySelector('.scr .chart').scrollIntoView({block: 'center'})");
        assert_eq!(
            // As styled, whatever the window is doing while it opens.
            browser.eval("(() => { const size = getComputedStyle(document.querySelector('.scr .chart svg')); return size.height === '150px' && parseFloat(size.width) > 250; })()"),
            true,
            "{size}: the drawing has no size"
        );
        browser.shot(&format!("{size}-chart"));
        browser.nothing_went_wrong(&format!("{size}: a chart"));
    }
}

/// Taps the middle of the element that `of`, a script, finds.
fn tap_on(browser: &mut Browser, of: &str) {
    let at = browser.eval(&format!(
        "(r => [r.left + r.width / 2, r.top + r.height / 2])({of}.getBoundingClientRect())"
    ));
    let (x, y) = (at[0].as_f64().expect("x"), at[1].as_f64().expect("y"));
    browser.tap(x, y);
}

/// What an app says at a glance (ADR 87), on a small phone in Portuguese: a
/// row has its mark and its value, a reader hears the mark by its name, the
/// board of days is also in words, and the chart has days and no instants.
fn walk_marks(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "module:apps");
    let row = "document.querySelector('#wins .wb .c-line .card')";
    browser.wait_for(
        "a row with its mark and its value",
        &format!(
            "{row}?.querySelector('svg.mk-todo') && {row}.querySelector('.vh').textContent === 'A fazer' && {row}.querySelector('.cv').textContent.includes('example.org')"
        ),
    );
    browser.wait_for(
        "the icon of a site",
        "document.querySelector('#wins .wb .c-line .ic.g-files svg path')",
    );
    let board = "document.querySelector('#wins .wb .dg')";
    let words = browser.eval(&format!(
        "{board}.closest('.blk').querySelector('p.note:last-child').textContent"
    ));
    let words = words.as_str().expect("the summary").to_owned();
    assert!(words.contains(" de 28 dias feitos, "), "{words}");
    let first =
        browser.eval("document.querySelector('#wins .wb .chart-times.each span').textContent");
    let first = first.as_str().expect("the first label").to_owned();
    let month = first.split_once(' ').map(|(_, month)| month);
    assert!(
        month
            .is_some_and(|month| "jan fev mar abr mai jun jul ago set out nov dez".contains(month)),
        "{first}"
    );
    let tree = browser.call("Accessibility.getFullAXTree", serde_json::json!({}));
    let tree = tree.to_string();
    for said in ["\"A fazer\"", words.as_str()] {
        assert!(
            tree.contains(said),
            "{said} is not in the tree a reader has"
        );
    }
    for (what, name) in [
        (row, "rows"),
        (board, "days"),
        (
            "document.querySelector('#wins .wb .chart-times.each')",
            "axis",
        ),
    ] {
        browser.eval(&format!("{what}.scrollIntoView({{ block: 'center' }})"));
        browser.shot(&format!("360-marks-{name}"));
    }
    assert_eq!(
        browser.eval("(b => b.scrollWidth <= b.clientWidth)(document.querySelector('#wins .wb'))"),
        true,
        "something is wider than the window"
    );
    browser.nothing_went_wrong("360: the marks of an app");

    // The screen a notice leads to holds the same rows, in a window and as a page.
    let opens = "[...document.querySelectorAll('#wins .wb [data-kind=app_screen]')].find(b => b.textContent.includes('Para ler'))";
    browser.wait_for("the row of the screen", opens);
    browser.eval(&format!("{opens}.click()"));
    // The seven it began with, and the two the walk of the form added.
    let marked = |list: &str| {
        format!(
            "[...document.querySelectorAll('{list}')].length === 9 && document.querySelector('{list}').textContent.startsWith('A fazer')"
        )
    };
    browser.wait_for(
        "the rows of the screen",
        &marked(".appw .place .c-line .card"),
    );
    browser.shot("360-marks-screen");
    for (width, phone) in [(360, true), (1280, false)] {
        browser.emulate(width, 800, phone, false);
        clear_windows(browser);
        browser.open(&format!("{base}/apps/bookmarks/screens/unread"));
        browser.wait_for("the rows of the page", &marked(".place-blocks .rows .card"));
        assert_eq!(sticking_out(browser), "", "at {width}");
        browser.shot(&format!("{width}-marks-page"));
        clear_windows(browser);
        browser.open(&format!("{base}/apps"));
        browser.wait_for(
            "the board of the page",
            "document.querySelector('table.days .day.done')",
        );
        assert_eq!(sticking_out(browser), "", "at {width}");
        browser.eval("document.querySelector('table.days').scrollIntoView({ block: 'center' })");
        browser.shot(&format!("{width}-marks-section"));
    }
    browser.nothing_went_wrong("the pages of the marks of an app");
}

/// What the app refuses is read under the field it names, in the window it
/// was sent from, with what was typed; corrected, it is saved. Then the same
/// on the page, without a script. In Portuguese, on a phone.
fn walk_form_answers(browser: &mut Browser, base: &str) {
    let refused = "O endereço deve começar com https:// ou http://.";
    let title = "Favoritos: Adicionar um favorito";
    clear_windows(browser);
    browser.open(&format!("{base}/lang/pt"));
    browser.wait_for(
        "the pages in Portuguese",
        "document.readyState === 'complete' && document.documentElement.lang.startsWith('pt')",
    );
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "module:apps");
    let form = "document.querySelector('#wins .wb .frm')";
    let field = |name: &str| format!("{form}.querySelector('[name=\"p.{name}\"]')");
    browser.wait_for(
        "the app's form",
        &format!("{form} && {form}.closest('.blk').textContent.includes('{title}')"),
    );
    let write = |browser: &mut Browser, name: &str, value: &str| {
        browser.eval(&format!("{0}.focus(); {0}.select()", field(name)));
        browser.type_text(value);
    };
    let send = |browser: &mut Browser| {
        let press = format!("{form}.querySelector('button[type=submit]')");
        browser.eval(&format!("{press}.scrollIntoView({{ block: 'center' }})"));
        // The rest after what was drawn anew is over.
        std::thread::sleep(Duration::from_millis(1100));
        tap_on(browser, &press);
        let yes = "document.querySelector('#wins .wb .confirm .btn.acc')";
        browser.wait_for("the question", yes);
        browser.eval(&format!("{yes}.scrollIntoView({{ block: 'center' }})"));
        tap_on(browser, yes);
    };
    write(browser, "title", "Mapas");
    write(browser, "url", "maps.example.org");
    send(browser);
    let url = field("url");
    browser.wait_for(
        "what the app said, under the field",
        &format!(
            "{url} && {url}.closest('.fl').querySelector('.err')?.textContent === '{refused}'"
        ),
    );
    browser.shot("360-form-refused");
    for (what, holds) in [
        (
            "the focus is there",
            format!("document.activeElement === {url}"),
        ),
        (
            "it is said to be invalid",
            format!("{url}.getAttribute('aria-invalid') === 'true'"),
        ),
        (
            "the address typed",
            format!("{url}.value === 'maps.example.org'"),
        ),
        (
            "the title typed",
            format!("{}.value === 'Mapas'", field("title")),
        ),
        (
            "the form's own title",
            format!("{form}.closest('.blk').textContent.includes('{title}')"),
        ),
        (
            "it is said once",
            format!("{form}.querySelectorAll('.err').length === 1"),
        ),
        (
            "the list above it",
            "!!document.querySelector('#wins .wb table')".to_string(),
        ),
        (
            "no operation's id",
            "!document.querySelector('#wins .wb').textContent.includes('op-')".to_string(),
        ),
        (
            "in sight",
            format!("(r => r.top >= 0 && r.bottom <= innerHeight)({url}.getBoundingClientRect())"),
        ),
    ] {
        assert_eq!(browser.eval(&holds), true, "{what}: {holds}");
    }
    write(browser, "url", "https://maps.example.org/");
    send(browser);
    let height = format!("{form}.querySelector('button[type=submit]').getBoundingClientRect().top");
    let before = browser.eval(&height).as_f64().expect("a height");
    browser.wait_for(
        "what the app said of it",
        "document.querySelector('#toast.on')?.textContent === 'Mapas foi adicionado'",
    );
    browser.wait_for(
        "the new row",
        "[...document.querySelectorAll('#wins .wb tr')].some(r => r.textContent.includes('maps.example.org'))",
    );
    // A row more above it, and its button is where it was pressed.
    let after = browser.eval(&height).as_f64().expect("a height");
    assert!(
        (after - before).abs() < 4.0,
        "the form's button went from {before} to {after}"
    );
    browser.only_this_went_wrong("a form that the app refused", "422");

    // The page, as a browser that runs no script shows it.
    browser.call(
        "Emulation.setScriptExecutionDisabled",
        serde_json::json!({ "value": true }),
    );
    clear_windows(browser);
    browser.open(&format!("{base}/apps"));
    let form = "document.querySelector('form.form:has([name=\"p.url\"])')";
    let fill = |browser: &mut Browser, title: &str, url: &str| {
        browser.wait_for(
            "the page's form",
            &format!("document.readyState === 'complete' && {form}"),
        );
        browser.eval(&format!(
            "(f => {{ f.querySelector('[name=\"p.title\"]').value = '{title}'; \
             f.querySelector('[name=\"p.url\"]').value = '{url}'; \
             f.querySelector('details.confirm').open = true; \
             f.querySelector('.confirm-pop button').click(); }})({form})"
        ));
    };
    fill(browser, "Receitas", "recipes.example.org");
    let url = format!("{form}.querySelector('[name=\"p.url\"]')");
    // The browser gives the field the cursor when it first draws the page,
    // which may be after its words are there.
    browser.wait_for(
        "what the app said, under the field of the page, and the cursor in it",
        &format!("{form} && {url}.closest('.field').querySelector('.field-error')?.textContent.trim() === '{refused}' && document.activeElement === {url}"),
    );
    browser.shot("360-page-refused");
    for (what, holds) in [
        (
            "the focus is there",
            format!("document.activeElement === {url}"),
        ),
        (
            "the address typed",
            format!("{url}.value === 'recipes.example.org'"),
        ),
        (
            "the form's own title",
            format!("{form}.closest('section').textContent.includes('{title}')"),
        ),
        (
            "no operation's id",
            "!document.querySelector('main').textContent.includes('op-')".to_string(),
        ),
    ] {
        assert_eq!(browser.eval(&holds), true, "{what}: {holds}");
    }
    fill(browser, "Receitas", "https://recipes.example.org/");
    browser.wait_for(
        "the new row on the page it was sent from",
        "location.pathname === '/apps' && [...document.querySelectorAll('tr')].some(r => r.textContent.includes('recipes.example.org'))",
    );
    browser.only_this_went_wrong("a page's form that the app refused", "422");
    browser.call(
        "Emulation.setScriptExecutionDisabled",
        serde_json::json!({ "value": false }),
    );
}

/// A row that opens under itself, while another above it closes, stays at
/// its height under the finger: found by its command, or by its first cell
/// when the command is another one now.
fn walk_kept_height(browser: &mut Browser, base: &str) {
    for toggles in [true, false] {
        clear_windows(browser);
        browser.open(&format!("{base}/shell?toggles={toggles}"));
        home(browser);
        browser.eval(&format!(
            "(() => {{ const real = window.fetch; window.ran = []; window.opened = 'Row 3'; \
             const answer = body => Promise.resolve(new Response(JSON.stringify(body), {{ headers: {{ 'content-type': 'application/json' }} }})); \
             const text = t => ({{ type: 'text', text: t }}); \
             const row = id => {{ const shut = window.opened !== id; \
               const press = {{ type: 'command', label: shut ? 'Open' : 'Close', command: {{ action: 'call', id: 'app.todo.' + ({toggles} || shut ? 'open' : 'close'), arguments: {{ id }} }} }}; \
               return [[text(id), press], ...(shut ? [] : [1, 2, 3, 4, 5, 6].map(n => [text('Part ' + n), text('')]))]; }}; \
             const list = () => ({{ title: 'Rows', blocks: [{{ type: 'table', title: '', columns: [{{ label: 'What' }}, {{ label: '' }}], \
               rows: Array.from({{ length: 30 }}, (_, n) => row('Row ' + (n + 1))).flat() }}] }}); \
             window.fetch = (path, options) => {{ \
               if (String(path).endsWith('/sections/home/screen')) return answer(list()); \
               if (!String(path).endsWith('/api/v1/commands')) return real(path, options); \
               const id = JSON.parse(options.body).command.arguments.id; \
               window.ran.push(id); window.opened = id; \
               return answer({{ outcome: 'screen', screen: {{ title: 'Done', blocks: [{{ type: 'notice', tone: 'good', title: '', text: 'Done' }}] }} }}); }}; }})()"
        ));
        open_window(browser, "section:home");
        let row = "[...document.querySelectorAll('#wins .wb tbody tr')].find(r => r.cells[0].textContent === 'Row 12')";
        browser.wait_for("the rows", row);
        browser.wait_for("the window at rest", AT_REST);
        browser.eval(&format!("{row}.scrollIntoView({{ block: 'center' }})"));
        std::thread::sleep(Duration::from_millis(1100));
        let top = format!("{row}.getBoundingClientRect().top");
        let before = browser.eval(&top).as_f64().expect("a height");
        let button = format!("{row}.querySelector('button')");
        tap_on(browser, &button);
        browser.wait_for(
            "the row opened, and the other one closed",
            &format!("window.opened === 'Row 12' && {row}.nextElementSibling.cells[0].textContent === 'Part 1' && document.querySelectorAll('#wins .wb tbody tr').length === 36"),
        );
        let after = browser.eval(&top).as_f64().expect("a height");
        assert!(
            (after - before).abs() < 4.0,
            "toggles {toggles}: the row went from {before} to {after}"
        );
        assert_eq!(
            browser.eval(&format!("document.activeElement === {button}")),
            true,
            "toggles {toggles}: the focus left the row"
        );
        if !toggles {
            // Another command under the finger: the second tap sends none.
            tap_on(browser, &button);
            assert_eq!(browser.eval("window.ran.join()"), "Row 12");
        }
        browser.nothing_went_wrong("a row that opens under itself");
    }
}

/// A row that goes away when it is pressed leaves the scroll where it was,
/// also when another one has its first cell; and a form sent back about a
/// yes or no has the focus on the answer that was given.
fn walk_gone_and_yes_or_no(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval(
        "(() => { const real = window.fetch; let gone = false; \
         const answer = (body, status = 200) => Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } })); \
         const call = (id, args) => ({ action: 'call', id: 'app.todo.' + id, arguments: args }); \
         const row = n => [{ type: 'text', text: n === 2 || n === 20 ? 'Rent' : 'Row ' + n }, { type: 'command', label: 'Pay ' + n, command: call('pay', { n }) }]; \
         const form = error => ({ type: 'form', title: 'Weekly', command: call('plan', {}), submit: 'Send', \
           fields: [{ name: 'p.weekly', label: 'Weekly', kind: { type: 'choice', options: [{ value: 'yes', label: 'Yes' }, { value: 'no', label: 'No' }] }, value: 'no', required: true, error }] }); \
         window.fetch = (path, options) => { \
           if (String(path).endsWith('/sections/home/screen')) return answer({ title: 'Rows', blocks: [ \
             { type: 'table', title: '', columns: [{ label: 'What' }, { label: '' }], rows: Array.from({ length: 30 }, (_, n) => n + 1).filter(n => !gone || n !== 20).map(row) }, form() ] }); \
           if (!String(path).endsWith('/api/v1/commands')) return real(path, options); \
           if (JSON.parse(options.body).command.id.endsWith('plan')) return answer({ outcome: 'screen', screen: { title: 'Todo', blocks: [form('Not weekly')] } }, 422); \
           gone = true; \
           return answer({ outcome: 'screen', screen: { title: 'Done', blocks: [{ type: 'notice', tone: 'good', title: '', text: 'Done' }] } }); }; })()",
    );
    open_window(browser, "section:home");
    let pay = "[...document.querySelectorAll('#wins .wb td button')].find(b => b.textContent === 'Pay 20')";
    browser.wait_for("the rows", pay);
    browser.wait_for("the window at rest", AT_REST);
    browser.eval(&format!("{pay}.scrollIntoView({{ block: 'center' }})"));
    std::thread::sleep(Duration::from_millis(1100));
    let scroll = "document.querySelector('#wins .wb').scrollTop";
    let before = browser.eval(scroll).as_f64().expect("an offset");
    assert!(before > 100.0, "the list is longer than the screen");
    tap_on(browser, pay);
    browser.wait_for(
        "the row gone",
        "document.querySelectorAll('#wins .wb tbody tr').length === 29",
    );
    let after = browser.eval(scroll).as_f64().expect("an offset");
    assert!(
        (after - before).abs() < 4.0,
        "the list went from {before} to {after}"
    );
    browser.nothing_went_wrong("a row that goes away");

    let send = "document.querySelector('#wins .wb .frm button[type=submit]')";
    browser.eval(&format!("{send}.scrollIntoView({{ block: 'center' }})"));
    std::thread::sleep(Duration::from_millis(1100));
    tap_on(browser, send);
    browser.wait_for(
        "what was said of it",
        "document.querySelector('#wins .wb .frm .err')?.textContent === 'Not weekly'",
    );
    assert_eq!(
        browser.eval(
            "(a => a.name === 'p.weekly' && a.value === 'no' && a.checked)(document.activeElement)"
        ),
        true,
        "the focus is on the answer given"
    );
    browser.nothing_went_wrong("a yes or no that is refused");
}

#[test]
fn the_shell_walks_without_an_error_at_a_desktops_and_a_phones_size() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let app = bookmarks();
    let lab = Lab::start(Some(&app.authority));
    let mut browser = Browser::start(&chromium);

    let sizes = [
        ("desktop", 1440, 900, false),
        ("phone", 390, 844, true),
        ("landscape", 851, 393, true),
    ];
    let apps = ["diary-ana", "notes-bo"];
    for (who, (token, name)) in lab.members.iter().zip(["ana", "bo"]).enumerate() {
        sign_in(&mut browser, &lab.url, token);
        for (size, width, height, phone) in sizes {
            browser.emulate(width, height, phone, false);
            let size = format!("{size}-{name}");
            let (own, other) = (apps[who], apps[1 - who]);
            walk_member(&mut browser, &lab.url, &size, phone, own, other);
            if who == 0 {
                walk_titles(&mut browser, &lab.url, &size);
            }
        }
    }

    // Then the operator, everywhere.
    sign_in(&mut browser, &lab.url, &lab.token);
    for (size, width, height, phone) in sizes {
        browser.emulate(width, height, phone, false);
        walk_failures(&mut browser, &lab.url, size);
        walk_first_failures(&mut browser, &lab.url, size);
        walk_requests(&mut browser, &lab.url, size);
        walk_converter(&mut browser, &lab.url, size);
        walk_sending(&mut browser, &lab.url, size, &lab.token);
        walk_playing(&mut browser, &lab.url, size);
        for dark in [false, true] {
            browser.emulate(width, height, phone, dark);
            let name = format!("{size}-{}", if dark { "dark" } else { "light" });
            walk(&mut browser, &lab.url, &name, phone);
        }
    }
}

/// What stands inside the windows: the blocks, an app's screens, the ways
/// back, the forms and the figures, with a mouse and with a finger.
#[test]
fn what_the_windows_hold_answers_to_a_mouse_and_to_a_finger() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let app = bookmarks();
    let lab = Lab::start(Some(&app.authority));
    let mut browser = Browser::start(&chromium);
    browser.emulate(1440, 900, false, false);
    sign_in(&mut browser, &lab.url, &lab.token);
    arrange_by_hand(&mut browser, &lab.url);
    walk_blocks(&mut browser, &lab.url, &lab.token);
    walk_chart(&mut browser, &lab.url, &lab.token, &app);

    // What a finger does, after the walk that leaves a notice behind.
    browser.emulate(390, 844, true, false);
    sign_in(&mut browser, &lab.url, &lab.token);
    walk_back(&mut browser, &lab.url);
    walk_searches(&mut browser, &lab.url);
    walk_phone_enrolment(&mut browser, &lab.url);
    browser.emulate(360, 740, true, false);
    walk_double_tap(&mut browser, &lab.url);
    walk_kept_height(&mut browser, &lab.url);
    walk_gone_and_yes_or_no(&mut browser, &lab.url);
    let since = Instant::now();
    walk_form_answers(&mut browser, &lab.url);
    walk_fields(&mut browser, &lab.url, &app, since);
    browser.emulate(360, 640, true, false);
    walk_marks(&mut browser, &lab.url);
    walk_places(&mut browser, &lab.url);
    walk_results(&mut browser, &lab.url);
    walk_figure(&mut browser, &lab.url);
    walk_inside(&mut browser, &lab.url);
    walk_home(&mut browser, &lab.url);
}

/// A phone on its side is short: its open window takes the whole screen, with
/// the way back at the foot and the dock behind it.
#[test]
fn a_short_screen_keeps_the_phone_window_over_all_of_it() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(851, 393, true, true);
    sign_in(browser, &lab.url, &lab.token);
    clear_windows(browser);
    browser.open(&format!("{}/shell?settings#settings", lab.url));
    home(browser);
    browser.wait_for(
        "the list of Settings over the whole screen",
        "document.querySelector('#os.mobile') && document.querySelector('#wins .mapp .cfg[data-view=list] .side .sb')",
    );
    browser.wait_for("the window at rest", AT_REST);
    let layout = browser.eval(
        "(() => { const w = document.querySelector('#wins>.mapp').getBoundingClientRect(), \
           b = document.querySelector('#wins>.mapp>.pe .bk').getBoundingClientRect(), \
           p = document.elementFromPoint(innerWidth / 2, innerHeight - 6); \
           return [paapeosShell.phone(), \
             w.left >= 0 && w.top >= 0 && w.right <= innerWidth + 1 && w.bottom <= innerHeight + 1 \
               && w.width >= innerWidth - 1 && w.height >= innerHeight - 1, \
             b.top >= innerHeight * .6 && b.bottom <= innerHeight, \
             !!p && !!p.closest('.mapp')]; })()",
    );
    assert_eq!(
        layout,
        serde_json::json!([true, true, true, true]),
        "a short screen keeps the window of a phone"
    );
    browser.nothing_went_wrong("a short screen");
}

/// Opens the bookmarks app by its own icon, among all the apps, and waits for
/// its first place.
fn open_bookmarks(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.click("all the apps", "#dock [data-sys='launcher']");
    browser.click("the app's icon", "#layers [data-key='app:bookmarks']");
    browser.wait_for(
        "the first place of the app",
        "document.querySelector('.appw .pbar [aria-current=page]')?.textContent === 'Todos' && document.querySelector('.appw .place .c-row button.card')",
    );
}

/// The screens of an app's own (ADR 87), in Portuguese: from its icon to its
/// first place, the bar, a row that opens a detail, and the main button. On a
/// small phone, then on a computer, then with the keyboard alone, then
/// without a script.
fn walk_places(browser: &mut Browser, base: &str) {
    let row = |n: u32| {
        format!(
            "[...document.querySelectorAll('.appw .wb .c-row button.card')].find(b => b.textContent.includes('Page {n}'))"
        )
    };
    let sheet = "document.querySelector('.appw .psheet')";

    browser.emulate(360, 640, true, false);
    open_bookmarks(browser, base);
    browser.wait_for("the window at rest", AT_REST);
    browser.shot("360-app-place");
    let sits = browser.eval(
        "(() => { const m = document.querySelector('.appw .mainb').getBoundingClientRect(), b = document.querySelector('.appw .pbar').getBoundingClientRect(); \
         return [m.height >= 56, m.left >= 20 && m.right <= innerWidth - 20, m.bottom <= b.top, b.bottom <= innerHeight + 1, b.height >= 72]; })()",
    );
    assert_eq!(
        sits,
        serde_json::json!([true, true, true, true, true]),
        "the main button above the bar, both in the window"
    );
    assert_eq!(
        browser.eval("document.querySelector('.appw .pbar').getAttribute('aria-label')"),
        "Telas de Favoritos"
    );
    assert_eq!(
        browser.eval("document.querySelector('.appw .tt').textContent"),
        "Favoritos",
        "the window has the app's name"
    );
    tap_on(
        browser,
        "document.querySelectorAll('.appw .pbar button')[1]",
    );
    browser.wait_for(
        "the second place",
        "document.querySelector('.appw .pbar [aria-current=page]')?.textContent === 'Por site' && document.querySelector('.appw .c-row .cmt')",
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.shot("360-app-second-place");
    std::thread::sleep(Duration::from_millis(1100));
    tap_on(
        browser,
        "document.querySelectorAll('.appw .pbar button')[0]",
    );
    browser.wait_for("the first place again", &row(1));

    // A row opens a sheet over the list, which Esc and the system's back close.
    for by_back in [false, true] {
        browser.eval(&format!("{}.scrollIntoView({{ block: 'center' }})", row(1)));
        std::thread::sleep(Duration::from_millis(1100));
        tap_on(browser, &row(1));
        browser.wait_for(
            "the detail over the list",
            &format!("{sheet}?.textContent.includes('https://example.org/1')"),
        );
        assert_eq!(
            browser.eval(&format!(
                "[{sheet}.getAttribute('role'), {sheet}.getAttribute('aria-modal'), document.getElementById({sheet}.getAttribute('aria-labelledby')).textContent, \
                 {sheet}.contains(document.activeElement), document.querySelector('.appw>.wb').inert]"
            )),
            serde_json::json!(["dialog", "true", "Favorito", true, true])
        );
        browser.wait_for("the sheet at rest", AT_REST);
        if by_back {
            browser.eval("history.back()");
        } else {
            browser.shot("360-app-detail");
            browser.key("Escape", 27, 0);
        }
        browser.wait_for("the list again", &format!("!{sheet}"));
        browser.wait_for(
            "the focus on the row",
            &format!("document.activeElement === {}", row(1)),
        );
    }

    // The main button: it shows what is still to fill in, then asks and sends.
    let press = "document.querySelector('.appw .mainb')";
    std::thread::sleep(Duration::from_millis(1100));
    tap_on(browser, press);
    let title = "document.querySelector('.appw [name=\"p.title\"]')";
    browser.wait_for(
        "the field left empty",
        &format!("document.activeElement === {title}"),
    );
    browser.type_text("Manual");
    browser.eval("(() => { const u = document.querySelector('.appw [name=\"p.url\"]'); u.focus(); u.select(); })()");
    browser.type_text("https://manual.example.org/");
    tap_on(browser, press);
    browser.wait_for(
        "the question, by the button",
        "document.querySelector('.appw .pact .confirm .btn.acc')",
    );
    browser.shot("360-app-main-button");
    tap_on(
        browser,
        "document.querySelector('.appw .pact .confirm .btn.acc')",
    );
    browser.wait_for(
        "the new row",
        "[...document.querySelectorAll('.appw .c-row .ct')].some(t => t.textContent === 'Manual')",
    );
    browser.nothing_went_wrong("the places of an app on a phone");

    // A computer: the first detail is open beside the list.
    browser.emulate(1280, 800, false, false);
    open_bookmarks(browser, base);
    let panel = "document.querySelector('.appw .panel-in')";
    browser.wait_for(
        "the first detail beside the list",
        &format!("{panel}?.querySelector('.tw') && document.querySelector('.appw .c-row [aria-current=true]')"),
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.shot("1280-app-place");
    assert_eq!(
        browser.eval(&format!(
            "(() => {{ const p = {panel}.getBoundingClientRect(), l = document.querySelector('.appw .place').getBoundingClientRect(), b = document.querySelector('.appw .pbar').getBoundingClientRect(), h = document.querySelector('.appw .ph .h1').getBoundingClientRect(); \
             return [{panel}.getAttribute('role'), p.left >= l.right, Math.abs(p.top - l.top) < 40, b.left > h.right, {panel}.contains(document.activeElement)]; }})()"
        )),
        serde_json::json!(["region", true, true, true, false])
    );
    browser.eval(&format!("{}.focus()", row(2)));
    browser.enter();
    browser.wait_for(
        "another row takes its place",
        &format!("{panel}?.textContent.includes('https://example.org/2') && {}.getAttribute('aria-current') === 'true' && {panel}.contains(document.activeElement)", row(2)),
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the panel closed, and the focus on its row",
        &format!("!{panel} && document.activeElement === {}", row(2)),
    );

    // Two places asked for at once: the last one is drawn, and stays.
    browser.eval("document.querySelectorAll('.appw .pbar button').forEach((b, i, all) => all[1 - i].click())");
    browser.wait_for(
        "the last place asked for, with its first detail",
        &format!("{panel}?.querySelector('.tw') && document.querySelector('.appw .pbar [aria-current=page]')?.textContent === 'Todos' && document.querySelector('.appw .ph .h1').textContent === 'Todos'"),
    );
    browser.eval("document.querySelectorAll('.appw .pbar button').forEach(b => b.click())");
    browser.wait_for(
        "the other one, which has no detail",
        &format!("!{panel} && document.querySelector('.appw .pbar [aria-current=page]')?.textContent === 'Por site' && document.querySelector('.appw .ph .h1').textContent === 'Por site'"),
    );
    browser.eval("document.querySelectorAll('.appw .pbar button')[0].click()");
    browser.wait_for(
        "the first place again",
        &format!("{panel}?.querySelector('.tw')"),
    );
    browser.eval(&format!("{panel}.querySelector('.wc').click()"));
    browser.wait_for("the panel closed", &format!("!{panel}"));

    // With the keyboard alone, every place and the main button.
    browser.eval("document.querySelector('.appw').focus()");
    let mut reached = Vec::new();
    for _ in 0..40 {
        browser.key("Tab", 9, 0);
        let at = browser.eval("document.activeElement.textContent.trim()");
        reached.push(at.as_str().unwrap_or_default().to_owned());
    }
    for name in ["Todos", "Por site", "Adicionar um favorito"] {
        assert!(
            reached.iter().any(|at| at == name),
            "{name} is not reached: {reached:?}"
        );
    }
    browser.nothing_went_wrong("the places of an app on a computer");

    // The same place as a page.
    for (width, phone) in [(360, true), (1280, false)] {
        browser.emulate(width, 800, phone, false);
        clear_windows(browser);
        browser.open(&format!("{base}/apps/bookmarks/screens/all"));
        browser.wait_for(
            "the page of a place",
            "document.readyState === 'complete' && document.querySelector('.place-bar [aria-current=page]') && document.querySelector('.place-act')",
        );
        assert_eq!(sticking_out(browser), "", "at {width}");
        assert_eq!(
            browser.eval("(r => r.top >= 0 && r.bottom <= innerHeight)(document.querySelector('.place-act').getBoundingClientRect())"),
            true,
            "the main button is not in the window at {width}"
        );
        browser.shot(&format!("{width}-app-page"));
    }
    browser.nothing_went_wrong("the pages of an app");
}

/// What an app found, on telephones: a link, two values and an action each,
/// a search above them, and four places in the bar beside the way back. The
/// app itself is the example's, whose window it is; the answer is this one.
fn walk_results(browser: &mut Browser, base: &str) {
    let place = |screen: &str| serde_json::json!({ "kind": "app_screen", "app": "bookmarks", "screen": screen, "item": null });
    let places: Vec<_> = ["Pesquisar", "Favoritos", "Monitores", "Ajustes"]
        .iter()
        .enumerate()
        .map(|(i, title)| serde_json::json!({ "title": title, "target": place(["all", "sites", "third", "fourth"][i]), "current": i == 0 }))
        .collect();
    let call = |confirm: Option<&str>| serde_json::json!({ "action": "call", "id": "bookmarks.add", "params": {}, "confirm": confirm });
    let rows: Vec<_> = (1..=3)
        .map(|n| {
            serde_json::json!([
                { "type": "link", "text": format!("Monitor de 27 polegadas com suporte ajustável, modelo {n}"), "url": "https://example.org/item" },
                { "type": "text", "text": "R$ 1.299,90" },
                { "type": "text", "text": "loja de exemplo" },
                { "type": "command", "label": "Favoritar", "command": call(None) },
            ])
        })
        .collect();
    let screen = serde_json::json!({ "module": "apps", "title": "Pesquisar", "blocks": [
        { "type": "places", "app": "bookmarks", "name": "Favoritos", "icon": "apps", "section": "apps", "places": places },
        { "type": "form", "title": "O que procurar", "note": null, "submit": "Buscar", "error": null, "command": call(None),
          "fields": [{ "name": "q", "label": "Produto", "value": "monitor", "required": true, "hint": null, "error": null, "group": null, "kind": { "type": "text" } }] },
        { "type": "table", "title": "Resultados", "note": null, "rows": rows, "columns": [
            { "label": "Produto", "numeric": false }, { "label": "Preço", "numeric": true },
            { "label": "Loja", "numeric": false }, { "label": "Ação", "numeric": false } ] },
    ] });
    for (width, height) in [(320, 640), (360, 640), (412, 915)] {
        browser.emulate(width, height, true, true);
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        browser.eval(&format!(
            "(() => {{ const ask = window.fetch, screen = {screen}; \
             window.fetch = (path, how) => path === '/api/v1/ui/open' ? Promise.resolve(new Response(JSON.stringify(screen))) : ask(path, how); }})()",
        ));
        open_window(browser, "app:bookmarks/all");
        browser.wait_for(
            "the results",
            "document.querySelectorAll('.appw .linked-results tbody tr').length === 3",
        );
        browser.wait_for("the window at rest", AT_REST);
        browser.shot(&format!("{width}-app-results"));
        let sits = browser.eval(
            "(() => { const all = sel => [...document.querySelectorAll('.appw ' + sel)], box = e => e.getBoundingClientRect(); \
             const within = e => box(e).left >= 0 && box(e).right <= innerWidth + 1, one = e => box(e).height; \
             const bar = all('.pbar button'), back = box(document.querySelector('.appw .pe .bk')); \
             return { rows: all('.linked-results tr :is(th,td), .linked-results .btn').filter(e => e.closest('tbody')).every(within), \
               still: document.querySelector('.appw .tw').scrollWidth <= document.querySelector('.appw .tw').clientWidth + 1, \
               action: all('.linked-results .btn').every(b => one(b) >= 44), \
               search: Math.abs(box(all('.frm input[type=text]')[0]).bottom - box(all('.frm .btn')[0]).bottom) <= 1, \
               bar: bar.length === 4 && bar.every(b => within(b) && b.scrollWidth <= b.clientWidth + 1 && box(b).left >= back.right), \
               line: bar.every(b => { const r = document.createRange(); r.selectNodeContents(b); return r.getClientRects().length === 1; }), \
               headings: all('.linked-results thead th').length === 4 }; })()",
        );
        assert_eq!(
            sits,
            serde_json::json!({ "rows": true, "still": true, "action": true, "search": true, "bar": true, "line": true, "headings": true }),
            "at {width}"
        );
        assert_eq!(sticking_out(browser), "", "at {width}");
    }
    browser.nothing_went_wrong("what an app found");
}

/// A screen that holds a figure, its answer, a table and a main button, and
/// its drawing with two parts that lead somewhere: no module has one yet.
/// `facts` are those of its hero.
fn screen_with_a_figure(facts: &serde_json::Value) -> serde_json::Value {
    let place = serde_json::json!({ "kind": "app_screen", "app": "checks", "screen": "today", "item": null });
    let machines: Vec<_> = (1..=10)
        .map(|n| serde_json::json!([{ "type": "text", "text": format!("maq-{n:02}") }]))
        .collect();
    serde_json::json!({ "module": "infra", "title": "Monitoramento", "blocks": [
        { "type": "places", "app": "checks", "name": "Verificações", "icon": "apps", "section": "apps",
          "places": [{ "title": "Hoje", "target": place, "current": true }] },
        { "type": "figure", "summary": "Fotos não responde há 3 horas e 40 minutos.",
          "figure": { "kind": "reach", "things": [] } },
        { "type": "hero", "eyebrow": "Sem resposta desde 18:36. As outras 21 respondem.",
          "headline": "Fotos não responde", "health": "down", "facts": facts },
        { "type": "table", "title": "Máquinas", "note": null,
          "columns": [{ "label": "Máquina", "numeric": false }], "rows": machines },
        { "type": "main" },
        { "type": "form", "title": "", "note": null, "fields": [], "submit": "Verificar agora", "error": null,
          "command": { "action": "call", "id": "checks", "params": {}, "confirm": "Verificar agora?" } },
    ] })
}

const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 390 476"><defs><clipPath id="k1"><path d="M55 94h280v280h-280z"/></clipPath></defs><g class="desenho" aria-hidden="true"><path d="M55 234a140 140 0 1 1 280 0a140 140 0 1 1 -280 0z" fill="#ff3d63" clip-path="url(#k1)"/></g><g class="alvos"><path role="button" aria-label="fotos" data-open="{&quot;kind&quot;:&quot;topology&quot;}" d="M55 234h140v140z"/><path role="button" aria-label="painel" data-open="services" d="M195 234h140v140z"/></g></svg>"##;

/// Opens that screen in the window of a module, the server answering all else.
fn open_figure(browser: &mut Browser, base: &str, facts: &serde_json::Value) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval(&format!(
        "(() => {{ const ask = window.fetch, screen = {}, drawing = {}; \
         window.fetch = (path, how) => path === '/api/v1/ui/media' ? Promise.resolve(new Response(JSON.stringify(screen))) \
         : String(path).startsWith('/shell/figure?') ? Promise.resolve(new Response(drawing)) : ask(path, how); }})()",
        screen_with_a_figure(facts),
        serde_json::json!(DRAWING),
    ));
    open_window(browser, "module:media");
    browser.wait_for(
        "the figure in its place",
        "document.querySelector('#wins .fr .fig>svg')",
    );
    browser.wait_for("the window at rest", AT_REST);
}

/// The home in the approved theme (ADR 88): the ring round the moon, the
/// group that opens in the place of the groups, the state in sentences and
/// the search, by the keyboard; then the way back and the small telephones.
fn walk_home(browser: &mut Browser, base: &str) {
    let fresh = |browser: &mut Browser| {
        // Looked at once the page before it is gone.
        browser.eval("window.before = true");
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        browser.wait_for("another page", "!window.before && window.paapeosShell");
        home(browser);
        browser.wait_for("the home at rest", AT_REST);
    };
    let holds = |browser: &mut Browser, what: &str, condition: &str| {
        assert_eq!(
            browser.eval(&format!("!!({condition})")),
            true,
            "{what}: {condition}"
        );
    };
    browser.emulate(1440, 900, false, true);
    arrange_by_hand(browser, base);
    fresh(browser);
    browser.eval(
        "localStorage.setItem('paapeos.shell.single', '1'); localStorage.removeItem('paapeos.shell.hint'); \
         window.paapeosShell.savePrefs(prefs => { prefs.theme = 'cyberpunk'; })",
    );
    fresh(browser);
    browser.shot("home-1440");
    holds(
        browser,
        "the ring and the count of what needs a person are visible on the home",
        "document.querySelector('#ring').getClientRects().length && document.querySelector('#b-health').offsetParent && document.querySelector('#b-health .bh-t')?.textContent.length > 0",
    );
    // The ring's middle is the moon's: the picture covers the screen.
    let round_the_moon = "(r => { const s = Math.max(innerWidth / 1672, innerHeight / 941); \
         return Math.abs(r.left + r.width / 2 - (innerWidth / 2 + 386 * s)) < 2 && Math.abs(r.top + r.height / 2 - (innerHeight / 2 - 229.5 * s)) < 2; })\
         (document.querySelector('#ring .hit').getBoundingClientRect())";
    holds(browser, "the ring goes round the moon", round_the_moon);

    // From the bell on: the ring, the search, the glasses, the pages, the
    // groups.
    browser.eval("document.querySelector('#b-bell').focus()");
    let stop = "(a => a.id || (a.matches('.finder') ? 'search' : a.matches('.wdg') ? 'glass' : a.closest('#dots') ? 'page' : a.dataset.group ? 'group' : a.className))(document.activeElement)";
    let mut stops = Vec::new();
    for _ in 0..16 {
        browser.key("Tab", 9, 0);
        let stop = browser.eval(stop);
        let stop = stop.as_str().expect("a stop").to_string();
        if stops.last() != Some(&stop) {
            stops.push(stop);
        }
        if stops.last().is_some_and(|stop| stop == "group") {
            break;
        }
    }
    assert_eq!(stops, ["ring", "search", "glass", "page", "group"]);

    // Enter on the ring: up to three sentences, each to its screen.
    browser.eval("document.querySelector('#ring').focus()");
    browser.key("Enter", 13, 0);
    browser.wait_for(
        "the state in sentences",
        "document.querySelector('#layers .hb .hl')",
    );
    holds(
        browser,
        "three sentences, and how many more",
        "(rows => rows.filter(r => r.offsetParent).length === Math.min(3, rows.length) && rows.every(r => r.querySelector('svg') && r.dataset.open))([...document.querySelectorAll('#layers .hb .hl')])",
    );
    browser.key("Escape", 27, 0);
    holds(
        browser,
        "Escape goes back to the ring",
        "!document.querySelector('#layers > *') && document.activeElement.id === 'ring'",
    );

    // A group opens in the place of the groups, and Escape closes it.
    // Most hold one app and open it: this one has several, on whichever page.
    let group = "[...document.querySelectorAll('#pages [data-group]')].find(g => document.getElementById('group-' + g.dataset.group).content.querySelectorAll('.gi').length > 1)";
    browser.eval(&format!(
        "window.tile = {group}; window.tile.scrollIntoView({{ behavior: 'instant', block: 'nearest', inline: 'center' }}); window.tile.focus({{ preventScroll: true }})"
    ));
    browser.wait_for(
        "its page",
        "(r => r.left >= 0 && r.right < innerWidth / 2 + 80)(window.tile.getBoundingClientRect())",
    );
    browser.enter();
    browser.wait_for("the group", "document.querySelector('#layers .pop .gi')");
    browser.wait_for("the group at rest", AT_REST);
    browser.shot("home-1440-group");
    holds(
        browser,
        "the group stands where the groups stood",
        "((p, g) => ['left', 'top', 'width'].every(k => Math.abs(p[k] - g[k]) < 2))(document.querySelector('.pop').getBoundingClientRect(), document.querySelector('#pages').getBoundingClientRect())",
    );
    browser.key("Escape", 27, 0);
    holds(
        browser,
        "Escape goes back to its tile",
        "!document.querySelector('#layers > *') && document.activeElement === window.tile && !document.querySelector('#os').classList.contains('opened')",
    );

    // The search by its key: what a person calls the storage.
    browser.key("/", 191, 0);
    browser.wait_for("the search", "document.querySelector('#search-res')");
    browser.type_text("disco");
    browser.wait_for(
        "the storage app, first",
        "(r => r && r.getAttribute('aria-selected') === 'true')([...document.querySelectorAll('#search-res .r')][0])",
    );
    // Asked for by its name, it is one answer: its group is not another.
    let once = browser.eval(
        "(input => { const names = () => [...document.querySelectorAll('#search-res .r b')].map(b => b.textContent); \
         const ask = text => { input.value = text; input.dispatchEvent(new Event('input', { bubbles: true })); return names(); }; \
         const name = names()[0], all = ask(name).filter(one => one === name).length; ask('disco'); return all; })\
         (document.querySelector('#layers input'))",
    );
    assert_eq!(once, 1, "a place is one answer of the search");
    browser.shot("home-1440-search");
    browser.key("Enter", 13, 0);
    browser.wait_for(
        "its window",
        "window.paapeosShell.window.W.has('m:storage') && document.querySelector('#wins .wb .scr')",
    );
    holds(
        browser,
        "over a window the bar says the state",
        "document.querySelector('#b-health').offsetParent",
    );
    browser.nothing_went_wrong("the home by the keyboard");

    // A telephone: back goes from the app to its group, and to the home.
    browser.eval("localStorage.removeItem('paapeos.shell.hint')");
    // A tab holds 50 steps: it starts with none, as in `walk_back`. The same
    // address opened again would keep the step the window above took.
    clear_windows(browser);
    browser.open("about:blank");
    browser.call("Page.resetNavigationHistory", serde_json::json!({}));
    browser.emulate(393, 852, true, true);
    fresh(browser);
    browser.shot("home-393");
    holds(
        browser,
        "the first hint is whole over the dock",
        "(h => h.offsetParent && h.getBoundingClientRect().bottom <= document.querySelector('#dock').getBoundingClientRect().top)(document.querySelector('#hint'))",
    );
    holds(
        browser,
        "the ring goes round the moon of the telephone",
        "(r => { const s = innerHeight / 941 * .847; return Math.abs(r.left + r.width / 2 - innerWidth / 2) < 2 && Math.abs(r.top + r.height / 2 - 241 * s) < 2; })\
         (document.querySelector('#ring .hit').getBoundingClientRect())",
    );
    let first = "document.querySelector('#layers .pop .gi[data-open^=\"module:\"], #layers .pop .gi[data-open^=\"section:\"]')";
    for way in ["the button at the foot", "the browser"] {
        browser.eval(
            "window.paapeosShell.openGroup('media', document.querySelector('#pages [data-group=\"media\"]'))",
        );
        browser.wait_for("the group", first);
        browser.eval(&format!("{first}.click()"));
        browser.wait_for("the app", "document.querySelector('#wins .wb .scr')");
        if way == "the browser" {
            browser.eval("history.back()");
        } else {
            browser.click("back", "#wins .bk");
        }
        browser.wait_for(
            &format!("the group again, by {way}"),
            &format!("!document.querySelector('#wins > *') && {first}"),
        );
        browser.key("Escape", 27, 0);
        browser.wait_for(
            &format!("the home, by {way}"),
            "!document.querySelector('#layers > *') && history.state === null",
        );
    }
    // The notices come from the top, and go when their grip is pulled up.
    browser.click("the bell", "#b-bell");
    browser.wait_for(
        "the notices",
        "document.querySelector('#layers .nts.from-top .n')",
    );
    browser.wait_for("the notices at rest", AT_REST);
    browser.shot("home-393-notices");
    holds(
        browser,
        "the notices are as wide as the screen, which did not move",
        "(r => r.left === 0 && r.top === 0 && r.right === innerWidth)(document.querySelector('.nts').getBoundingClientRect())",
    );
    holds(
        browser,
        "every notice of the last day has its line",
        "[...document.querySelectorAll('.nts .n')].some(n => n.querySelector('.day24 i'))",
    );
    browser.key("Escape", 27, 0);

    // A short one: four groups to a page, each 64 high, and the same groups.
    let groups =
        "[...document.querySelectorAll('#pages [data-group]')].map(g => g.dataset.group).join()";
    let all = browser.eval(groups);
    browser.emulate(360, 640, true, true);
    fresh(browser);
    browser.shot("home-360");
    holds(
        browser,
        "four groups to a page, 64 high with 8 between",
        "(pages => pages.length > 1 && pages.slice(0, -1).every(p => p.children.length === 4) && (([a, , b]) => a.height === 64 && b.top - a.bottom === 8)([...pages[0].children].map(g => g.getBoundingClientRect())))([...document.querySelectorAll('#pages .pg')])",
    );
    holds(
        browser,
        "the wordmark is whole, under the head of the figure",
        "(r => r.height > 0 && r.top >= innerHeight * .847 * 290 / 941 - 1)(document.querySelector('#workspace .wordmark').getBoundingClientRect())",
    );
    assert_eq!(browser.eval(groups), all, "no group is lost");
    browser.nothing_went_wrong("the home on a telephone");
}

/// Nothing on the page moves, nor is it about to: from the moment one screen
/// begins to pass into another until it did, a press on it is nobody's.
const AT_REST: &str = "!document.documentElement.matches(':active-view-transition') \
     && document.getAnimations().every(a => a.playState !== 'running' || a.effect.getComputedTiming().iterations === Infinity)";

/// A place of an app that is not begun, and the repositories of the code: what
/// the shell makes of the blocks of each (ADR 88), on a computer and a phone.
fn walk_inside(browser: &mut Browser, base: &str) {
    let field = |name: &str, kind: serde_json::Value, required: bool| {
        serde_json::json!({ "name": name, "label": name, "kind": kind, "required": required,
            "value": "", "hint": null, "error": null })
    };
    let text = || serde_json::json!({ "type": "text" });
    let how = serde_json::json!({ "type": "choice", "options": [
        { "value": "a", "label": "Todos os dias" }, { "value": "b", "label": "Dias" }] });
    let unbegun = serde_json::json!({ "module": "apps", "title": "Metas", "blocks": [
        { "type": "notice", "title": "", "tone": "empty", "text": "Nenhuma missão ainda.",
          "detail": "Beber água, ler, caminhar.", "code": null },
        { "type": "form", "title": "A primeira missão", "note": null, "error": null,
          "submit": "Criar a primeira missão", "command": { "action": "call", "id": "goals" },
          "fields": [field("nome", text(), true), field("como", how, false),
              field("quais", text(), false), field("vezes", text(), false)] },
    ] });
    let rows = |title: &str, names: &[&str]| {
        let cards: Vec<_> = names
            .iter()
            .map(|name| {
                serde_json::json!({ "title": format!("ana/{name}"), "icon": "code",
                    "eyebrow": "2 abertas", "value": "há 3 h", "lines": [], "meters": [],
                    "url": format!("https://git.example.org/ana/{name}") })
            })
            .collect();
        serde_json::json!({ "type": "cards", "title": title, "style": "row", "cards": cards })
    };
    let code = serde_json::json!({ "module": "code", "title": "Código", "blocks": [
        { "type": "figure", "summary": "2 mudaram.",
          "figure": { "kind": "trace", "points": [], "days": [1.0, 2.0] } },
        { "type": "hero", "eyebrow": "6 repositórios.", "headline": "portal mudou há 3 h",
          "health": "up", "facts": [{ "value": "17", "label": "issues abertas" }] },
        rows("Últimas 24 horas", &["portal", "servidor"]),
        rows("Antes", &["um", "dois", "tres", "quatro"]),
    ] });
    let way = |title: &str| serde_json::json!({ "title": title, "target": { "kind": "topology" }, "lines": [], "meters": [] });
    let behind = serde_json::json!({ "module": "updates", "title": "Atualizações", "blocks": [
        { "type": "figure", "summary": "Tudo em dia.",
          "figure": { "kind": "phase", "total": 1, "behind": 0, "urgent": 0 } },
        { "type": "hero", "eyebrow": "", "headline": "Tudo está em dia", "health": "up",
          "facts": [{ "value": "1", "label": "em dia" }] },
        { "type": "cards", "title": "Certificados", "style": "row", "cards": [way("Um"), way("Dois")] },
        { "type": "cards", "title": "1 a ver", "style": "row", "cards": [
            { "title": "cold", "subtitle": "931 GB livres", "lines": [], "meters": [],
              "status": { "health": "degraded", "label": "Pede atenção" } }] },
        { "type": "table", "title": "Programas", "note": null,
          "columns": [{ "label": "Programa", "numeric": false }, { "label": "Versão", "numeric": false },
              { "label": "Baixar", "numeric": false }],
          "rows": [
              [{ "type": "text", "text": "Cliente" }, { "type": "code", "text": "1.0" },
               { "type": "link", "text": "arm64 · 15 MB", "url": "https://example.org/arm64" }],
              [{ "type": "text", "text": "Cliente" }, { "type": "code", "text": "1.0" },
               { "type": "link", "text": "x86_64 · 15 MB", "url": "https://example.org/x86_64" }],
              [{ "type": "text", "text": "Agente" }, { "type": "code", "text": "1.0" },
               { "type": "link", "text": "arm64 · 9 MB", "url": "https://example.org/agent" }]] },
        { "type": "notice", "title": "Índices", "tone": "not_configured",
          "text": "Nenhum índice é consultado", "detail": "Adicione o endereço de um.", "code": null },
        { "type": "form", "title": "Adicionar um índice", "note": "Só de quem você confia.", "error": null,
          "submit": "Adicionar", "command": { "action": "call", "id": "index" },
          "fields": [field("endereco", text(), true)] },
    ] });
    let nothing = serde_json::json!({ "module": "apps", "title": "Metas", "blocks": [
        { "type": "notice", "title": "", "tone": "empty",
          "text": "Nenhum aplicativo está instalado nesta seção.", "detail": null, "code": null },
    ] });
    let opened = |browser: &mut Browser, screen: &serde_json::Value| {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        browser.eval(&format!(
            "(() => {{ const ask = window.fetch, screen = {screen}, drawing = {}; \
             window.fetch = (path, how) => path === '/api/v1/ui/media' ? Promise.resolve(new Response(JSON.stringify(screen))) \
             : String(path).startsWith('/shell/figure?') ? Promise.resolve(new Response(drawing)) : ask(path, how); }})()",
            serde_json::json!(DRAWING),
        ));
        open_window(browser, "module:media");
        browser.wait_for("the place", "document.querySelector('#wins .fr .fig>svg')");
        browser.wait_for("the window at rest", AT_REST);
    };
    for (size, width, height, phone) in [("desktop", 1440, 900, false), ("phone", 393, 851, true)] {
        browser.emulate(width, height, phone, false);
        opened(browser, &unbegun);
        browser.shot(&format!("{size}-unbegun"));
        assert_eq!(
            browser.eval("(f => [f.querySelector('.val').textContent, !!f.querySelector('.waits.none .hole'), f.querySelector('.mainb .full').textContent, !!f.querySelector('.resp .frm')])(document.querySelector('#wins .fr'))"),
            serde_json::json!(["Nenhuma missão ainda", true, "Criar a primeira missão", false]),
            "{size}: a sentence, its hollow and one button"
        );
        browser.click("the first one", "#wins .fr .mainb");
        browser.wait_for(
            "the form",
            "document.querySelector('#wins .tray.open[data-tray=act] .frm')",
        );
        assert_eq!(
            browser.eval("(f => [[...f.querySelectorAll(':scope>.fl .lb,:scope>.fl>label')].map(l => l.textContent), f.querySelector('.mopt').open, f.querySelectorAll('.mopt .fl').length])(document.querySelector('#wins .tray.open .frm'))"),
            serde_json::json!([["nome", "como"], false, 2]),
            "{size}: what is needed first, the rest folded"
        );
        browser.key("Escape", 27, 0);
        opened(browser, &code);
        browser.shot(&format!("{size}-code"));
        assert_eq!(
            browser.eval("(f => [f.querySelectorAll('.bes>.blk:not(.far) .rep').length, f.querySelector('.far').open, f.querySelectorAll('.far .rep').length, !!f.querySelector('.lst'), f.querySelector('.rep b').textContent, f.querySelector('.rep').target])(document.querySelector('#wins .fr'))"),
            serde_json::json!([2, false, 4, false, "ana/portal", "_blank"]),
            "{size}: the repositories in sight, those of before folded"
        );
        // A list one step behind: its rows only lead somewhere, so it is not
        // called by a count; the words of a setting and a form are a row each.
        opened(browser, &behind);
        browser.shot(&format!("{size}-behind"));
        assert_eq!(
            browser.eval("(f => [f.querySelector('.lst span').textContent, [...f.querySelectorAll('[data-tray=list] .rw b')].map(b => b.textContent), !!f.querySelector('[data-tray=list] :is(.frm,.notice)')])(document.querySelector('#wins .fr'))"),
            serde_json::json!(["Certificados", ["Um", "Dois", "cold", "Cliente", "Cliente", "Agente", "Índices", "Adicionar um índice"], false]),
            "{size}: rows, and neither a form nor a paragraph among them"
        );
        // Two rows of one name say under it what tells them apart, and a
        // row that no other is named like says no more than before.
        assert_eq!(
            browser.eval("[...document.querySelectorAll('#wins .fr [data-tray=list] .rw')].filter(r => ['Cliente', 'Agente'].includes(r.querySelector('b').textContent)).map(r => (r.querySelector('.ru') || {}).textContent || null)"),
            serde_json::json!(["arm64 · 15 MB", "x86_64 · 15 MB", null]),
            "{size}: two programs of one name"
        );
        // On a light glass the name of what asks for attention is dark enough
        // to be read: 4.5 to 1 against white, the lightest it can stand on.
        browser.eval("paapeosShell.savePrefs(p => { p.theme = 'clear'; }).then(() => paapeosShell.reloadTheme())");
        browser.wait_for(
            "the light theme",
            "document.querySelector('#os').dataset.base === 'light'",
        );
        assert_eq!(
            browser.eval("(c => { const of = v => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4), [r, g, b] = c.match(/[\\d.]+/g).slice(0, 3).map(v => of(c.startsWith('color(') ? +v : v / 255)); return 1.05 / (0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05) >= 4.5; })(getComputedStyle(document.querySelector('#wins .fr [data-tray=list] .rw.w-degraded .rl b')).color)"),
            serde_json::json!(true),
            "{size}: amber on a light glass"
        );
        browser.eval("paapeosShell.savePrefs(p => { p.theme = 'cyberpunk'; }).then(() => paapeosShell.reloadTheme())");
        browser.wait_for(
            "the approved theme again",
            "document.querySelector('#os').dataset.base !== 'light'",
        );
        if phone {
            browser.click("the list", "#wins .fr .lst");
            browser.wait_for(
                "the list, which hides what is under it",
                "(t => t && getComputedStyle(t).backgroundColor.startsWith('rgb('))(document.querySelector('#wins .fr>.tray.open[data-tray=list]'))",
            );
        }
        browser.click(
            "the row of the form",
            "#wins .fr [data-tray=list] .blk:last-child .rw:nth-child(2)",
        );
        browser.wait_for(
            "the form, one step further",
            "(t => t && t.querySelector('.frm input') && t.querySelector('.h').textContent === 'Adicionar um índice' && t.textContent.includes('Só de quem você confia.'))(document.querySelector('#wins .fr>.tray.open[data-tray=one]'))",
        );
        browser.shot(&format!("{size}-behind-form"));
        browser.key("Escape", 27, 0);
        browser.wait_for(
            "the form gone",
            "!document.querySelector('#wins .fr>[data-tray=one]')",
        );
        // A place that only says it has nothing: that sentence, beside its
        // hollow, and nothing to press.
        opened(browser, &nothing);
        browser.shot(&format!("{size}-nothing"));
        assert_eq!(
            browser.eval("(f => [!!f.querySelector('.waits.none .hole'), f.querySelector('.resp .s').textContent, !!f.querySelector('.val'), !!f.querySelector('.mainb')])(document.querySelector('#wins .fr'))"),
            serde_json::json!([true, "Nenhum aplicativo está instalado nesta seção", false, false]),
            "{size}: a sentence beside its hollow"
        );
        browser.nothing_went_wrong(&format!("{size}: the inside of the places"));
    }
}

/// The frame of a screen with a figure (ADR 88), in Portuguese: on two
/// telephones and on two computers.
fn walk_figure(browser: &mut Browser, base: &str) {
    let holds = |browser: &mut Browser, what: &str, condition: &str| {
        let seen = browser.eval(&format!(
            "[!!({condition}), JSON.stringify([...document.querySelectorAll('.fr>*,.fr>.pe>*')].map(e => {{ const r = e.getBoundingClientRect(); return [e.className, r.left, r.top, r.right, r.bottom]; }}))]"
        ));
        assert_eq!(seen[0], true, "{what}: {condition}\n{}", seen[1]);
    };
    // Where the first thing found stands.
    let at = "(s => { const r = document.querySelector('.fr ' + s).getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom }; })";
    let near = |a: &str, b: u32| format!("Math.abs({a} - {b}) <= 2");
    let sheet = "document.querySelector('.fr>.tray.open')";
    let one = serde_json::json!([{ "value": "3h40", "label": "" }]);

    browser.emulate(390, 844, true, true);
    open_figure(browser, base, &one);
    browser.shot("390-figure");
    holds(
        browser,
        "the title and the foot are at their heights",
        &[
            near(&format!("{at}('.cab').t"), 48),
            near(&format!("{at}('.cab').b"), 100),
            near(&format!("{at}('.pe .bk').t"), 764),
            near(&format!("{at}('.pe .bk').b"), 820),
        ]
        .join(" && "),
    );
    let controls = "(c => c.length === 3 && c.every(e => { const r = e.getBoundingClientRect(); return r.height >= 56 && Math.abs(r.top - c[0].getBoundingClientRect().top) < 1 && r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight; }))([...document.querySelectorAll('.fr .pe button')])";
    holds(browser, "three controls on one line", controls);
    assert_eq!(
        browser.eval("[document.querySelector('.fr .cab').textContent, document.querySelector('.fr .val').textContent, document.querySelector('.fr .resp .s').textContent, document.querySelector('.fr .nt').textContent, document.querySelector('.fr .fig').getAttribute('aria-label')]"),
        serde_json::json!(["Monitoramento", "3h40", "Fotos não responde", "Sem resposta desde 18:36. As outras 21 respondem.", "Fotos não responde há 3 horas e 40 minutos."])
    );
    holds(
        browser,
        "the ids of the drawing are the window's own",
        "(c => c && document.querySelector(`.fr clipPath[id=\"${c[1]}\"]`) && c[1] !== 'k1')(/#(.+)\\)/.exec(document.querySelector('.fr .desenho path').getAttribute('clip-path')))",
    );

    // The list is one step behind, and goes back to its button.
    let more = "document.querySelector('.fr .lst')";
    for way in ["Escape", "back", "touch", "pull"] {
        browser.eval(&format!("{more}.click()"));
        browser.wait_for("the list", sheet);
        browser.wait_for("the list at rest", AT_REST);
        assert_eq!(
            browser.eval(&format!(
                "[{more}.getAttribute('aria-label'), {sheet}.getAttribute('role'), {sheet}.getAttribute('aria-modal'), document.getElementById({sheet}.getAttribute('aria-labelledby')).textContent, \
                 {sheet}.contains(document.activeElement), document.querySelector('.fr .pe').inert, [...{sheet}.querySelectorAll('.rw')].filter(r => !r.hidden).length]"
            )),
            serde_json::json!(["10 máquinas, abrir a lista", "dialog", "true", "Monitoramento", true, true, 8])
        );
        match way {
            "Escape" => {
                browser.shot("390-figure-list");
                browser.key("Escape", 27, 0);
            }
            "back" => drop(browser.eval("history.back()")),
            "touch" => browser.tap(200.0, 80.0),
            _ => {
                let grip = browser.eval(&format!("{sheet}.getBoundingClientRect().top"));
                let grip = grip.as_f64().expect("a height") + 12.0;
                for (kind, y) in [
                    ("touchStart", 0.0),
                    ("touchMove", 40.0),
                    ("touchMove", 80.0),
                ] {
                    browser.call(
                        "Input.dispatchTouchEvent",
                        serde_json::json!({ "type": kind, "touchPoints": [{ "x": 195.0, "y": grip + y }] }),
                    );
                }
                browser.call(
                    "Input.dispatchTouchEvent",
                    serde_json::json!({ "type": "touchEnd", "touchPoints": [] }),
                );
            }
        }
        browser.wait_for(
            &format!("the list closed by {way}, and the focus on its button"),
            &format!("!{sheet} && document.activeElement === {more}"),
        );
        // A step of the history that was given back has gone.
        browser.wait_for("its step gone", "history.state?.shell === 1");
    }

    // A part that leads to a place opens it in the same window, and back leads
    // to the part.
    browser.eval("document.querySelector('.fr .alvos [role]').focus()");
    browser.enter();
    browser.wait_for(
        "the place in the same window",
        "document.querySelectorAll('#wins>*').length === 1 && document.querySelector('#wins .fr .cab .h')?.textContent === 'Mapa' && document.querySelector('#wins .fr .resp').textContent.includes('máquinas respondem') && document.activeElement.matches('.fr .cab .h')",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the figure again, and the focus on its part",
        "document.activeElement.getAttribute('aria-label') === 'fotos' && document.querySelector('#wins .fr .cab .h').textContent === 'Monitoramento'",
    );

    // One stop of Tab; the arrows go from part to part, and Enter follows one.
    assert_eq!(
        browser.eval("[...document.querySelectorAll('.fr .alvos [role]')].map(p => p.getAttribute('tabindex'))"),
        serde_json::json!(["0", "-1"])
    );
    browser.eval("document.querySelector('.fr .alvos [role]').focus()");
    browser.key("ArrowRight", 39, 0);
    assert_eq!(
        browser.eval("[document.activeElement.getAttribute('aria-label'), document.activeElement.getAttribute('tabindex')]"),
        serde_json::json!(["painel", "0"])
    );
    browser.enter();
    browser.wait_for(
        "the place the part leads to, with the way back at the foot",
        "document.querySelector('.mapp:not(.fw) .svc') && document.querySelector('.mapp>.pe .bk').getBoundingClientRect().top > 700",
    );

    // A narrow telephone: the action in short, and nothing cut.
    browser.emulate(360, 640, true, true);
    open_figure(browser, base, &one);
    browser.shot("360-figure");
    holds(browser, "three controls on one line", controls);
    holds(
        browser,
        "the action in short, by its whole name to who hears it",
        "(b => b.querySelector('.brief').offsetWidth > 40 && b.querySelector('.brief').textContent === 'Verificar' && b.querySelector('.full').offsetWidth <= 1 && b.querySelector('.full').textContent === 'Verificar agora')(document.querySelector('.fr .mainb'))",
    );
    holds(
        browser,
        "nothing is cut",
        "[...document.querySelectorAll('.fr .h,.fr .val,.fr .resp .s,.fr .nt,.fr .brief')].filter(e => !e.closest('.tray')).every(e => e.scrollWidth <= Math.max(e.clientWidth, e.offsetWidth) && e.getBoundingClientRect().right <= innerWidth) && document.querySelector('.fr').scrollHeight <= document.querySelector('.fw>.wb').clientHeight",
    );

    // A computer: the list is open at the right, the action under the answer.
    // Its answer is a pair, placed as the drawing of the network has it.
    browser.emulate(1440, 900, false, true);
    let pair = serde_json::json!([
        { "value": "57 MB/s", "label": "recebidos" },
        { "value": "6,4 MB/s", "label": "enviados" },
    ]);
    open_figure(browser, base, &pair);
    browser.shot("1440-figure");
    holds(
        browser,
        "the window is over the width between the bar and the dock, which are whole at both ends of it",
        "((win, bar, dock) => win.left === 8 && win.right === innerWidth - 8 && win.top >= bar.bottom && win.bottom <= dock.top \
         && [...document.querySelectorAll('#dock .di')].filter(e => e.offsetParent).length > 3 && document.querySelector('#appname').textContent !== '')\
         (...['#wins>.fw', '#pil-l', '#dock'].map(q => document.querySelector(q).getBoundingClientRect()))",
    );
    let about = |a: &str, b: u32| format!("Math.abs({a} - {b}) < 1");
    holds(
        browser,
        "a unit 6 from its value, the second value 32 from it, a label of 26 and the sentence 12 under it",
        &[
            about(&format!("({at}('.par2 small').l - {at}('.par2 span').r)"), 6),
            about(&format!("({at}('.par2>div+div .val').l - {at}('.par2 small').r)"), 32),
            about(&format!("({at}('.par2 .nt').b - {at}('.par2 .nt').t)"), 26),
            about(&format!("({at}('.resp .s').t - {at}('.par2 .nt').b)"), 12),
            format!("{at}('.par2 small').t < {at}('.par2 span').b"),
        ]
        .join(" && "),
    );
    holds(
        browser,
        "the list open at the right",
        &format!("(t => t.getAttribute('role') === 'region' && {at}('.tray').l >= 1000 && {at}('.tray').r <= 1404 && !document.querySelector('.fr .lst').offsetParent && t.querySelector('.h').textContent === '10 máquinas')(document.querySelector('.fr .tray'))"),
    );
    holds(
        browser,
        "the action under the answer",
        &format!("{at}('.mainb').l === {at}('.resp').l && {at}('.mainb').t >= {at}('.resp').b && {at}('.mainb').t < {at}('.resp').b + 48"),
    );
    browser.click("every row", ".fr .tray .all");
    holds(
        browser,
        "ten rows",
        "(all => all.length === 10 && all.every(r => !r.hidden))([...document.querySelectorAll('.fr .tray .rw')]) && !document.querySelector('.fr .tray .all')",
    );

    // Narrower: the list is a button, and opens as a panel at the right.
    browser.emulate(1100, 800, false, true);
    open_figure(
        browser,
        base,
        &serde_json::json!([{ "value": "94", "label": "%" }]),
    );
    browser.shot("1100-figure");
    holds(
        browser,
        "the unit is 4 from its value",
        &about(&format!("({at}('.val small').l - {at}('.val span').r)"), 4),
    );
    holds(
        browser,
        "the list is a button",
        &format!("{more}.offsetWidth === 56 && getComputedStyle(document.querySelector('.fr .tray')).visibility === 'hidden'"),
    );
    browser.click("the list", ".fr .lst");
    browser.wait_for("the panel at rest", AT_REST);
    holds(
        browser,
        "a panel at the right",
        &format!("{sheet}.offsetWidth === 420 && {sheet}.getBoundingClientRect().right === 1084"),
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the list closed",
        &format!("!{sheet} && document.activeElement === {more}"),
    );
    browser.click("the way back", ".fr .cab .bk");
    browser.wait_for("the home", "!document.querySelector('#wins>*')");
    browser.nothing_went_wrong("a screen with a figure");
}

/// Opens the screen of `support/moving_figure.js` by its own icon, as a person does,
/// and gives the script that finds what the focus goes back to.
fn open_moving_figure(browser: &mut Browser, base: &str, phone: bool) -> &'static str {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    moving_figure(browser, phone)
}

/// The same from the home that is shown.
fn moving_figure(browser: &mut Browser, phone: bool) -> &'static str {
    browser.eval(include_str!("support/moving_figure.js"));
    let (tile, app) = if phone {
        browser.eval("document.querySelector('#pages [data-open=\"module:media\"]').closest('.group-entry').querySelector('[data-group]').click()");
        (
            "document.querySelector('#pages [data-open=\"module:media\"]').closest('.group-entry').querySelector('[data-group]')",
            "#layers [data-open='module:media']",
        )
    } else {
        (
            "document.querySelector('#pages [data-open=\"module:media\"]')",
            "#pages [data-open='module:media']",
        )
    };
    browser.click("the app's icon", app);
    shows(browser, "Máquinas");
    tile
}

/// Waits for the screen called `title`, with its figure, to be at rest.
#[track_caller]
fn shows(browser: &mut Browser, title: &str) {
    browser.wait_for(
        title,
        &format!("document.querySelector('#wins .fr .cab')?.textContent === '{title}' && document.querySelector('#wins .fr .fig>svg') && !motion.running && document.getAnimations().every(a => a.playState !== 'running' || a.animationName === 'flui' || a.effect.getComputedTiming().iterations === Infinity)"),
    );
}

/// What moves, and when (ADR 88): a figure from one reading to the next, a
/// screen from what was touched and back to it, and what a finger does.
#[test]
fn a_figure_moves_to_its_next_reading_and_a_screen_opens_from_what_was_touched() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    let focused = "document.activeElement.getAttribute('aria-label')";
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    arrange_by_hand(browser, &lab.url);
    let tile = open_moving_figure(browser, &lab.url, false);

    // The same elements: the number moves in the drawing that was there, and
    // the answer waits for it.
    browser.eval("document.querySelector('.fr .fig>svg').kept = true; motion.read(120)");
    let seen = browser.eval("motion.after([200, 700])");
    let (half, end) = (&seen[0], &seen[1]);
    let r = half[0].as_f64().expect("a radius");
    assert!(
        40.0 < r && r < 120.0,
        "nothing moved, or all at once: {seen}"
    );
    assert_eq!((&half[1], &half[2]), (&"120".into(), &"40%".into()));
    assert_eq!(
        *end,
        serde_json::json!([120, "120", "120%", "M195 98A140 140 0 1 1 120 378"])
    );
    let flows = "document.querySelector('.fr .fig').classList.contains('flow')";
    assert_eq!(
        browser.eval(&format!(
            "[document.querySelector('.fr .fig>svg').kept, {flows}]"
        )),
        serde_json::json!([true, true])
    );
    browser.eval("new Promise(done => setTimeout(done, motion.asked + 6000 - performance.now()))");
    assert_eq!(browser.eval(flows), false, "what flows stops");

    // One element more: another drawing, at its last state from the first frame.
    browser.eval("motion.more = true; motion.read(60)");
    assert_eq!(browser.eval("motion.after([0])")[0][0], 60);
    assert_eq!(
        browser.eval("document.querySelector('.fr .fig>svg').kept === undefined"),
        true
    );

    // A part, the next one of its kind, and back to it; then the home.
    browser.eval("document.querySelectorAll('.fr .alvos [role]')[1].focus()");
    browser.enter();
    shows(browser, "beta");
    browser.key("PageDown", 34, 0);
    shows(browser, "gama");
    browser.key("Escape", 27, 0);
    shows(browser, "Máquinas");
    assert_eq!(browser.eval(focused), "gama");
    // The state of something changed meanwhile, and the home was drawn anew
    // under the window: its way back still leads to the icon.
    browser.eval("paapeosShell.redraw().then(() => true)");
    browser.key("Escape", 27, 0);
    let left = "!document.querySelector('#wins>*') && !motion.running";
    browser.wait_for("the home", left);
    assert_eq!(
        browser.eval(&format!(
            "document.activeElement === {tile} || document.activeElement.outerHTML.slice(0, 160)"
        )),
        true
    );
    assert_eq!(
        browser.eval("motion.passes"),
        serde_json::json!([
            ["", "fig"],
            ["entra", "fig"],
            ["troca", "none"],
            ["sai", "fig"],
            ["", "ic"]
        ])
    );

    // A finger: the list goes with it and closes past 70 px; sideways is the
    // next thing; from the left edge is back.
    browser.emulate(390, 844, true, true);
    let group = open_moving_figure(browser, &lab.url, true);
    browser.click("the list", ".fr .lst");
    browser.wait_for("the list at rest", AT_REST);
    let sheet = "document.querySelector('.fr>.tray.open')";
    let top = format!("{sheet}.getBoundingClientRect().top");
    let grip = browser.eval(&top).as_f64().expect("a height");
    browser.slide((195.0, grip + 12.0), (195.0, grip + 52.0), true);
    browser.wait_for(
        "the list under the finger",
        &format!("{top} === {}", grip + 40.0),
    );
    browser.call(
        "Input.dispatchTouchEvent",
        serde_json::json!({ "type": "touchEnd", "touchPoints": [] }),
    );
    browser.wait_for("the list back in its place", &format!("{top} === {grip}"));
    browser.slide((195.0, grip + 12.0), (195.0, grip + 92.0), false);
    browser.wait_for("the list closed", &format!("!{sheet}"));
    browser.eval("document.querySelector('.fr .alvos [role]').dispatchEvent(new MouseEvent('click', { bubbles: true }))");
    shows(browser, "alfa");
    browser.slide((300.0, 250.0), (200.0, 255.0), false);
    shows(browser, "beta");
    browser.slide((100.0, 250.0), (200.0, 255.0), false);
    shows(browser, "alfa");
    browser.slide((10.0, 300.0), (90.0, 305.0), false);
    shows(browser, "Máquinas");
    assert_eq!(browser.eval(focused), "alfa");
    // Another window takes the place of this one, and its step of the history.
    browser
        .eval("paapeosShell.open('services', null, document.querySelector('.fr .alvos [role]'))");
    browser.wait_for("the other window", "document.querySelector('#wins .svc')");
    browser.eval("history.back()");
    browser.wait_for("the home", &format!("{left} && history.state === null"));
    assert_eq!(
        browser.eval(&format!("document.activeElement === {group}")),
        true
    );
    // The bar pulled down is the notices, the wallpaper the search.
    browser.slide((195.0, 20.0), (195.0, 65.0), false);
    browser.wait_for("the notices", "document.querySelector('#layers .nl')");
    browser.key("Escape", 27, 0);
    browser.slide((195.0, 200.0), (195.0, 280.0), false);
    browser.wait_for("the search", "document.querySelector('#layers input')");

    // Less motion: every change is its last state.
    browser.call(
        "Emulation.setEmulatedMedia",
        serde_json::json!({ "features": [{ "name": "prefers-reduced-motion", "value": "reduce" }] }),
    );
    open_moving_figure(browser, &lab.url, true);
    browser.eval("motion.read(120)");
    assert_eq!(
        browser.eval("motion.after([0])")[0],
        serde_json::json!([120, "120", "120%", "M195 98A140 140 0 1 1 120 378"])
    );
    assert_eq!(
        browser.eval(&format!("[{flows}, motion.passes.length]")),
        serde_json::json!([false, 0])
    );
    browser.nothing_went_wrong("what moves");
}

/// The window of the machines, with their figure in its place.
fn open_machines(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "module:infra");
    browser.wait_for(
        "the machines",
        "document.querySelectorAll('#wins .fr .alvos [role=button]').length === 5",
    );
    browser.wait_for("the window at rest", AT_REST);
}

/// Waits for the screen of the machine `name`, its drawing with it: `parts`
/// controls stand over it.
#[track_caller]
fn one_machine(browser: &mut Browser, name: &str, parts: usize) {
    browser.wait_for(
        &format!("{name} with its {parts} parts"),
        &format!(
            "document.querySelector('#wins .fr .cab .h')?.textContent === '{name}' && document.querySelectorAll('#wins .fr .fig>svg .alvos [role=button]').length === {parts}"
        ),
    );
    browser.wait_for("the window at rest", AT_REST);
}

/// The machines against their limits, one of them and what fills it, and the
/// rows of both (ADR 88), in Portuguese, on a telephone and on a computer.
fn walk_machines(browser: &mut Browser, base: &str) {
    let answer =
        "[...document.querySelectorAll('.fr .val,.fr .resp .s,.fr .resp .nt')].map(e => e.textContent)";
    let focus = "document.activeElement.dataset.open || document.activeElement.className";
    let sheet = "document.querySelector('.fr>.tray[data-tray=one].open')";

    browser.emulate(390, 844, true, true);
    open_machines(browser, base);
    browser.shot("390-machines");
    assert_eq!(
        browser.eval(answer),
        serde_json::json!(["94%", "gama: memória acima do limite", "O limite é 85%."])
    );

    // The list: each a drawn row, that leads where its sector does.
    browser.click("the list", ".fr .lst");
    browser.wait_for("the list at rest", AT_REST);
    browser.shot("390-machines-list");
    assert_eq!(
        browser.eval(
            "(rows => rows.map(r => [r.querySelector('b').textContent, r.querySelector('em').textContent, r.querySelectorAll('.bar').length, r.querySelectorAll('.ov').length, r.querySelectorAll('.hg').length]))([...document.querySelectorAll('.fr .tray .rw')].slice(0, 5))"
        ),
        serde_json::json!([
            ["alfa", "61%", 3, 0, 0],
            ["beta", "71%", 3, 0, 0],
            ["delta", "71%", 3, 0, 0],
            ["eco", "58%", 3, 0, 0],
            ["gama", "94%", 3, 1, 1]
        ])
    );
    let hatched = browser.eval(
        "(o => { const w = o.parentNode.getBoundingClientRect(), r = o.getBoundingClientRect(); return [Math.round((r.left - w.left) / w.width * 100), Math.round((r.right - w.left) / w.width * 100)]; })(document.querySelector('.fr .rw .ov'))",
    );
    assert_eq!(hatched, serde_json::json!([85, 94]), "past the limit");
    // From a row to its machine, and back to the row, the list still open.
    browser.click("the row of delta", ".fr .rw[data-open='machine:delta']");
    one_machine(browser, "delta", 0);
    browser.eval("history.back()");
    browser.wait_for(
        "the list again, and the focus on its row",
        "document.querySelector('.fr>.tray.open') && document.activeElement.dataset.open === 'machine:delta'",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the list closed",
        "!document.querySelector('.fr>.tray.open')",
    );

    // Tab reaches the figure once, the arrows pass round it, Enter opens one.
    browser.eval("document.querySelector('.fr .cab .h').focus()");
    let mut stops = 0;
    for _ in 0..6 {
        browser.key("Tab", 9, 0);
        if browser.eval("!!document.activeElement.closest('.alvos')") == true {
            stops += 1;
        }
    }
    assert_eq!(stops, 1, "the figure is one stop");
    browser.eval("document.querySelector('.fr .alvos [tabindex=\"0\"]').focus()");
    let mut passed = Vec::new();
    for _ in 0..5 {
        browser.key("ArrowRight", 39, 0);
        passed.push(browser.eval(focus));
    }
    assert_eq!(
        passed,
        [
            "machine:beta",
            "machine:delta",
            "machine:eco",
            "machine:gama",
            "machine:alfa"
        ]
    );
    browser.key("ArrowLeft", 37, 0);
    assert_eq!(
        browser.eval("document.activeElement.getAttribute('aria-label')"),
        "gama: processador 57%, memória 94%, disco 63%, acima do limite"
    );
    browser.enter();
    one_machine(browser, "gama", 8);
    browser.shot("390-machine");
    let small_tapes = browser.eval(
        "[...document.querySelectorAll('.fr .tps button')].filter(b => b.offsetParent !== null) \
           .filter(b => { const r = b.getBoundingClientRect(); return r.width < 43.5 || r.height < 43.5; }).length",
    );
    assert_eq!(small_tapes, 0, "a tape of a machine is smaller than 44 px");
    assert_eq!(
        browser.eval(
            "[...document.querySelectorAll('.fr .fig svg text')].some(t => t.textContent.includes('\u{2026}'))"
        ),
        false,
        "a name of a machine is cut"
    );
    assert_eq!(
        browser.eval(answer),
        serde_json::json!([
            "94%",
            "Memória acima do limite",
            "indexador usa 5,9 GB de 16 GB."
        ])
    );

    // Another measure, by its tape: the same view, and the focus stays on it.
    browser.eval("document.querySelector('.fr .tps [aria-checked=true]').focus()");
    browser.key("ArrowRight", 39, 0);
    browser.key("ArrowRight", 39, 0);
    browser.wait_for(
        "the disk",
        "document.querySelector('.fr .resp .s').textContent === 'Disco dentro do limite' && document.querySelector('.fr .tps [aria-checked=true]') === document.activeElement",
    );
    browser.wait_for("its figure", "!document.querySelector('.fr .alvos [role]')");
    browser.shot("390-machine-disk");
    browser.key("ArrowRight", 39, 0);
    one_machine(browser, "gama", 8);

    // A part opens its sheet, with what a restart costs and its button.
    browser.eval("document.querySelector('.fr .alvos [data-open=\"part:0\"]').focus()");
    browser.enter();
    browser.wait_for("the sheet of the part", sheet);
    browser.wait_for("the sheet at rest", AT_REST);
    browser.shot("390-restart");
    let said = browser.eval(&format!("{sheet}.innerText"));
    let said = said.as_str().unwrap_or_default();
    for word in [
        "indexador",
        "5,9 GB de 16 GB de memória. Reiniciar deixa indexador fora do ar até voltar a responder.",
        "Reiniciar indexador",
    ] {
        assert!(said.contains(word), "{word}: {said}");
    }
    // Its measure is a tape, as those under the answer: white, over its scale.
    assert_eq!(
        browser.eval(&format!(
            "(bar => [getComputedStyle(bar.firstChild).backgroundColor === getComputedStyle(document.querySelector('.fr .tps .bar i')).backgroundColor, getComputedStyle(bar, '::after').content])({sheet}.querySelector('.pb>.bar'))"
        )),
        serde_json::json!([true, "\"\""]),
        "the measure of a service"
    );
    // It asks as it did, and nothing is sent before the answer.
    browser.click("the restart", ".tray[data-tray=one] .ract .btn");
    browser.wait_for(
        "the question",
        "document.activeElement.matches('.tray[data-tray=one] .confirm .danger')",
    );
    browser.shot("390-restart-asked");
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the sheet closed, and the focus on its part",
        "!document.querySelector('[data-tray=one]') && document.activeElement.dataset.open === 'part:0'",
    );
    // From the list the same sheet stands over it, and gives the focus back.
    browser.click("the list", ".fr .lst");
    browser.click("the second row", ".fr .tray .rw:nth-child(2)");
    browser.wait_for("its sheet over the list", sheet);
    assert_eq!(
        browser.eval("[document.querySelectorAll('.fr>.tray.open').length, document.querySelector('[data-tray=list]').inert]"),
        serde_json::json!([2, true])
    );
    browser.eval("history.back()");
    browser.wait_for(
        "the list, and the focus on the row",
        "!document.querySelector('[data-tray=one]') && !document.querySelector('[data-tray=list]').inert && document.activeElement.matches('.rw:nth-child(2)')",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the list closed",
        "!document.querySelector('.fr>.tray.open')",
    );

    // The next one takes its place, and back leads to it among them.
    browser.key("PageDown", 34, 0);
    one_machine(browser, "alfa", 0);
    browser.shot("390-machine-alfa");
    browser.key("PageUp", 33, 0);
    one_machine(browser, "gama", 8);
    // So does a finger sideways, and a part under it is not pressed.
    for (from, to, name, parts) in [(320.0, 120.0, "alfa", 0), (120.0, 320.0, "gama", 8)] {
        for (kind, x) in [
            ("touchStart", from),
            ("touchMove", f64::midpoint(from, to)),
            ("touchMove", to),
        ] {
            browser.call(
                "Input.dispatchTouchEvent",
                serde_json::json!({ "type": kind, "touchPoints": [{ "x": x, "y": 320.0 }] }),
            );
        }
        browser.call(
            "Input.dispatchTouchEvent",
            serde_json::json!({ "type": "touchEnd", "touchPoints": [] }),
        );
        one_machine(browser, name, parts);
    }
    assert_eq!(
        browser.eval("history.state.shell"),
        2,
        "one step for one machine"
    );
    browser.eval("document.querySelector('.fr .cab .h').focus()");
    browser.key("PageUp", 33, 0);
    one_machine(browser, "eco", 0);
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the machines, and the focus on eco",
        "document.querySelectorAll('.fr .alvos [role=button]').length === 5 && document.activeElement.dataset.open === 'machine:eco'",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for("the home", "!document.querySelector('#wins>*')");
    browser.nothing_went_wrong("the machines on a telephone");

    // With a day kept, which takes hours to read: where each usually is, and
    // the line of it under the bars.
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval(
        "(() => { const ask = window.fetch; window.fetch = async (path, how) => { const got = await ask(path, how); if (path !== '/api/v1/ui/open') return got; \
         const screen = await got.json(), table = screen.blocks.find(b => b.type === 'table'); table.columns.splice(5, 0, { label: 'Memória, 24 h', numeric: false }); \
         table.rows.forEach((row, at) => { row.forEach(c => { if (c.type === 'meter') c.usual = [c.percent * .7, Math.min(c.percent * 1.12, 96)]; }); \
         row.splice(5, 0, { type: 'trend', label: 'Memória, 24 h', points: Array.from({ length: 96 }, (_, i) => i < 4 ? null : .5 + .2 * Math.sin(i / 9 + at)) }); }); \
         return new Response(JSON.stringify(screen)); }; })()",
    );
    open_window(browser, "module:infra");
    browser.wait_for("the machines", "document.querySelector('#wins .fr .alvos')");
    browser.click("the list", ".fr .lst");
    browser.wait_for("the list at rest", AT_REST);
    browser.shot("390-machines-day");
    assert_eq!(
        browser.eval("[document.querySelectorAll('.fr .rw .us').length, document.querySelectorAll('.fr .rw .trend').length, document.querySelector('.fr .leg').textContent]"),
        serde_json::json!([15, 5, "Processador · Memória · Disco · Memória, 24 h"])
    );

    // A narrow telephone: the tapes and the answer fit.
    browser.emulate(360, 640, true, true);
    open_machines(browser, base);
    browser.shot("360-machines");
    browser.eval("document.querySelector('.fr .alvos [data-open=\"machine:gama\"]').focus()");
    browser.enter();
    one_machine(browser, "gama", 8);
    browser.shot("360-machine");
    assert_eq!(
        browser.eval("[document.querySelector('.fr').scrollHeight <= document.querySelector('.fw>.wb').clientHeight, [...document.querySelectorAll('.fr .tps button')].every(b => b.scrollWidth <= b.clientWidth + 1 && b.getBoundingClientRect().right <= innerWidth)]"),
        serde_json::json!([true, true]),
        "nothing is cut"
    );

    // A computer: the machines with their list, then one beside the others.
    browser.emulate(1440, 900, false, true);
    open_machines(browser, base);
    browser.shot("1440-machines");
    browser.eval("document.querySelector('.fr .alvos [data-open=\"machine:gama\"]').focus()");
    browser.enter();
    one_machine(browser, "gama", 13);
    browser.shot("1440-machine");
    assert_eq!(
        browser.eval(
            "(() => { const bs = [...document.querySelectorAll('.fr .tps button')].filter(b => b.offsetParent !== null); \
               return [bs.length > 0, bs.every(b => { const r = b.getBoundingClientRect(); return r.width >= 43.5 && r.height >= 43.5; }), \
                 [...document.querySelectorAll('.fr .fig svg text')].every(t => !t.textContent.includes('\u{2026}'))]; })()"
        ),
        serde_json::json!([true, true, true]),
        "the tapes and names of a machine on a computer"
    );
    assert_eq!(
        browser.eval("[document.querySelector('.fr .fig>svg').getAttribute('viewBox'), document.querySelector('.fr .alvos [tabindex=\"0\"]').dataset.open, document.querySelector('.fr .lst').offsetParent !== null]"),
        serde_json::json!(["0 0 824 680", "machine:gama", true])
    );
    // Another of them takes its place, and the way back is still one step.
    browser.eval("document.querySelector('.fr .alvos [data-open=\"machine:beta\"]').focus()");
    browser.enter();
    one_machine(browser, "beta", 5);
    browser.click("the way back", ".fr .cab .bk");
    browser.wait_for(
        "the machines, and the focus on beta",
        "document.querySelectorAll('.fr .alvos [role=button]').length === 5 && document.activeElement.dataset.open === 'machine:beta'",
    );
    browser.nothing_went_wrong("the machines on a computer");

    // Without a script: the same drawing, still, and a link a measure.
    browser.emulate(390, 844, true, true);
    clear_windows(browser);
    browser.open(&format!("{base}/infra/machines/gama"));
    browser.wait_for(
        "the page of a machine",
        "document.readyState === 'complete' && document.querySelector('.figure-box svg') && document.querySelectorAll('.measures a').length === 3",
    );
    assert_eq!(sticking_out(browser), "");
    browser.shot("390-machine-page");
    browser.click("the disk", ".measures a:last-child");
    browser.wait_for(
        "the disk of it",
        "document.querySelector('.answer h2')?.textContent === 'Disco dentro do limite'",
    );
    browser.nothing_went_wrong("the page of a machine");
}

#[test]
fn the_machines_are_drawn_against_their_limits() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let mut browser = Browser::start(&chromium);
    for day in ["busy", "calm", "stopped"] {
        let lab = Lab::on_a_day(day);
        sign_in(&mut browser, &lab.url, &lab.token);
        browser.speak("pt");
        if day == "busy" {
            walk_machines(&mut browser, &lab.url);
            browser.leave();
            continue;
        }
        browser.emulate(390, 844, true, true);
        open_machines(&mut browser, &lab.url);
        browser.shot(&format!("390-machines-{day}"));
        let marks = "[document.querySelectorAll('.fr .desenho [fill=\"#ffc24b\"]').length, document.querySelectorAll('.fr .desenho [stroke=\"#ff6b78\"]').length, document.querySelector('.fr .resp .s').textContent]";
        let said = if day == "calm" {
            serde_json::json!([0, 0, "Dentro do limite"])
        } else {
            serde_json::json!([3, 1, "delta não responde"])
        };
        assert_eq!(browser.eval(marks), said, "{day}");
        let one = if day == "calm" { "gama" } else { "delta" };
        browser.eval(&format!(
            "document.querySelector('.fr .alvos [data-open=\"machine:{one}\"]').focus()"
        ));
        browser.enter();
        one_machine(&mut browser, one, if day == "calm" { 8 } else { 0 });
        browser.shot(&format!("390-machine-{day}"));
        browser.nothing_went_wrong(day);
        browser.leave();
    }
}

/// A disk with sectors that wait to be read again, on a pool without errors,
/// is a line of its row and not the headline.
fn walk_aged_storage(browser: &mut Browser, size: &str) {
    open_window(browser, "module:storage");
    browser.wait_for(
        "the storage",
        "document.querySelector('#wins .fr .resp .s')?.textContent.startsWith('tank')",
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.shot(&format!("{size}-aged-storage"));
    browser.click("the list of the storage", "#wins .fr .pe .lst");
    browser.wait_for(
        "the sectors in words",
        "[...document.querySelectorAll('#wins .fr .rw')].some(row => row.textContent.includes('16 setores que não conseguiu ler aguardam nova leitura'))",
    );
    browser.shot(&format!("{size}-aged-storage-list"));
}

/// The drawing of Security with three programs to look at in its middle, where
/// no name covers another.
fn walk_names_of_security(browser: &mut Browser, size: &str) {
    open_window(browser, "module:security");
    browser.wait_for(
        "the drawing of Security",
        "document.querySelectorAll('#wins .fr .desenho text').length >= 3 && document.querySelectorAll('#wins .fr .alvos [role=button]').length === 3",
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.shot(&format!("{size}-aged-security"));
    let covered = browser.eval(
        "(() => { const names = [...document.querySelectorAll('#wins .fr .desenho text')].map(t => [t.textContent, t.getBoundingClientRect()]); \
         return names.flatMap(([a, p], at) => names.slice(at + 1).filter(([, q]) => \
             p.left < q.right - 1 && q.left < p.right - 1 && p.top < q.bottom - 1 && q.top < p.bottom - 1).map(([b]) => a + ' / ' + b)) })()",
    );
    assert_eq!(covered, serde_json::json!([]), "{size}");
}

/// The two things that were told as of now and were not: an alert of six
/// hours whose text still says three minutes, and a disk of a healthy pool.
#[test]
fn what_is_old_is_told_with_its_age_and_what_stands_still_is_no_headline() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let mut browser = Browser::start(&chromium);
    let lab = Lab::on_a_day("aged");
    sign_in(&mut browser, &lab.url, &lab.token);
    browser.speak("pt");
    // The reader is three hours from UTC, and the server is not.
    browser.call(
        "Emulation.setTimezoneOverride",
        serde_json::json!({ "timezoneId": "America/Sao_Paulo" }),
    );
    for (size, width, height, phone) in [("1440", 1440, 900, false), ("393", 393, 851, true)] {
        browser.emulate(width, height, phone, true);
        clear_windows(&mut browser);
        browser.open(&format!("{}/shell", lab.url));
        home(&mut browser);
        browser.shot(&format!("{size}-aged-home"));
        browser.click("the state of the system", "#b-health");
        browser.wait_for(
            "the alert since when it began",
            "[...document.querySelectorAll('.hb .hl')].some(row => row.textContent.includes('wiki') && row.querySelector('time').textContent)",
        );
        let told = browser.eval("document.querySelector('.hb').textContent");
        assert!(!told.as_str().unwrap().contains("3 min"), "{told}");
        browser.shot(&format!("{size}-aged-state"));

        clear_windows(&mut browser);
        browser.open(&format!("{}/shell", lab.url));
        home(&mut browser);
        open_window(&mut browser, "module:monitoring");
        browser.wait_for(
            "the alerts with since when",
            "document.querySelectorAll('#wins .card time[data-since]').length >= 2",
        );
        browser.wait_for("the window at rest", AT_REST);
        browser.shot(&format!("{size}-aged-alerts"));
        let said = browser.eval(
            "(() => { const card = [...document.querySelectorAll('#wins .card')].find(c => c.textContent.includes('wiki')), t = card.querySelector('time'); \
             return [card.textContent.includes('3 min'), t.textContent.includes('6 h'), \
                     t.textContent.includes(new Date(t.dateTime).toLocaleTimeString('pt', { hour: '2-digit', minute: '2-digit' })), \
                     document.querySelectorAll('#wins .card time').length] })()",
        );
        assert_eq!(said, serde_json::json!([false, true, true, 2]), "{size}");
        // What is in order is one number, not a row for every check.
        browser.wait_for(
            "the checks in order counted",
            "document.querySelector('#wins .wb').textContent.includes('1 de 3 verificações de saúde em ordem.')",
        );
        clear_windows(&mut browser);
        browser.open(&format!("{}/shell", lab.url));
        home(&mut browser);
        walk_aged_storage(&mut browser, size);
        clear_windows(&mut browser);
        browser.open(&format!("{}/shell", lab.url));
        home(&mut browser);
        walk_names_of_security(&mut browser, size);
    }

    // Said on the alert itself, and taken back.
    browser.emulate(1440, 900, false, true);
    clear_windows(&mut browser);
    browser.open(&format!("{}/shell", lab.url));
    home(&mut browser);
    open_window(&mut browser, "module:monitoring");
    browser.click(
        "the menu of the alert's other choices",
        "#wins .cw .cacts .btn[aria-haspopup='menu']",
    );
    browser.wait_for(
        "the other stop choices in the menu",
        "[...document.querySelectorAll('#layers .menu [role=menuitem]')].map(b => b.textContent).join('|') === 'Parado por 1 hora|Parado por 1 dia'",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the menu closed",
        "!document.querySelector('#layers .menu')",
    );
    // The button is in sight on the alert, and is told by what the alert says:
    // measured when the window that opened over the home stands.
    browser.wait_for("the window at rest", AT_REST);
    assert_eq!(
        browser.eval(
            "(b => { b.scrollIntoView({ block: 'nearest' }); const r = b.getBoundingClientRect(); \
               return [r.height >= 43.5, b.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))]; }) \
             (document.querySelector(\"#wins .cw .btn[aria-label='Parado de propósito Verificação wiki falhando']\"))",
        ),
        serde_json::json!([true, true]),
        "the stop of the alert is in reach"
    );
    browser.click(
        "the button on the alert",
        "#wins .cw .btn[aria-label='Parado de propósito Verificação wiki falhando']",
    );
    browser.click("yes", "#wins .confirm .acc");
    browser.wait_for(
        "the alert among what was stopped",
        "!document.querySelector(\"#wins .btn[aria-label='Parado de propósito Verificação wiki falhando']\") && document.querySelector(\"#wins .btn[aria-label='Voltar a alertar wiki']\")",
    );
    let bars = browser.eval("document.querySelectorAll('#wins .pbar').length");
    assert_eq!(bars, 1, "read again, the window has its tabs once");
    browser.shot("1440-aged-on-purpose");
    let state = ask(&mut browser, "GET", "/api/v1/overview", "undefined");
    let left = state["attention"].as_array().unwrap().iter();
    assert!(!left.clone().any(|item| item["title"] == "wiki"), "{state}");
    browser.click(
        "alarm again",
        "#wins .btn[aria-label='Voltar a alertar wiki']",
    );
    browser.wait_for(
        "the alert again",
        "document.querySelector(\"#wins .btn[aria-label='Parado de propósito Verificação wiki falhando']\")",
    );
    browser.nothing_went_wrong("the aged day");
    browser.leave();
}

/// The launcher at one size: over the whole window, by the keyboard alone and
/// with less motion.
fn walk_launcher(browser: &mut Browser, base: &str, size: &str, phone: bool) {
    let step = |name: &str| format!("{size}: {name}");
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval("document.querySelector('#dock [data-sys=launcher]').focus()");
    browser.click("All apps", "#dock [data-sys='launcher']");
    browser.wait_for("the launcher", "document.querySelector('.lpw .gi')");
    // Once it stopped moving.
    browser.wait_for(
        "the launcher at rest",
        "document.querySelector('.lpw').getAnimations().every(one => one.playState === 'finished')",
    );
    let covers = "(() => { const r = document.querySelector('.lpw').getBoundingClientRect(); \
         return [r.left, r.top, r.right - innerWidth, r.bottom - innerHeight].map(Math.round); })()";
    assert_eq!(
        browser.eval(covers),
        serde_json::json!([0, 0, 0, 0]),
        "{size}: the launcher does not cover the window"
    );
    // Nothing of the home is in reach at its edges, nor in the middle of them.
    let through = browser.eval(
        "[[2, innerHeight / 2], [innerWidth - 2, innerHeight / 2], [innerWidth / 2, innerHeight - 2], [2, innerHeight - 2], [innerWidth - 2, innerHeight - 2], [innerWidth / 2, innerHeight / 2]] \
         .map(([x, y]) => document.elementFromPoint(x, y)).filter(one => !one.closest('.lpw')).map(one => one.outerHTML.slice(0, 80))",
    );
    assert_eq!(through, serde_json::json!([]), "{size}: under the launcher");
    // It is a dialog with a name, and what is in it is named too.
    let named = browser.eval(
        "(box => box.getAttribute('role') === 'dialog' && box.getAttribute('aria-modal') === 'true' && !!box.getAttribute('aria-label') \
           && [...box.querySelectorAll('button, a, input:not([type=hidden])')].every(one => (one.getAttribute('aria-label') || one.textContent).trim() !== ''))(document.querySelector('.lpw'))",
    );
    assert_eq!(named, true, "{}", step("a control has no name"));
    assert_eq!(sticking_out(browser), "", "{size}");
    browser.shot(&step("launcher-1").replace(": ", "-"));

    // The arrows go from icon to icon.
    let focused = "(document.activeElement.closest('.lpw .gi') || { dataset: {} }).dataset.key";
    let first = browser.eval(focused);
    assert_eq!(
        first,
        browser.eval("document.querySelector('.lpw .gi').dataset.key"),
        "{}",
        step("where the focus begins")
    );
    browser.key("ArrowRight", 39, 0);
    assert_eq!(
        browser.eval(focused),
        browser.eval("document.querySelectorAll('.lpw .gi')[1].dataset.key"),
        "{}",
        step("the right arrow")
    );
    browser.key("ArrowDown", 40, 0);
    let below = browser.eval(
        "document.activeElement.getBoundingClientRect().top > document.querySelectorAll('.lpw .gi')[1].getBoundingClientRect().bottom - 9",
    );
    assert_eq!(below, true, "{}", step("the down arrow"));

    // The folder opens in its place, whole and in sight, and Esc closes it.
    let programs =
        "[...document.querySelectorAll('.lpw .folder .gi')].filter(one => one.offsetParent).length";
    assert_eq!(browser.eval(programs), 0, "{}", step("the folder is shut"));
    browser.eval("document.querySelector('.lpw .tools').focus()");
    browser.click("the folder of the tools", ".lpw .tools");
    browser.wait_for("its programs", &format!("{programs} > 10"));
    assert_eq!(
        browser.eval("document.querySelector('.lpw .tools').getAttribute('aria-expanded')"),
        "true",
        "{size}"
    );
    browser.shot(&step("launcher-2-folder").replace(": ", "-"));
    browser.key("Escape", 27, 0);
    browser.wait_for("the folder shut again", &format!("{programs} === 0"));
    assert_eq!(
        browser.eval("document.activeElement.matches('.lpw .tools')"),
        true,
        "{}",
        step("the focus after the folder")
    );

    // A letter goes to the search, which finds what is behind the places, and
    // Esc steps back one thing at a time.
    browser.eval("document.querySelector('.lpw input').focus()");
    browser.type_text("metri");
    browser.wait_for(
        "the best result",
        "document.querySelector('.lp-best mark')?.textContent.toLowerCase() === 'metri'",
    );
    browser.wait_for(
        "how many there are, told",
        "/[1-9]/.test(document.querySelector('.lp-n[role=status]').textContent)",
    );
    browser.shot(&step("launcher-3-search").replace(": ", "-"));
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the shelves again",
        "document.querySelector('.lpw .shelf').offsetParent && document.querySelector('.lpw input').value === ''",
    );
    browser.key("Escape", 27, 0);
    browser.wait_for("the home", "!document.querySelector('.lpw')");
    assert_eq!(
        browser.eval("document.activeElement.matches('#dock [data-sys=launcher]')"),
        true,
        "{}",
        step("the focus goes back to its button")
    );

    walk_arranging(browser, size);

    // Where less motion is asked for, it is there at once.
    browser.call(
        "Emulation.setEmulatedMedia",
        serde_json::json!({"features": [{"name": "prefers-reduced-motion", "value": "reduce"}]}),
    );
    browser.click("All apps", "#dock [data-sys='launcher']");
    let lasts = browser
        .eval("Math.max(...getComputedStyle(document.querySelector('.lpw')).animationDuration.split(',').map(parseFloat))");
    assert!(
        lasts.as_f64().is_some_and(|seconds| seconds < 0.001),
        "{size}: it moves for {lasts}"
    );
    browser.click("the way out", ".lpw .lp-x");
    browser.wait_for("the home", "!document.querySelector('.lpw')");
    browser.nothing_went_wrong(&step("the launcher"));
    browser.emulate(
        if phone { 393 } else { 1440 },
        if phone { 851 } else { 900 },
        phone,
        true,
    );
}

/// The menu is arranged in the menu itself: a module turned off is out of it,
/// of the search and of the home, and on again it is back; a place goes down
/// in its group and to another group, by buttons a finger reaches; and
/// restoring gives the order of the system again.
fn walk_arranging(browser: &mut Browser, size: &str) {
    let step = |name: &str| format!("{size}: {name}");
    let menu = "[...document.querySelectorAll('.lpw .shelf')].map(s => s.dataset.area + ': ' + [...s.querySelectorAll('.gi[data-key]')].map(a => a.dataset.key).join(' ')).join('; ')";
    let kept = "document.querySelector('#launcher').content";
    let code = "[data-key=\"m:code\"]";
    browser.click("All apps", "#dock [data-sys='launcher']");
    browser.wait_for(
        "the way to arrange",
        "document.querySelector('.lpw .lp-org')",
    );
    let before = browser.eval(menu);
    browser.click("Organize", ".lpw .lp-org");
    browser.wait_for(
        "where the menu is arranged",
        "document.querySelector('.lpw.organizing .org-row .org-sw[role=switch]') && document.activeElement.matches('.org-done')",
    );
    // Every group of the menu is there with every place, each control has a
    // name, and the settings have no switch.
    let named = browser.eval(
        "[...document.querySelectorAll('.lpw .org button, .lpw .org select')].every(one => (one.getAttribute('aria-label') || one.textContent).trim() !== '')",
    );
    assert_eq!(named, true, "{}", step("a control has no name"));
    assert_eq!(
        browser.eval("[document.querySelectorAll('.lpw .org-row[data-key=\"sys:settings\"]').length, document.querySelectorAll('.lpw .org-row[data-key=\"sys:settings\"] [role=switch]').length]"),
        serde_json::json!([1, 0]),
        "{}",
        step("the settings")
    );
    assert_eq!(sticking_out(browser), "", "{size}");
    browser.shot(&step("launcher-4-organize").replace(": ", "-"));

    // Off: out of the menu, of what the search reads and of the home.
    browser.click(
        "the switch of the code",
        &format!(".lpw .org-row{code} .org-sw"),
    );
    browser.wait_for(
        "the code turned off",
        &format!("document.querySelector('.lpw .org-row{code}[data-off] .org-sw[aria-checked=false]') && !{kept}.querySelector('.gi{code}')"),
    );
    assert_eq!(
        browser.eval(&format!(
            "[!!document.querySelector('#dock {code}, #everyday {code}, #glasses {code}'), window.paapeosShell.index().some(e => e.key === 'm:code'), document.activeElement.matches('.org-row{code} .org-sw')]"
        )),
        serde_json::json!([false, false, true]),
        "{}",
        step("what is off")
    );
    browser.shot(&step("launcher-5-off").replace(": ", "-"));

    // The first place of a group goes down one, and the code to another group.
    let work = ".lpw .org-part[data-area=\"work\"] .org-row";
    let first = browser.eval(&format!("document.querySelector('{work}').dataset.key"));
    browser.click(
        "down",
        ".lpw .org-part[data-area='work'] .org-row [data-step='1']",
    );
    browser.wait_for(
        "the place one lower",
        &format!("document.querySelectorAll('{work}')[1]?.dataset.key === {first} && {kept}.querySelector('.shelf')"),
    );
    browser.eval(&format!(
        "(list => {{ list.value = 'personal'; list.dispatchEvent(new Event('change', {{ bubbles: true }})); }})(document.querySelector('.lpw .org-row{code} select'))"
    ));
    browser.wait_for(
        "the code in another group",
        &format!("document.querySelector('.lpw .org-part[data-area=\"personal\"] .org-row{code}')"),
    );
    // On again, it is back, in the group it was moved to.
    browser.click(
        "the switch of the code",
        &format!(".lpw .org-row{code} .org-sw"),
    );
    browser.wait_for(
        "the code turned on",
        &format!("document.querySelector('.lpw .org-row{code}:not([data-off]) .org-sw[aria-checked=true]') && {kept}.querySelector('[data-area=\"personal\"] .gi{code}')"),
    );
    browser.click("Done", ".lpw .org-done");
    browser.wait_for(
        "the menu as it was arranged",
        &format!("!document.querySelector('.lpw.organizing') && document.querySelector('.lpw .shelf[data-area=\"personal\"] .gi{code}')"),
    );
    assert_ne!(browser.eval(menu), before, "{}", step("nothing changed"));
    assert_eq!(sticking_out(browser), "", "{size}");
    browser.shot(&step("launcher-6-arranged").replace(": ", "-"));

    // Esc leads from the arranging back to the menu, and restoring to the
    // order of the system.
    browser.click("Organize", ".lpw .lp-org");
    browser.wait_for(
        "where the menu is arranged",
        "document.querySelector('.lpw.organizing .org-reset')",
    );
    browser.click("Restore", ".lpw .org-reset");
    browser.wait_for(
        "the order of the system",
        &format!("!{kept}.querySelector('[data-area=\"personal\"] .gi{code}') && document.activeElement.matches('.org-reset')"),
    );
    browser.key("Escape", 27, 0);
    browser.wait_for(
        "the menu again",
        &format!("!document.querySelector('.lpw.organizing') && {menu} === {before}"),
    );
    browser.key("Escape", 27, 0);
    browser.wait_for("the home", "!document.querySelector('.lpw')");
    browser.nothing_went_wrong(&step("arranging the menu"));
}

#[test]
fn the_launcher_covers_the_window_on_a_computer_and_on_a_phone() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    sign_in(&mut browser, &lab.url, &lab.token);
    for (size, width, height, phone) in [
        ("computer", 1440, 900, false),
        ("telephone", 393, 851, true),
    ] {
        browser.emulate(width, height, phone, true);
        walk_launcher(&mut browser, &lab.url, size, phone);
    }
}

/// The search finds the settings and applies a theme, finds an app with one
/// letter off, and shows every result of a kind when asked.
#[test]
fn the_search_finds_settings_every_result_and_a_letter_off() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    browser.emulate(1440, 900, false, false);
    sign_in(&mut browser, &lab.url, &lab.token);
    browser.speak("pt");
    clear_windows(&mut browser);
    browser.open(&format!("{}/shell", lab.url));
    home(&mut browser);
    let open = |browser: &mut Browser| {
        browser.key("k", 75, 2);
        browser.wait_for(
            "the search field",
            "document.querySelector('#layers input')",
        );
    };
    let look = |browser: &mut Browser, text: &str| {
        let text = serde_json::to_string(text).expect("a string");
        browser.eval(&format!(
            "(() => {{ const i = document.querySelector('#layers input'); i.value = {text}; i.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
        ));
    };
    let row = |name: &str| {
        format!(
            "[...document.querySelectorAll('#search-res .r')].find(r => r.querySelector('b').textContent === {name:?})"
        )
    };
    let close = |browser: &mut Browser| {
        browser.click("closing the window", "#wins>.on .ctl2 .wc:last-child");
        browser.wait_for("the window closed", "!document.querySelector('#wins > *')");
    };
    open(&mut browser);
    look(&mut browser, "papel de parede");
    browser.wait_for(
        "the settings group",
        "[...document.querySelectorAll('#search-res h3')].some(h => h.textContent === 'Ajustes')",
    );
    browser.wait_for("the wallpaper option", &row("Papel de parede"));
    browser.eval(&format!("{}.click()", row("Papel de parede")));
    browser.wait_for(
        "settings at the wallpaper",
        "document.querySelector('#wins [data-pane=\"appearance\"]:not([hidden])') && document.activeElement && document.activeElement.matches('[data-wall]')",
    );
    close(&mut browser);
    open(&mut browser);
    look(&mut browser, "pessoas");
    browser.wait_for("the people part", &row("Pessoas"));
    browser.eval(&format!("{}.click()", row("Pessoas")));
    browser.wait_for(
        "the people part open",
        "document.querySelector('#wins .wb .scr')",
    );
    close(&mut browser);
    open(&mut browser);
    look(&mut browser, "synthwave");
    browser.wait_for("the theme", &row("Synthwave"));
    browser.eval(&format!("{}.click()", row("Synthwave")));
    browser.wait_for(
        "the theme applied",
        "window.paapeosShell.prefs().theme === 'synthwave'",
    );
    open(&mut browser);
    look(&mut browser, "qbitorrent");
    browser.wait_for("qBittorrent", &row("qBittorrent"));
    look(&mut browser, "a");
    let initial = browser.eval("document.querySelectorAll('#search-res .r').length");
    let more = "[...document.querySelectorAll('#search-res [role=option]')].find(b => b.textContent.startsWith('Mostrar mais'))";
    browser.wait_for("the more button", more);
    let at = browser.eval(&format!(
        "[...document.querySelectorAll('#search-res [role=option]')].indexOf({more})"
    ));
    let at = at.as_u64().expect("an index");
    // The first result is chosen already.
    for _ in 0..at {
        browser.key("ArrowDown", 40, 0);
    }
    let chosen = browser.eval(
        "(r => r && r.textContent)(document.getElementById(document.querySelector('#layers input').getAttribute('aria-activedescendant')))",
    );
    assert!(
        chosen
            .as_str()
            .is_some_and(|t| t.starts_with("Mostrar mais")),
        "{chosen:?}"
    );
    browser.key("Enter", 13, 0);
    browser.wait_for(
        "the list grown",
        &format!("document.querySelectorAll('#search-res .r').length > {initial}"),
    );
    browser.wait_for(
        "all apps still offered",
        "[...document.querySelectorAll('#search-res .lnk')].some(b => b.textContent === 'Ver todos os apps')",
    );
    browser.nothing_went_wrong("search: settings, all results and a letter off");
}

/// The files as one window: the shared folders, a folder, and what may be
/// done in it, all of it taken back again; where they are only read, nothing
/// that writes is there.
fn walk_files(browser: &mut Browser, base: &str, size: &str, phone: bool) {
    let step = |name: &str| format!("{size}: {name}");
    let item = |name: &str| format!("document.querySelector('.fx-scroll [data-id$=\"{name}\"]')");
    let open = |browser: &mut Browser, source: &str, path: &str| {
        browser.eval(&format!(
            "window.paapeosShell.openFiles({{ kind: 'folder', source: '{source}', path: '{path}' }})"
        ));
        browser.wait_for(
            "the folder",
            &format!("window.paapeosShell.files?.place.source === '{source}' && window.paapeosShell.files.place.path === '{path}' && window.paapeosShell.files.state === 'ready'"),
        );
    };
    let undo = |browser: &mut Browser, what: &str, then: &str| {
        browser.wait_for(
            &format!("{what}: the way back"),
            "document.querySelector('.fx-toast .glass-toast__action')",
        );
        browser.click(what, ".fx-toast .glass-toast__action");
        browser.wait_for(what, then);
    };
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval("window.paapeosShell.open('section:files', null, null)");
    // The first level is the shared folders, and nothing else.
    browser.wait_for(
        "the shared folders",
        "document.querySelectorAll('.fx-scroll [data-id]').length === 2",
    );
    assert_eq!(
        browser.eval("document.querySelectorAll('#wins>*').length"),
        1
    );
    browser.shot(&step("files-1-places").replace(": ", "-"));
    if !phone {
        // On a computer one click opens a folder or a file; Ctrl, Shift and
        // the box on hover select.
        browser.click("my files", ".fx-scroll [data-id='my-files:']");
        browser.wait_for(
            "my files open",
            "window.paapeosShell.files?.place.source === 'my-files' && window.paapeosShell.files.place.path === '' && window.paapeosShell.files.state === 'ready'",
        );
        browser.click(
            "the documents folder",
            ".fx-scroll [data-id='my-files:documents']",
        );
        browser.wait_for(
            "documents open",
            "window.paapeosShell.files?.place.source === 'my-files' && window.paapeosShell.files.place.path === 'documents' && window.paapeosShell.files.state === 'ready'",
        );
        let shopping = ".fx-scroll [data-id='my-files:documents/shopping.txt']";
        let shopping_box = format!("{shopping} .fx-ck");
        browser.hover("a file", shopping);
        browser.wait_for(
            "the box of a file",
            &format!(
                "parseFloat(getComputedStyle(document.querySelector({shopping_box:?})).opacity) > 0"
            ),
        );
        browser.eval(&format!("document.querySelector({shopping_box:?}).click()"));
        browser.wait_for(
            "the file selected by its box",
            "window.paapeosShell.files.sel.has('my-files:documents/shopping.txt') && !document.querySelector('.fx-see')",
        );
        browser.eval(&format!("document.querySelector({shopping_box:?}).click()"));
        browser.wait_for(
            "the selection cleared",
            "window.paapeosShell.files.sel.size === 0 && !document.querySelector('.fx-see')",
        );
        browser.eval(&format!(
            "document.querySelector({shopping:?}).dispatchEvent(new MouseEvent('click', {{ bubbles: true, ctrlKey: true }}))"
        ));
        browser.wait_for(
            "the file selected with Ctrl",
            "window.paapeosShell.files.sel.has('my-files:documents/shopping.txt') && !document.querySelector('.fx-see')",
        );
        browser.eval(
            "document.querySelector('.fx-scroll [data-id=\"my-files:documents/notes.md\"]').dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true }))",
        );
        browser.wait_for(
            "the range selected with Shift",
            "window.paapeosShell.files.sel.size === 2 && !document.querySelector('.fx-see')",
        );
        browser.click("the file", shopping);
        browser.wait_for(
            "the file opened with one click",
            "document.querySelector('.fx-see .fx-text') && document.querySelectorAll('.fx-see .fx-text li').length === 3",
        );
        browser.key("Escape", 27, 0);
        browser.wait_for(
            "back in the folder",
            "!document.querySelector('.fx-see') && document.querySelector('.fx-scroll [data-id]')",
        );
    }

    // Where they are only read, no button writes.
    open(browser, "shelf", "");
    browser.wait_for("its files", &item("read me.txt"));
    let writes = "[...document.querySelectorAll('.fxw button')].filter(b => b.querySelector('.gp') && b.offsetParent).map(b => b.getAttribute('aria-label') || b.textContent)\
        .filter(name => ['send', 'new_folder', 'add', 'to_trash', 'rename'].some(key => window.paapeosShell.files.t(key) === name))";
    assert_eq!(browser.eval(writes), serde_json::json!([]), "{size}");

    // Every control has a name, and nothing is wider than the window.
    open(browser, "my-files", "documents");
    browser.wait_for("its files", &item("notes.md"));
    assert_ne!(browser.eval(writes), serde_json::json!([]), "{size}");
    let small_targets = browser.eval(
        "[...document.querySelectorAll('.fxw .fx-place, .fxw .glass-tree__row, .fxw .fx-scroll [data-id]')] \
           .filter(e => e.offsetParent !== null).filter(e => e.getBoundingClientRect().height < 43.5).length",
    );
    assert_eq!(
        small_targets, 0,
        "{size}: a place or a name is smaller than 44 px"
    );
    let unnamed = browser.eval(
        "[...document.querySelectorAll('.fxw button, .fxw input, .fxw [role=option], .fxw [role=treeitem]')].filter(one => (one.getAttribute('aria-label') || one.textContent).trim() === '').map(one => one.outerHTML.slice(0, 90))",
    );
    assert_eq!(
        unnamed,
        serde_json::json!([]),
        "{size}: a control has no name"
    );
    let wide = browser.eval("(fx => fx.scrollWidth > fx.clientWidth + 1 || document.documentElement.scrollWidth > innerWidth)(document.querySelector('.fx'))");
    assert_eq!(
        wide,
        false,
        "{}",
        step("the files are wider than the window")
    );
    browser.shot(&step("files-2-folder").replace(": ", "-"));

    // A file comes from the device, by a hand that lets it go.
    browser.eval(
        "(() => { const data = new DataTransfer(); data.items.add(new File(['from the device'], 'sent.txt', { type: 'text/plain' })); \
          document.querySelector('.fx-scroll').dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: data })); })()",
    );
    browser.wait_for("the file that was sent", &item("sent.txt"));

    // Its name is changed in its place, and changed back.
    browser.eval("window.paapeosShell.files.deeds([window.paapeosShell.files.entries.find(one => one.entry.name === 'sent.txt')]).rename.run()");
    browser.wait_for(
        "the name to write",
        "document.activeElement.matches('.fx-edit')",
    );
    browser.type_text("renamed");
    browser.key("Enter", 13, 0);
    browser.wait_for("the new name", &item("renamed.txt"));
    undo(browser, "the old name again", &item("sent.txt"));

    // To the trash and back, and then for good.
    let to_trash = "window.paapeosShell.files.deeds([window.paapeosShell.files.entries.find(one => one.entry.name === 'sent.txt')]).trash.run()";
    browser.eval(to_trash);
    browser.wait_for("the folder without it", &format!("!{}", item("sent.txt")));
    undo(browser, "back from the trash", &item("sent.txt"));
    browser.eval(to_trash);
    browser.wait_for("the folder without it", &format!("!{}", item("sent.txt")));
    browser.eval("window.paapeosShell.files.go({ kind: 'trash' })");
    browser.wait_for("the trash", &item("documents/sent.txt"));
    browser.shot(&step("files-3-trash").replace(": ", "-"));
    browser.eval("window.paapeosShell.files.deeds(window.paapeosShell.files.entries).erase.run(document.body)");
    browser.click("for good", ".fx-lay.ask .glass-btn--danger");
    browser.wait_for(
        "the empty trash",
        "document.querySelector('.fxw .fx-empty')",
    );

    // A file over the window, and the way out of it.
    open(browser, "my-files", "documents");
    browser.wait_for("its files", &item("shopping.txt"));
    browser.eval("window.paapeosShell.files.see(window.paapeosShell.files.entries.find(one => one.entry.name === 'shopping.txt'))");
    browser.wait_for(
        "its text",
        "document.querySelectorAll('.fx-text li').length === 3",
    );
    browser.shot(&step("files-4-text").replace(": ", "-"));
    browser.key("Escape", 27, 0);
    browser.wait_for("the folder again", "!document.querySelector('.fx-see') && document.querySelector('.fxw .fx-scroll [data-id]').offsetParent");

    // Back goes up the places of a phone, and at last out of the files.
    if phone {
        for _ in 0..20 {
            if browser.eval("!!document.querySelector('.fxw')") == false {
                break;
            }
            browser.eval("history.back()");
            std::thread::sleep(Duration::from_millis(150));
        }
        browser.wait_for(
            "the home",
            "!document.querySelector('.fxw') && location.pathname === '/shell'",
        );
    }
    browser.nothing_went_wrong(&step("the files"));
}

/// A folder of more files than one page holds: in the order of their numbers,
/// all chosen when all is asked for, to the trash and back; and files sent
/// while there is no connection, which go when it is back.
fn walk_many_files(browser: &mut Browser, base: &str, size: &str, phone: bool) {
    const FILES: &str = "window.paapeosShell.files";
    let holds = |many: usize| {
        format!("{FILES}?.place.path === 'many' && {FILES}.state === 'ready' && {FILES}.total === {many}")
    };
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    browser.eval(
        "window.paapeosShell.openFiles({ kind: 'folder', source: 'my-files', path: 'many' })",
    );
    browser.wait_for("the folder", &holds(MANY_FILES));
    assert_eq!(
        browser.eval(&format!(
            "{FILES}.entries.slice(0, 3).map(one => one.entry.name)"
        )),
        serde_json::json!(["photo 1.txt", "photo 2.txt", "photo 3.txt"]),
        "{size}"
    );
    assert_eq!(browser.eval(&format!("{FILES}.entries.length")), 100);
    if phone {
        browser.eval(&format!("{FILES}.choose([], true)"));
        browser.click("all of them", ".fx-all");
    } else {
        browser.eval("document.querySelector('.fx-scroll [data-id]').focus()");
        browser.key("a", 65, 2);
    }
    browser.wait_for(
        "all of them chosen",
        &format!("{FILES}.sel.size === {MANY_FILES}"),
    );
    browser.eval(&format!("{FILES}.deeds({FILES}.chosen()).trash.run()"));
    browser.wait_for("the empty folder", &holds(0));
    browser.wait_for(
        "the way back",
        "document.querySelector('.fx-toast .glass-toast__action')",
    );
    browser.click("all of them back", ".fx-toast .glass-toast__action");
    browser.wait_for("all of them again", &holds(MANY_FILES));

    // No connection: each file waits for it, and none is given up.
    browser.eval(
        "(() => { const fetch = window.fetch, data = new DataTransfer(); \
          window.connected = () => { window.fetch = fetch; dispatchEvent(new Event('online')); }; \
          window.fetch = (what, how) => String(what).includes('files_upload_open') ? Promise.reject(new TypeError('no connection')) : fetch(what, how); \
          for (const name of ['one', 'two', 'three']) data.items.add(new File([name], `sent ${name}.md`, { type: 'text/plain' })); \
          document.querySelector('.fx-scroll').dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: data })); })()",
    );
    browser.wait_for(
        "that it waits",
        &format!("document.querySelector('.fx-jobs')?.textContent.includes({FILES}.t('waits'))"),
    );
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(
        browser.eval("document.querySelectorAll('.fx-jobs li.failed').length"),
        0,
        "{size}"
    );
    browser.shot(&format!("{size}-files-5-waits"));
    browser.eval("window.connected()");
    browser.wait_for("the files that were sent", &holds(MANY_FILES + 3));
    browser.eval(&format!(
        "{FILES}.deeds(['one', 'two', 'three'].map(name => ({{ service: 'my-files', entry: {{ kind: 'file', name: `sent ${{name}}.md`, path: `many/sent ${{name}}.md` }} }}))).trash.run()"
    ));
    browser.wait_for("the folder as it was", &holds(MANY_FILES));

    // A phone turned on its side is short, and keeps the phone's screen.
    if phone {
        browser.emulate(851, 393, true, true);
        browser.wait_for(
            "the screen of a phone on its side",
            "document.querySelector('.mapp.fxw .fx-top')?.offsetWidth > 0 && !document.querySelector('.fx-cab')",
        );
        browser.wait_for("the same folder", &holds(MANY_FILES));
        browser.emulate(393, 851, true, true);
        browser.wait_for(
            "the screen of a phone",
            "document.querySelector('.mapp.fxw .fx-top')?.offsetWidth > 0 && !document.querySelector('.fx-cab')",
        );
        browser.wait_for("the same folder", &holds(MANY_FILES));
    }
    browser.nothing_went_wrong(&format!("{size}: many files"));
}

/// More than a page of a folder, which is 100.
const MANY_FILES: usize = 130;

#[test]
fn the_files_are_one_window_that_changes_and_takes_back() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let many = lab.dir.path().join("files").join("many");
    std::fs::create_dir_all(&many).expect("a folder");
    for number in 1..=MANY_FILES {
        std::fs::write(many.join(format!("photo {number}.txt")), "a photo").expect("a file");
    }
    let mut browser = Browser::start(&chromium);
    sign_in(&mut browser, &lab.url, &lab.token);
    for (size, width, height, phone) in [
        ("computer", 1440, 900, false),
        ("telephone", 393, 851, true),
    ] {
        browser.emulate(width, height, phone, true);
        walk_files(&mut browser, &lab.url, size, phone);
        walk_many_files(&mut browser, &lab.url, size, phone);
    }
}

/// Where the first thing `selector` finds stands: left, top, right, bottom.
fn stands(browser: &mut Browser, selector: &str) -> Vec<f64> {
    let at = browser.eval(&format!(
        "(r => [r.left, r.top, r.right, r.bottom])(document.querySelector(\"{selector}\").getBoundingClientRect())"
    ));
    serde_json::from_value(at).expect("four numbers")
}

/// Takes the window in front by its bar and lets it go at `to`; `on the way`
/// is what the page says before the button is up.
fn drag_window(browser: &mut Browser, to: (f64, f64), on_the_way: &str) -> serde_json::Value {
    let bar = stands(browser, "#wins>.on .tt");
    let from = (bar[0] + 40.0, f64::midpoint(bar[1], bar[3]));
    let mouse = |browser: &mut Browser, kind: &str, (x, y): (f64, f64)| {
        browser.call(
            "Input.dispatchMouseEvent",
            serde_json::json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1 }),
        );
    };
    mouse(browser, "mousePressed", from);
    for part in [0.1, 0.5, 1.0] {
        let along = |a: f64, b: f64| a + (b - a) * part;
        mouse(
            browser,
            "mouseMoved",
            (along(from.0, to.0), along(from.1, to.1)),
        );
    }
    let seen = browser.eval(on_the_way);
    mouse(browser, "mouseReleased", to);
    browser.wait_for("the window at rest", AT_REST);
    seen
}

/// The home nobody arranged, the dock, the windows and the control centre of a
/// computer.
fn walk_desk(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    // One thing that was read on each glass, and each leads somewhere.
    let glasses = browser.eval(
        "[...document.querySelectorAll('#glasses .wdg')].map(g => [g.querySelector('.wd-v').textContent.trim() !== '', !!g.dataset.open, !!g.getAttribute('aria-label')])",
    );
    let glasses: Vec<[bool; 3]> = serde_json::from_value(glasses).expect("the glasses");
    assert!((1..=4).contains(&glasses.len()), "{glasses:?}");
    assert!(glasses.iter().flatten().all(|one| *one), "{glasses:?}");
    // Nothing is told twice: no group, no icon of a place, one search beside
    // the dock's, the state with its count, and what plays only on its glass.
    assert_eq!(
        browser.eval(
            "[document.querySelectorAll('#pages [data-group]').length, ...['#everyday', '#b-search', '#b-health', '.isl'].map(q => document.querySelector(q)).map(e => !!e && e.getClientRects().length > 0)]"
        ),
        serde_json::json!([0, false, false, true, false])
    );
    // The dock has the places of every day, in the order of the menu.
    let same = browser.eval(
        "(dock => { const menu = [...document.querySelector('#launcher').content.querySelectorAll('.shelf .gi[data-key]')].map(a => a.dataset.key), at = dock.map(key => menu.indexOf(key)); return dock.length > 5 && dock.length <= 10 && at.every((n, i) => n >= 0 && (i === 0 || at[i - 1] < n)); })([...document.querySelectorAll('#dock .di.day')].map(d => d.dataset.key))",
    );
    assert_eq!(same, true, "the dock and the menu");
    browser.shot("desk-1-home");

    // A window is over the whole width, and the home steps back.
    let full = [8.0, 52.0, 1432.0, 804.0];
    browser.click("the media", "#dock .di[data-key='m:media']");
    browser.wait_for("its screen", "document.querySelector('#wins .on .scr')");
    browser.wait_for("the window at rest", AT_REST);
    assert_eq!(stands(browser, "#wins>.on"), full);
    assert_eq!(
        browser.eval("[getComputedStyle(document.querySelector('#workspace')).visibility, document.querySelector('#dock .di[data-key=\"m:media\"]').classList.contains('open')]"),
        serde_json::json!(["hidden", true])
    );
    browser.shot("desk-2-window");
    // Another one stands over it, and by the keys they share the width.
    browser.click("the files", "#dock .di[data-key='s:files']");
    browser.wait_for(
        "its screen",
        "document.querySelector('#wins .on.fxw .fx-scroll [data-id]') && document.querySelectorAll('#wins>.under').length === 1",
    );
    let (left, right) = ([8.0, 52.0, 716.0, 804.0], [724.0, 52.0, 1432.0, 804.0]);
    browser.key("ArrowLeft", 37, 3);
    browser.wait_for("the halves at rest", AT_REST);
    assert_eq!(stands(browser, "#wins>.on"), left);
    assert_eq!(stands(browser, "#wins>:not(.on)"), right);
    assert_eq!(
        browser.eval("document.querySelectorAll('#wins>.under').length"),
        0
    );
    browser.shot("desk-3-halves");
    // By its bar to the other edge: a pane shows the place, and they change.
    let pane =
        "[document.querySelector('#snap').hidden, document.querySelector('#snap').dataset.place]";
    let seen = drag_window(browser, (1436.0, 400.0), pane);
    assert_eq!(seen, serde_json::json!([false, "right"]));
    assert_eq!(stands(browser, "#wins>.on"), right);
    assert_eq!(stands(browser, "#wins>:not(.on)"), left);
    // Anywhere else it is loose, where it was let go, and up it is whole.
    let seen = drag_window(browser, (800.0, 300.0), pane);
    assert_eq!(seen[0], true, "no pane away from an edge");
    let loose = stands(browser, "#wins>.on");
    assert!(
        loose[2] - loose[0] < 1000.0 && loose[1] > 200.0,
        "{loose:?}"
    );
    browser.shot("desk-4-loose");
    drag_window(browser, (800.0, 4.0), pane);
    assert_eq!(stands(browser, "#wins>.on"), full);
    // The menu of the window says the same places in words.
    browser.click("the menu of the window", "#b-window");
    browser.click(
        "the right half",
        "#layers [role=menuitem][data-stand=right]",
    );
    browser.wait_for("the halves at rest", AT_REST);
    assert_eq!(stands(browser, "#wins>.on"), right);
    // Closed one by one, the home is back.
    for _ in 0..2 {
        browser.click("closing it", "#wins>.on .ctl2 .wc:last-child");
    }
    browser.wait_for(
        "the home",
        "!document.querySelector('#wins>*') && getComputedStyle(document.querySelector('#workspace')).visibility === 'visible'",
    );
    browser.nothing_went_wrong("the windows of a computer");

    // What closes and what opens at once, as the control centre and the panel
    // that adds a device, keep the page: the way back is one step, here.
    for _ in 0..3 {
        browser.eval(
            "['pushStep', 'dropStep', 'pushStep', 'pushStep', 'dropStep'].forEach(step => window.paapeosShell[step]())",
        );
        browser.wait_for("one step", "history.state?.shell === 1");
        browser.eval("window.paapeosShell.dropStep()");
        browser.wait_for(
            "no step, in the same page",
            "history.state === null && location.pathname === '/shell'",
        );
    }

    // The control centre: the four themes, less motion and no blur, each at
    // once, and what this device was asked stays with it.
    browser.click("the control centre", "#b-control");
    browser.wait_for(
        "its themes",
        "document.querySelectorAll('#layers .cs [data-light]').length === 4",
    );
    browser.shot("desk-5-control");
    let lit = "getComputedStyle(document.documentElement).getPropertyValue('--lit').trim()";
    for (theme, moon) in [
        ("clear", "#ee4468"),
        ("deep-blue", "#7fb2ff"),
        ("graphite", "#d8d9dd"),
        ("cyberpunk", "#ff3d63"),
    ] {
        browser.click("a theme", &format!("#layers .cs [data-light='{theme}']"));
        browser.wait_for(
            &format!("the light of {theme}"),
            &format!("{lit} === '{moon}' && document.querySelector('#os').hasAttribute('data-moon') && document.querySelector('#layers .cs [data-light=\"{theme}\"]').getAttribute('aria-pressed') === 'true'"),
        );
    }
    browser.click("no blur", "#layers .cs [data-switch=solid]");
    assert_eq!(
        browser.eval("[document.querySelector('#os').dataset.glass, getComputedStyle(document.querySelector('#dock .gl')).backdropFilter, document.querySelector('#layers .cs [data-switch=solid]').getAttribute('aria-checked')]"),
        serde_json::json!(["solid", "none", "true"])
    );
    browser.click("less motion", "#layers .cs [data-switch=still]");
    assert_eq!(
        browser.eval("document.querySelector('#os').dataset.motion"),
        "none"
    );
    clear_windows(browser);
    browser.open(&format!("{base}/shell?again"));
    home(browser);
    browser.wait_for(
        "both, on this device",
        "document.querySelector('#os').dataset.glass === 'solid' && document.querySelector('#os').dataset.motion === 'none'",
    );
    browser.eval("['solid', 'still'].forEach(k => localStorage.removeItem('paapeos.shell.' + k))");

    // A place taken off the dock does not come back, and may be put there.
    let docked = "!!document.querySelector('#dock .di.mv[data-key=\"s:files\"]')";
    for (from, word, then) in [
        ("#dock .di[data-key='s:files']", "unpin", false),
        ("#wins .on", "", false),
    ] {
        if word.is_empty() {
            clear_windows(browser);
            browser.open(&format!("{base}/shell?dock"));
            home(browser);
        } else {
            browser.eval(&format!("document.querySelector(\"{from}\").dispatchEvent(new MouseEvent('contextmenu', {{ bubbles: true, cancelable: true }}))"));
            browser.eval(&format!("[...document.querySelectorAll('#layers .cm [role=menuitem]')].find(b => b.textContent === paapeosShell.T.{word}).click()"));
        }
        browser.wait_for("the dock", &format!("{docked} === {then}"));
    }
    assert_eq!(
        browser.eval(
            "paapeosShell.savePrefs(prefs => { prefs.arrangement = {}; prefs.theme = 'default'; })"
        ),
        true
    );
    browser.nothing_went_wrong("the control centre and the dock");
}

/// The home and the shell nobody arranged: on a computer, and what a phone
/// shows in place of the dock's places.
#[test]
fn a_computer_has_a_dock_windows_side_by_side_and_a_control_centre() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    let base = &lab.url;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, base, &lab.token);
    browser.eval("localStorage.setItem('paapeos.shell.single', '1')");
    walk_desk(browser, base);

    browser.emulate(393, 851, true, true);
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    // The places of every day are on the home, whole over the dock, and the
    // dock does not say them again: the search takes their room.
    assert_eq!(
        browser.eval(
            "(grid => [grid.length <= 8 && grid.length > 3, grid.every(g => g.getBoundingClientRect().bottom <= document.querySelector('#dock').getBoundingClientRect().top), \
              [...document.querySelectorAll('#dock .day')].some(d => d.getClientRects().length), document.querySelector('#dock [data-sys=search]').offsetWidth > 200])([...document.querySelectorAll('#everyday .gi')])"
        ),
        serde_json::json!([true, true, false, true])
    );
    assert_eq!(sticking_out(browser), "");
    browser.shot("desk-phone-home");
    browser.click("the control centre", "#b-control");
    browser.wait_for(
        "its themes",
        "document.querySelector('#layers .cs.from-top [data-light]')",
    );
    browser.wait_for("the sheet at rest", AT_REST);
    assert_eq!(sticking_out(browser), "");
    browser.shot("desk-phone-control");
    browser.eval("history.back()");
    browser.wait_for("the home", "!document.querySelector('#layers>*')");
    browser.nothing_went_wrong("the home of a phone");
}

/// Windows stay in this browser across a reload: the same place and size,
/// the minimized ones still in the dock; a window with a password form is not
/// kept.
#[test]
#[rustfmt::skip]
fn open_windows_come_back_after_a_reload_and_minimized_stay_in_the_dock() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    browser.emulate(1440, 900, false, true);
    sign_in(&mut browser, base, &lab.token);
    clear_windows(&mut browser);
    browser.open(&format!("{base}/shell"));
    home(&mut browser);
    open_window(&mut browser, "module:apps");
    browser.wait_for(
        "the window of the apps",
        "document.querySelector('#wins .win .wb .scr')",
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.eval("document.querySelector('#wins>.on').focus()");
    browser.key("ArrowDown", 40, 3);
    browser.wait_for(
        "a loose window",
        "document.querySelector('#wins>.on').dataset.place === 'free'",
    );
    browser.key("ArrowRight", 39, 1);
    let at = "(() => { const w = document.querySelector('#wins>.on'); return [w.dataset.place, w.style.left, w.style.top, w.style.width, w.style.height]; })()";
    let before = browser.eval(at);
    open_window(&mut browser, "module:media");
    browser.wait_for(
        "two windows",
        "document.querySelectorAll('#wins>.win').length === 2 && document.querySelectorAll('#wins>.win .wb .scr').length === 2",
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.click(
        "minimizing the front window",
        "#wins>.on .ctl2 .wc:first-child",
    );
    browser.wait_for(
        "a window in the dock",
        "document.querySelector('#wins>.win[hidden]') && document.querySelector('#dock .di[data-key=\"m:media\"]').classList.contains('open')",
    );
    browser.call("Page.reload", serde_json::json!({}));
    home(&mut browser);
    browser.wait_for(
        "the windows again",
        "document.querySelectorAll('#wins>.win').length === 2 && document.querySelectorAll('#wins>.win .wb .scr').length === 2",
    );
    browser.wait_for("the window at rest", AT_REST);
    assert_eq!(
        browser.eval(at),
        before,
        "the place and size of the window after a reload"
    );
    assert_eq!(
        browser.eval(
            "[document.querySelectorAll('#wins>.win[hidden]').length, document.querySelector('#dock .di[data-key=\"m:media\"]').classList.contains('open')]"
        ),
        serde_json::json!([1, true]),
        "the minimized window after a reload"
    );

    // A form with a password is not kept.
    browser.eval(
        "(() => { const S = window.paapeosShell; for (const w of [...S.window.W.values()]) if (w.el.hidden) S.window.closeWin(w, true); })()",
    );
    browser.eval(
        "document.querySelector('#wins>.win .wb .scr').append(Object.assign(document.createElement('form'), { innerHTML: '<input type=password name=password>' }))",
    );
    browser.call("Page.reload", serde_json::json!({}));
    home(&mut browser);
    browser.wait_for("no window kept", "!document.querySelector('#wins>.win')");
    browser.nothing_went_wrong("the windows after a reload");
}

/// The rules of what comes back: no more than six windows, a place that is
/// gone skipped in silence, an address that names a place in front, and no
/// window of another person.
#[test]
#[rustfmt::skip]
fn windows_follow_the_rules_of_a_reload() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    browser.emulate(1440, 900, false, true);
    sign_in(&mut browser, base, &lab.token);
    clear_windows(&mut browser);
    browser.open(&format!("{base}/shell"));
    home(&mut browser);
    let opens = [
        "module:apps", "module:media", "module:security", "module:storage",
        "module:infra", "section:projects", "section:updates",
    ]
    .map(|open| serde_json::to_string(open).expect("a string"))
    .join(",");
    browser.eval(&format!(
        "(() => {{ const S = window.paapeosShell; [{opens}].forEach(open => S.open(open, null, null)); }})()"
    ));
    browser.wait_for("seven windows", "document.querySelectorAll('#wins>.win').length === 7");
    browser.wait_for("the windows at rest", AT_REST);
    browser.call("Page.reload", serde_json::json!({}));
    home(&mut browser);
    browser.wait_for("six windows", "document.querySelectorAll('#wins>.win').length === 6");
    browser.wait_for("the windows at rest", AT_REST);
    browser.nothing_went_wrong("no more than six windows");

    // A place that is gone from the page is skipped without asking for it.
    clear_windows(&mut browser);
    browser.open(&format!("{base}/shell?gone"));
    home(&mut browser);
    open_window(&mut browser, "module:apps");
    browser.wait_for("its window", "document.querySelector('#wins .win .wb .scr')");
    browser.eval("for (const w of window.paapeosShell.window.W.values()) w.reopen = { open: 'module:gone' }");
    browser.call("Page.reload", serde_json::json!({}));
    home(&mut browser);
    browser.wait_for("no window of a gone place", "!document.querySelector('#wins>.win')");
    browser.nothing_went_wrong("a place that is gone");

    // The address opens its place in front of what came back.
    open_window(&mut browser, "module:media");
    browser.wait_for("its window", "document.querySelector('#wins .win .wb .scr')");
    browser.leave();
    browser.open(&format!("{base}/shell?place#settings"));
    home(&mut browser);
    browser.wait_for(
        "the address in front",
        "document.querySelectorAll('#wins>.win').length === 2 && document.querySelector('#wins>.on .cfg')",
    );
    browser.nothing_went_wrong("the address of a place");

    // Another person's windows are not brought back.
    clear_windows(&mut browser);
    browser.open(&format!("{base}/shell?ana"));
    home(&mut browser);
    open_window(&mut browser, "module:apps");
    browser.wait_for("her window", "document.querySelector('#wins .win .wb .scr')");
    sign_in(&mut browser, base, &lab.members[1]);
    home(&mut browser);
    assert_eq!(
        browser.eval("document.querySelectorAll('#wins>.win').length"),
        0,
        "another person's window came back"
    );
    browser.nothing_went_wrong("another person's window");
}

/// Transparency reaches every piece of glass: the bar, the dock, the home
/// cards, a group's panel, All apps and its search; with glass and crystal
/// the picture behind each is blurred.
#[test]
#[rustfmt::skip]
fn transparency_reaches_every_piece_of_the_shell() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    browser.emulate(1440, 900, false, true);
    sign_in(&mut browser, base, &lab.token);
    arrange_by_hand(&mut browser, base);
    clear_windows(&mut browser);
    browser.open(&format!("{base}/shell"));
    home(&mut browser);
    let read = |browser: &mut Browser, selectors: &[&str]| -> (serde_json::Value, serde_json::Value) {
        let list = selectors.iter().map(|s| serde_json::to_string(s).expect("a selector")).collect::<Vec<_>>().join(",");
        let sample = format!(
            "((sels) => sels.map(sel => {{ const el = document.querySelector(sel); \
             if (!el) return null; const cs = getComputedStyle(el); \
             return [cs.backgroundColor, cs.backdropFilter]; }}))([{list}])"
        );
        let put = |browser: &mut Browser, ga: &str, gw: &str, gd: &str, gb: &str| {
            browser.eval(&format!(
                "(() => {{ if (!window.still) {{ window.still = new CSSStyleSheet(); window.still.replaceSync('*,*::before,*::after{{transition:none!important}}'); \
                 document.adoptedStyleSheets = [...document.adoptedStyleSheets, window.still]; }} \
                 const r = document.documentElement.style; \
                 r.setProperty('--ga', '{ga}'); r.setProperty('--gw', '{gw}'); \
                 r.setProperty('--gd', '{gd}'); r.setProperty('--gb', '{gb}'); \
                 r.setProperty('--seen', 'saturate(1.8) contrast(0.55) brightness(0.70)'); }})()"
            ));
        };
        put(browser, "1.000", "1.000", "1.000", "8px");
        let opaque = browser.eval(&sample);
        put(browser, "0.380", "0.460", "0.200", "38px");
        let clear = browser.eval(&sample);
        (opaque, clear)
    };
    let check = |selectors: &[&str], opaque: serde_json::Value, clear: serde_json::Value| {
        for (i, sel) in selectors.iter().enumerate() {
            assert_ne!(opaque[i][0], clear[i][0], "{sel}: the tint does not change");
            // Its own blur, or the lens that has the blur in it: the shell
            // gives a piece its lens a moment after it is drawn.
            let behind = clear[i][1].as_str().unwrap_or_default();
            assert!(
                behind.contains("blur(") || behind.contains("#lens-"),
                "{sel}: no blur behind it in crystal: {behind}"
            );
        }
    };

    let pieces = ["#bar .pil .gl", "#dock .caps .gl", ".finder .gl", ".group-entry", ".wdg .gl"];
    let (opaque, clear) = read(&mut browser, &pieces);
    check(&pieces, opaque, clear);

    browser.click("a group", "#pages [data-group='media'][aria-haspopup='dialog']");
    browser.wait_for("the group panel", "document.querySelector('#layers .pop .gi')");
    let pieces = ["#layers .pop"];
    let (opaque, clear) = read(&mut browser, &pieces);
    check(&pieces, opaque, clear);
    browser.key("Escape", 27, 0);
    browser.wait_for("the panel closed", "!document.querySelector('#layers .pop')");

    browser.click("All apps", "#dock [data-sys='launcher']");
    browser.wait_for("the launcher", "document.querySelector('.lpw .gi')");
    browser.wait_for(
        "the launcher at rest",
        "document.querySelector('.lpw').getAnimations().every(one => one.playState === 'finished')",
    );
    let pieces = [".lpw", ".lpw .glass-input", ".lpw .shelf"];
    let (opaque, clear) = read(&mut browser, &pieces);
    check(&pieces, opaque, clear);
    browser.eval("for (const p of ['--ga','--gw','--gd','--gb','--seen']) document.documentElement.style.removeProperty(p)");
    browser.nothing_went_wrong("transparency in the shell");
}

/// What a wide window holds stands whole in it: the map of the network laid
/// out for its room, the tabs of the network on the line of the title also
/// over a page that scrolls, and a page with its first number large beside
/// its lists. A loose window is never left under the dock.
fn walk_wide_window(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "network:map");
    browser.wait_for(
        "the map, laid out for the room of its box",
        "(fig => fig && fig.room && fig.querySelector('svg')?.getAttribute('viewBox') === `0 0 ${fig.room[0]} ${fig.room[1]}`)(document.querySelector('#wins .on .fig.k-map'))",
    );
    browser.wait_for("the window at rest", AT_REST);
    // Every thing of it is in sight at its real size, and nothing scrolls.
    assert_eq!(
        browser.eval(
            "(fig => { const box = fig.getBoundingClientRect(), svg = fig.querySelector('svg'), things = [...fig.querySelectorAll('.alvos rect[role=button]')]; \
             return [fig.scrollHeight <= fig.clientHeight, things.length > 3, \
               things.every(r => (b => b.top >= box.top - 1 && b.bottom <= box.bottom + 1 && b.left >= box.left - 1 && b.right <= box.right + 1)(r.getBoundingClientRect())), \
               Math.abs(svg.getBoundingClientRect().width - fig.room[0]) < 2, \
               [...svg.querySelectorAll('text')].every(t => Number(t.getAttribute('font-size')) >= 12)]; })(document.querySelector('#wins .on .fig.k-map'))"
        ),
        serde_json::json!([true, true, true, true, true]),
        "the map in its window"
    );
    // The controls of the window stay at its right, clear of the tabs.
    let apart = "(win => win.querySelector('.pbar').getBoundingClientRect().right <= win.querySelector('.ctl2').getBoundingClientRect().left && win.querySelector('.ctl2').getBoundingClientRect().right <= win.getBoundingClientRect().right)(document.querySelector('#wins .on'))";
    assert_eq!(browser.eval(apart), true, "the tabs and the controls");
    browser.shot("wide-1-map");

    // A tab that is a page: its tabs stand on the line of the title, over
    // nothing of the page, and there is one bar of them.
    browser.click("the addresses", "#wins .on .cab .pbar button:nth-child(3)");
    browser.wait_for(
        "the page of the addresses",
        "document.querySelector('#wins .on .tb>.pbar [aria-current]') && document.querySelector('#wins .on .place .pflow>*')",
    );
    browser.wait_for("the window at rest", AT_REST);
    assert_eq!(
        browser.eval(
            "(win => { const at = q => win.querySelector(q).getBoundingClientRect(), bar = at('.tb>.pbar'), line = at('.tb'); \
             return [bar.top >= line.top && bar.bottom <= line.bottom, bar.bottom <= at('.wb').top + 1, win.querySelectorAll('.pbar').length, \
               win.querySelector('.pbar [aria-current]') === win.querySelectorAll('.pbar button')[2]]; })(document.querySelector('#wins .on'))"
        ),
        serde_json::json!([true, true, 1, true]),
        "the tabs over a page"
    );
    assert_eq!(browser.eval(apart), true, "the tabs and the controls");
    // What the page says stands at the left, its first number large, and
    // its lists beside it.
    let page = "#wins .on .place>.pflow";
    assert_eq!(
        browser.eval(&format!(
            "(page => {{ const hero = page.querySelector(':scope>.hero'), edge = hero.getBoundingClientRect().right, rest = [...page.children].filter(e => e !== hero); \
             return [getComputedStyle(page).display, parseFloat(getComputedStyle(hero.querySelector('.hv .bv')).fontSize) >= 52, \
               getComputedStyle(hero.querySelector('.facts>div')).display, rest.length > 0 && rest.every(e => e.getBoundingClientRect().left >= edge)]; }})(document.querySelector('{page}'))"
        )),
        serde_json::json!(["grid", true, "none", true]),
        "a page in a wide window"
    );
    browser.shot("wide-2-page");
    // In half the width the page is one column again, and says its first
    // number once.
    browser.key("ArrowLeft", 37, 3);
    browser.wait_for(
        "the page in one column",
        &format!("getComputedStyle(document.querySelector('{page}')).display !== 'grid' && getComputedStyle(document.querySelector('{page} .hv')).display === 'none'"),
    );
    assert_eq!(
        browser.eval(&format!(
            "getComputedStyle(document.querySelector('{page} .facts>div')).display"
        )),
        "flex"
    );
    // Back on the map the bar of the title is the figure's own again.
    browser.key("ArrowUp", 38, 3);
    browser.click("the map", "#wins .on .tb>.pbar button:nth-child(1)");
    browser.wait_for(
        "the map again",
        "document.querySelector('#wins .on .cab .pbar [aria-current]') && !document.querySelector('#wins .on .tb>.pbar') && document.querySelector('#wins .on .fig.k-map svg')",
    );

    // A loose window moved down by the keys stops with its bar over the dock.
    browser.key("ArrowDown", 40, 3);
    browser.wait_for(
        "a loose window",
        "document.querySelector('#wins .on').dataset.place === 'free'",
    );
    browser.eval("document.querySelector('#wins .on').focus()");
    for _ in 0..40 {
        browser.key("ArrowDown", 40, 1);
    }
    browser.wait_for("the window at rest", AT_REST);
    let (bar, dock) = (stands(browser, "#wins>.on .tb"), stands(browser, "#dock"));
    assert!(bar[3] <= dock[1], "the bar {bar:?} over the dock {dock:?}");
    assert!(bar[1] > 400.0, "it went down: {bar:?}");
    browser.key("Escape", 27, 0);
    browser.nothing_went_wrong("a wide window");
}

/// The pages of a computer at 1920x1080 use its whole width and height: a
/// screen with a figure has its answer beside the drawing and its lists at
/// the right, and Settings shows its parts as cards with no empty heading.
#[test]
fn the_pages_at_a_computer_size_use_the_whole_window() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(1920, 1080, false, true);
    sign_in(browser, &lab.url, &lab.token);
    for path in ["/sections/study", "/vault", "/agents"] {
        clear_windows(browser);
        browser.open(&format!("{}{path}", lab.url));
        browser.wait_for(
            "a page with a figure",
            "document.readyState === 'complete' && document.querySelector('#main>.figure') && document.querySelector('#main>.answer')",
        );
        let layout = browser.eval(
            "(() => { const main = document.querySelector('#main').getBoundingClientRect(), \
               fig = document.querySelector('#main>.figure').getBoundingClientRect(), \
               ans = document.querySelector('#main>.answer').getBoundingClientRect(), \
               list = document.querySelector('#main>.shelf')?.getBoundingClientRect(); \
               return [main.height >= innerHeight - 1, main.width >= innerWidth * .8, fig.width > 300, \
                 fig.left >= ans.right, fig.right <= innerWidth, \
                 !list || (fig.right <= list.left && list.right <= innerWidth + 1)]; })()",
        );
        assert_eq!(
            layout,
            serde_json::json!([true, true, true, true, true, true]),
            "{path}"
        );
    }
    // Study names its decks and the button that makes one.
    browser.open(&format!("{}/sections/study", lab.url));
    browser.wait_for(
        "the deck and its form",
        "document.querySelector('#main>.figure') && document.querySelector('#main form input[name=name]') && document.querySelector('#main').textContent.includes('Castellano B1')",
    );
    // The vault names itself, never a broken address.
    browser.open(&format!("{}/vault", lab.url));
    browser.wait_for(
        "the vault's card",
        "document.querySelector('#main .card h3') && !document.querySelector('#main .card h3').textContent.includes('://') && document.querySelector('#main .card h3').textContent.trim() !== ''",
    );
    // Settings shows its parts as cards, without a blank heading.
    browser.open(&format!("{}/settings", lab.url));
    browser.wait_for(
        "the settings cards",
        "document.readyState === 'complete' && document.querySelector('#main table tbody')",
    );
    assert_eq!(
        browser.eval(
            "(() => { const t = document.querySelector('#main table'), h = t.querySelector('thead'), \
               cards = [...t.querySelectorAll('tbody>tr')]; \
               return [cards.length > 4, getComputedStyle(h).display, getComputedStyle(t.querySelector('tbody')).display, \
                 t.getBoundingClientRect().width > innerWidth * .75]; })()",
        ),
        serde_json::json!([true, "none", "grid", true]),
        "Settings at a computer's size"
    );
    browser.nothing_went_wrong("wide pages");
}

/// What runs where, and what opens it (ADR 92): in Tools, in the sheet, on the
/// map and in the settings, for whoever may see the machines.
#[test]
fn each_service_says_its_machine_and_opens_at_its_host() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::with_places();
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    let base = &lab.url;
    sign_in(browser, base, &lab.token);
    for (size, width, height, phone) in [("desktop", 1440, 900, false), ("phone", 390, 844, true)] {
        browser.emulate(width, height, phone, true);
        // The page has a deadline: what was read before is what it draws.
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        for list in ["services", "apps"] {
            let read = ask(browser, "GET", &format!("/api/v1/{list}"), "");
            assert!(!read.is_null(), "{size}: the {list}");
        }
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        browser.eval("window.paapeosShell.services(null)");
        browser.wait_for("the tools", "document.querySelector('#wins .sv')");
        browser.shot(&format!("{size}-places-icons"));
        browser.click("the list", "#wins [data-look='list']");
        browser.wait_for("a list", "document.querySelector('#wins .svg.as-list')");
        browser.shot(&format!("{size}-places-list"));
        let said = browser.eval(
            "Object.fromEntries(['svc:wiki', 'svc:board', 'svc:queue', 'svc:scanner', 'svc:copies', 'web:charts'] \
               .map(key => [key, document.querySelector(`#wins .sv[data-key='${key}'] .svm`)?.textContent ?? null]))",
        );
        assert_eq!(
            said,
            serde_json::json!({
                "svc:wiki": "node-1, node-2 \u{b7} wiki.homelab.example",
                "svc:board": "node-3 \u{b7} board.homelab.example",
                "svc:queue": "node-2",
                "svc:scanner": "backup-1 \u{b7} 192.0.2.30:8081",
                // The program of the copies is no tool: Storage has it.
                "svc:copies": null,
                "web:charts": "node-2 \u{b7} charts.homelab.example",
            }),
            "{size}"
        );
        assert_eq!(sticking_out(browser), "", "{size}");
        let stored = ask(
            browser,
            "POST",
            "/api/v1/ui/open",
            r#"{ kind: 'module', module: 'storage' }"#,
        );
        assert!(
            stored.to_string().contains("http://192.0.2.30:8080"),
            "{size}: Storage leads to the program of the copies: {stored}"
        );
        for (id, opens) in [
            ("wiki", Some("https://wiki.homelab.example")),
            ("queue", None),
        ] {
            clear_windows(browser);
            browser.open(&format!("{base}/shell"));
            home(browser);
            browser.eval("window.paapeosShell.services(null)");
            browser.click("a service", &format!("#wins .sv[data-svc='{id}']"));
            browser.wait_for("its sheet", "document.querySelector('#wins .fit .h1')");
            browser.shot(&format!("{size}-places-{id}"));
            let to = browser.eval(
                "document.querySelector('#wins .fit').parentElement.querySelector('.acts a')?.getAttribute('href') ?? null",
            );
            assert_eq!(to, serde_json::json!(opens), "{size}: {id}");
        }
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, "network:map");
        browser.wait_for(
            "the map",
            "document.querySelector('#wins .fr .k-map .alvos')",
        );
        browser.wait_for("the window at rest", AT_REST);
        browser.shot(&format!("{size}-places-map"));
        clear_windows(browser);
        browser.open(&format!("{base}/shell?settings=services#settings"));
        browser.click(
            "the services of the settings",
            "#wins .sb[data-place='services']",
        );
        browser.wait_for("the services", "document.querySelector('#wins .wb .scr')");
        // What was written and what was found differ, and that is said here.
        let differ = "[...document.querySelectorAll('#wins .scr tr')].filter(row => /node-1/.test(row.textContent) && /node-3/.test(row.textContent))";
        assert_eq!(browser.eval(&format!("{differ}.length")), 1, "{size}");
        browser.eval(&format!(
            "{differ}[0].scrollIntoView({{ block: 'center' }})"
        ));
        browser.shot(&format!("{size}-places-settings"));
        clear_windows(browser);
        browser.open(&format!("{base}/services"));
        browser.wait_for(
            "the page of the services",
            "document.querySelector('table')",
        );
        browser.shot(&format!("{size}-places-services"));
        browser.nothing_went_wrong(&format!("{size}: what runs where"));
    }
}

#[test]
fn a_wide_window_holds_the_map_whole_and_a_page_beside_its_first_number() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    let base = &lab.url;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, base, &lab.token);
    browser.eval("localStorage.setItem('paapeos.shell.single', '1')");
    walk_wide_window(browser, base);
    browser.emulate(1920, 1080, false, true);
    walk_wide_window(browser, base);

    // On a phone a window has the icon of its app beside its title, in a
    // page and over a figure.
    browser.emulate(393, 851, true, true);
    for (open, line) in [("section:money", ".tb"), ("network:map", ".cab")] {
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, open);
        browser.wait_for(
            "its screen",
            &format!("document.querySelector('#wins .on {line} .ic') && document.querySelector('#wins .on .scr')"),
        );
        browser.wait_for("the window at rest", AT_REST);
        let title = if line == ".tb" { ".tt" } else { ".h" };
        assert_eq!(
            browser.eval(&format!(
                "(line => {{ const icon = line.querySelector(':scope>.ic').getBoundingClientRect(), title = line.querySelector('{title}').getBoundingClientRect(); \
                 return [icon.width >= 28, icon.right <= title.left, icon.top < title.bottom && icon.bottom > title.top]; }})(document.querySelector('#wins .on {line}'))"
            )),
            serde_json::json!([true, true, true]),
            "{open}"
        );
        assert_eq!(sticking_out(browser), "");
    }
    browser.shot("wide-phone-title");
    browser.nothing_went_wrong("a phone's window");
}

#[test]
fn a_network_nobody_described_is_drawn_as_it_measured_itself() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::measured();
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    let base = &lab.url;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, base, &lab.token);
    browser.eval("localStorage.setItem('paapeos.shell.single', '1')");
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    // Five machines, the router, a printer and a television, each at one of two
    // points, and the edge between the two.
    eventually("the rounds that place every device", || {
        let graph = ask(
            browser,
            "GET",
            "/api/v1/infra/topology?view=physical",
            "undefined",
        );
        let links = graph["links"].as_array()?;
        let measured = links.iter().filter(|link| link["source"] == "measured");
        let count = measured.count();
        eprintln!("{count} of 9 places are measured");
        (count == 9).then_some(())
    });
    for (width, height, phone) in [(1440, 900, false), (393, 851, true)] {
        browser.emulate(width, height, phone, true);
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
        home(browser);
        open_window(browser, "network:map");
        browser.wait_for(
            "the map",
            "document.querySelectorAll('#wins .on .k-map .alvos [role=button]').length >= 10",
        );
        browser.wait_for("the window at rest", AT_REST);
        browser.shot(&format!("map-measured-{width}"));
        let said = browser.eval(
            "[...document.querySelectorAll('#wins .on .k-map .alvos [role=button]')].map(one => one.getAttribute('aria-label')).join('\\n')",
        );
        let said = said.as_str().expect("the words of the map");
        for name in [
            "Switch detected",
            "Meeting point",
            "Office printer",
            "Living room",
            "nas-1",
        ] {
            assert!(said.contains(name), "{width}: no {name} in {said}");
        }
        assert!(
            !said.contains("Tablet"),
            "{width}: placed without a cable: {said}"
        );
        assert_eq!(sticking_out(browser), "", "{width}");
        // The list behind it says in words how sure each place is.
        browser.eval("document.querySelector('#wins .on .lst').click()");
        let list = "document.querySelector('#wins .on .tray.open')";
        browser.wait_for("the list", list);
        browser.wait_for("the list at rest", AT_REST);
        let said = browser.eval(&format!("{list}.textContent"));
        let said = said.as_str().expect("the words of the list");
        for words in [
            "Found on the network",
            "A switch that serves one device alone",
            "Tabletnot known",
            "Office printermeasured",
        ] {
            assert!(said.contains(words), "{width}: no {words} in {said}");
        }
        browser.eval(&format!(
            "[...{list}.querySelectorAll('*')].find(one => !one.children.length && one.textContent.trim() === 'Found on the network')?.scrollIntoView({{ block: 'start' }})"
        ));
        browser.shot(&format!("map-measured-list-{width}"));
        // Each row opens the whole of it, with the reason.
        let sheet = "document.querySelector('#wins .on .tray[data-tray=one].open')";
        for (device, words) in [
            ("Tablet", "Not known: it has no cable to measure"),
            ("Office printer", "Joined at the same point as"),
        ] {
            browser.eval(&format!(
                "[...document.querySelectorAll('#wins .on .tray .rw')].filter(row => row.querySelector('b').textContent === '{device}').pop().click()"
            ));
            browser.wait_for(
                "the sheet of a device",
                &format!("{sheet} && {sheet}.textContent.includes('{words}')"),
            );
            browser.wait_for("the sheet at rest", AT_REST);
            browser.shot(&format!(
                "map-measured-{}-{width}",
                device.to_lowercase().replace(' ', "-")
            ));
            browser.key("Escape", 27, 0);
            browser.wait_for("the sheet closed", &format!("!{sheet}"));
        }
        browser.nothing_went_wrong(&format!("the measured map at {width}"));
    }
}

/// What sticks out of the screen on the page that is open, if anything: the
/// outermost elements, so that the repair starts there.
fn sticking_out(browser: &mut Browser) -> String {
    // Between two pages there is a document with nothing in it.
    browser.wait_for(
        "a page",
        "document.readyState === 'complete' && document.body",
    );
    let out = browser.eval(
        "(() => { const w = document.documentElement.clientWidth, \
         out = e => { const r = e.getBoundingClientRect(); return r.height > 0 && r.right > w + 1; }; \
         if (document.documentElement.scrollWidth <= w + 1) return ''; \
         return [...document.querySelectorAll('body *')] \
           .filter(e => out(e) && (e.parentElement === document.body || !out(e.parentElement))) \
           .slice(0, 4).map(e => e.tagName.toLowerCase() + '.' + (e.getAttribute('class') || '') + ' in ' \
             + e.parentElement.tagName.toLowerCase() + '.' + (e.parentElement.getAttribute('class') || '') \
             + ' to ' + Math.round(e.getBoundingClientRect().right) + ' px: ' + e.textContent.trim().slice(0, 50)) \
           .join(' | ') || 'something not seen'; })()",
    );
    out.as_str().unwrap_or_default().to_owned()
}

/// The panel of a page of signing in or approving: its title and what is
/// pressed next are on the screen, not under its edge, at this height and on
/// the shortest phone.
fn in_sight(browser: &mut Browser, what: &str, pressed: &str, (width, height): (u32, u32)) {
    for tall in [height, 640] {
        browser.emulate(width, tall, true, false);
        let seen = browser.eval(&format!(
            "[document.querySelector('h1'), ...document.querySelectorAll('{pressed}')].map(e => {{ \
             const r = e.getBoundingClientRect(); return [Math.round(r.top), Math.round(r.bottom)]; }})"
        ));
        let seen: Vec<(i64, i64)> = serde_json::from_value(seen).expect("places");
        assert!(seen.len() > 1, "{what}: no {pressed}");
        assert!(
            seen.iter()
                .all(|(top, bottom)| *top >= 0 && *bottom <= i64::from(tall)),
            "{what} at {width} by {tall}: {seen:?}"
        );
    }
    browser.emulate(width, height, true, false);
}

/// The pages of signing in and approving (ADR 86), in Portuguese, with a
/// finger: a browser asks, and the operator lets it in as a new user by
/// choosing its code, or would type it for more than a member.
fn walk_letting_in(
    browser: &mut Browser,
    base: &str,
    token: &str,
    size: (u32, u32),
    look: &mut impl FnMut(&mut Browser, String),
) {
    const READY: &str = "document.readyState === 'complete'";
    let (width, _) = size;
    let name = format!("Bo {width}");
    browser.speak("pt");
    browser.forget();
    clear_windows(browser);
    browser.open(&format!("{base}/login"));
    if width == 360 {
        // Nobody signed in to this server yet: it asks by itself.
        browser.wait_for("the initial setup", "document.querySelector('.line code')");
        browser.wait_for("its page", READY);
        let shown = browser.eval("document.querySelector('main').innerText");
        let shown = shown.as_str().unwrap_or_default().to_owned();
        assert!(shown.contains("Configuração inicial"), "{shown}");
        assert!(shown.contains("approve"), "{shown}");
        look(browser, format!("the initial setup at {width}"));
        in_sight(
            browser,
            "the initial setup",
            ".button.primary:not([hidden])",
            size,
        );
        browser.shot("360-setup");
    }
    sign_in(browser, base, token);
    browser.forget();
    clear_windows(browser);
    browser.open(&format!("{base}/login"));
    browser.wait_for(
        "the sign-in page",
        "document.querySelector('input[name=name]')",
    );
    browser.wait_for("its button", READY);
    look(browser, format!("/login at {width}"));
    in_sight(browser, "/login", ".button.primary", size);
    browser.shot(&format!("{width}-login"));
    let typed = serde_json::to_string(&name).expect("a string");
    browser.eval(&format!(
        "document.querySelector('input[name=name]').value = {typed}; \
         document.querySelector('.button.primary').click()"
    ));
    browser.wait_for("a code", "document.querySelector('.moon.code')");
    browser.wait_for("its page", READY);
    let code = browser.eval("document.querySelector('.moon.code').textContent.trim()");
    let code = code.as_str().expect("a code").to_owned();
    assert_eq!(code.len(), 2, "{code}");
    let label = browser.eval("document.querySelector('.moon.code').getAttribute('aria-label')");
    assert_eq!(label, format!("Código de verificação {code}"));
    look(browser, format!("a waiting browser at {width}"));
    in_sight(browser, "a waiting browser", ".acts .button.on-phone", size);
    browser.shot(&format!("{width}-waiting"));

    sign_in(browser, base, token);
    clear_windows(browser);
    browser.open(&format!("{base}/device"));
    browser.wait_for("the request", "document.querySelector('.codes button')");
    browser.wait_for("its page", READY);
    look(browser, format!("/device at {width}"));
    in_sight(browser, "/device", ".codes button", size);
    let buttons = browser.eval(
        "[...document.querySelectorAll('.codes button')].map(b => [b.textContent, b.getAttribute('aria-label')])",
    );
    let buttons: Vec<(String, String)> = serde_json::from_value(buttons).expect("three codes");
    assert_eq!(buttons.len(), 3, "{buttons:?}");
    assert!(
        buttons.iter().all(|(text, label)| text == label),
        "{buttons:?}"
    );
    assert!(buttons.iter().any(|(text, _)| *text == code), "{buttons:?}");
    browser.shot(&format!("{width}-device"));
    // For more than a member it is typed.
    let typed = "location.pathname + '?code=' + document.querySelector('input[name=code]').value \
                 + '&who=new&role=operator'";
    let typed = browser.eval(typed);
    clear_windows(browser);
    browser.open(&format!("{base}{}", typed.as_str().expect("an address")));
    browser.wait_for("the field", "document.querySelector('#typed')");
    browser.wait_for("its page", READY);
    assert_eq!(
        browser.eval("document.querySelectorAll('.codes').length"),
        0
    );
    look(browser, format!("/device, typed, at {width}"));
    in_sight(browser, "/device, typed", "#typed, .button.primary", size);
    browser.shot(&format!("{width}-device-typed"));
    // Pressed twice, it is sent once: the second press would be another answer.
    browser.wait_for(
        "the button to wake",
        "document.querySelector('.button.primary:not([disabled])')",
    );
    let stopped = browser.eval(
        "(() => { const stopped = []; \
         document.addEventListener('submit', e => { stopped.push(e.defaultPrevented); e.preventDefault(); }); \
         document.querySelector('#typed').value = '10'; \
         const button = document.querySelector('.button.primary'); button.click(); button.click(); \
         return stopped; })()",
    );
    assert_eq!(stopped, serde_json::json!([false, true]), "one answer");
    browser.eval("document.querySelector('.row a').click()");
    browser.wait_for("the choices", "document.querySelector('input[name=term]')");
    browser.wait_for("its page", READY);
    look(browser, format!("/device, changed, at {width}"));
    browser.shot(&format!("{width}-device-change"));

    // Tapped: nothing answers in the first second.
    clear_windows(browser);
    browser.open(&format!("{base}/device"));
    let right = format!(".codes button[value=\"{code}\"]");
    browser.wait_for(
        "the code to wake",
        &format!("document.querySelector('{right}:not([disabled])') && {READY}"),
    );
    std::thread::sleep(Duration::from_millis(1100));
    tap_on(browser, &format!("document.querySelector('{right}')"));
    browser.wait_for(
        "the approval",
        "document.querySelector('h1')?.textContent === 'Acesso aprovado'",
    );
    let who = browser.eval("document.querySelector('.zone').textContent");
    assert!(who.as_str().is_some_and(|who| who.contains(&name)), "{who}");
    look(browser, format!("an approval at {width}"));
    browser.speak("en");
}

/// No page is wider than a phone: those a device sees before it is let in
/// (signing in, waiting, approving, trusting the server's authority), every page of the
/// navigation, and the project's site.
#[test]
fn no_page_is_wider_than_a_phone() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    let ready = "document.readyState === 'complete'";
    let mut wide = Vec::new();
    let mut look = |browser: &mut Browser, what: String| {
        let out = sticking_out(browser);
        if !out.is_empty() {
            wide.push(format!("{what}: {out}"));
        }
    };
    for (width, height) in [(360, 740), (390, 844)] {
        browser.emulate(width, height, true, false);
        browser.forget();
        for (path, shown) in [
            ("/login?with=token", "#token"),
            ("/device", ".panel"),
            ("/trust", "h1"),
            ("/get", ".rows .row"),
            ("/get/android", ".system"),
            ("/get/iphone", ".steps"),
            ("/get/tv", ".steps"),
            ("/get/computer", ".rows .row"),
        ] {
            clear_windows(&mut browser);
            browser.open(&format!("{base}{path}"));
            browser.wait_for(
                path,
                &format!("document.querySelector('{shown}') && {ready}"),
            );
            // What is folded counts too.
            browser.eval("document.querySelectorAll('details').forEach(d => { d.open = true; })");
            look(&mut browser, format!("{path} at {width}"));
            browser.shot(&format!("{width}{}", path.replace(['/', '?', '='], "-")));
        }
        walk_letting_in(&mut browser, base, &lab.token, (width, height), &mut look);
        clear_windows(&mut browser);
        browser.open(&format!("{base}/device/invite?for=ana"));
        browser.wait_for(
            "the invitation",
            &format!("document.querySelector('form.approve') && {ready}"),
        );
        look(&mut browser, format!("an invitation at {width}"));
        clear_windows(&mut browser);
        browser.open(&format!("{base}/sessions"));
        browser.wait_for("the navigation", "document.querySelector('a.nav-link')");
        // Its switch stands in the column of the text, and the two ways out
        // of this device are two buttons apart.
        let stands = browser.eval(
            "(() => { const left = q => Math.round(document.querySelector(q).getBoundingClientRect().left); \
               const out = [...document.querySelectorAll(\"td.act form[action='/logout'] button\")].map(b => b.getBoundingClientRect()); \
               return [left('#main .switch') - left('#main > .lead'), \
                 out.length < 2 || out[1].top >= out[0].bottom + 8 || out[1].left >= out[0].right + 4].join(); })()",
        );
        assert_eq!(stands, "0,true", "the Devices page at {width}");
        let pages = browser.eval(
            "[...new Set([...document.querySelectorAll('a.nav-link')] \
             .map(a => a.getAttribute('href')).filter(h => h.startsWith('/') && h !== '/shell'))]",
        );
        let pages: Vec<String> = serde_json::from_value(pages).expect("addresses");
        assert!(pages.len() > 5, "the navigation has {pages:?}");
        for path in pages.iter().map(String::as_str).chain([
            "/trust",
            "/device",
            "/games/converters/converter",
            "/games/send?source=games&game=8",
        ]) {
            clear_windows(&mut browser);
            browser.open(&format!("{base}{path}"));
            browser.wait_for(
                path,
                &format!("location.pathname !== '/sessions' && {ready}"),
            );
            look(&mut browser, format!("{path} at {width}, signed in"));
        }
        let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site");
        for page in ["index.html", "es/index.html", "pt/index.html"] {
            let file = site.join(page).canonicalize().expect("a page of the site");
            let file = file.display().to_string().replace('\\', "/");
            browser.open(&format!(
                "file:///{}",
                file.trim_start_matches("//?/").trim_start_matches('/')
            ));
            browser.wait_for(page, &format!("location.protocol === 'file:' && document.querySelector('.install') && {ready}"));
            look(&mut browser, format!("the site's {page} at {width}"));
        }
    }
    assert!(
        wide.is_empty(),
        "wider than the screen:\n  {}",
        wide.join("\n  ")
    );
}

/// The colours of a built-in theme, as a browser writes them.
struct Worn {
    id: &'static str,
    ground: String,
    accent: String,
    /// The two offsets of the wordmark, in the themes that split it.
    offsets: Option<[String; 2]>,
    dark: bool,
}

impl Worn {
    fn of(id: &'static str) -> Worn {
        use paapeos_core::shell::theme::{self, Base, Motion, Role};
        let theme = theme::builtin(id).expect(id);
        let written = |role| {
            let colour = theme.colors.get(role);
            format!("rgb({}, {}, {})", colour.0, colour.1, colour.2)
        };
        Worn {
            id,
            ground: written(Role::Background),
            accent: written(Role::Accent),
            offsets: (theme.motion == Motion::Glitch)
                .then(|| [written(Role::AccentGlow), written(Role::Accent)]),
            dark: theme.base == Base::Dark,
        }
    }

    /// Looks at the page that is open: its ground, its main button and its
    /// wordmark are the theme's, and on a dark theme nothing is white but
    /// what must be (a logo's tile, a QR code, a thumbnail of a theme).
    fn seen(&self, browser: &mut Browser, what: &str) {
        let looked = browser.eval(
            "(() => { const css = (e, p) => getComputedStyle(e)[p], \
             all = q => [...document.querySelectorAll(q)].filter(e => e.offsetParent !== null), \
             own = '.ic, .ic *, .qr-link, .qrc, .qr, .tm *, .swt, .swt *, .wl *'; \
             return { \
               ground: [document.body, document.documentElement].map(e => css(e, 'backgroundColor')).find(c => c !== 'rgba(0, 0, 0, 0)'), \
               main: all('.button.primary, .btn.acc').map(e => css(e, 'backgroundColor')), \
               marks: all('.wordmark, .brand').map(e => css(e, 'textShadow')), \
               white: [document.documentElement, ...document.querySelectorAll('body, body *')] \
                 .filter(e => !e.matches(own) && ['rgb(255, 255, 255)', 'rgb(243, 246, 246)'].includes(css(e, 'backgroundColor'))) \
                 .map(e => e.tagName + '.' + (e.getAttribute('class') || e.id)), \
             }; })()",
        );
        let what = format!("{what}, {}", self.id);
        assert_eq!(looked["ground"], self.ground, "the ground of {what}");
        for main in looked["main"].as_array().expect("a list") {
            assert_eq!(main, &self.accent, "the main button of {what}");
        }
        if let Some(offsets) = &self.offsets {
            for mark in looked["marks"].as_array().expect("a list") {
                let mark = mark.as_str().expect("a shadow");
                assert!(
                    offsets.iter().all(|colour| mark.contains(colour)),
                    "the wordmark of {what}: {mark}"
                );
            }
        }
        if self.dark {
            assert_eq!(looked["white"], serde_json::json!([]), "white on {what}");
        }
    }
}

const SIZES: [(&str, u32, u32, bool); 2] =
    [("phone", 390, 844, true), ("computer", 1280, 800, false)];

/// Every page a browser meets before it is let in, in the server's theme.
/// The last of them leaves a request that waits.
fn wears_before_the_sign_in(browser: &mut Browser, base: &str, worn: &Worn) {
    let ready = "document.readyState === 'complete'";
    for (size, width, height, phone) in SIZES {
        browser.emulate(width, height, phone, false);
        browser.forget();
        for (path, shown) in [
            ("/login", "input[name=name]"),
            ("/login?with=token", "#token"),
            ("/trust", ".line code"),
            ("/offline", "a[href=''].button"),
            ("/nowhere", "a[href='/login']"),
        ] {
            clear_windows(browser);
            browser.open(&format!("{base}{path}"));
            browser.wait_for(
                path,
                &format!("document.querySelector(\"{shown}\") && {ready}"),
            );
            worn.seen(browser, &format!("{path} on a {size}"));
            let name = path.replace(['/', '?', '='], "-");
            browser.shot(&format!("{}-{size}{name}", worn.id));
        }
        clear_windows(browser);
        browser.open(&format!("{base}/login"));
        browser.wait_for(
            "the sign-in page",
            "document.querySelector('input[name=name]')",
        );
        browser.eval(
            "document.querySelector('input[name=name]').value = 'Cleo'; \
             document.querySelector('.button.primary').click()",
        );
        browser.wait_for(
            "a code",
            &format!("document.querySelector('.moon.code') && {ready}"),
        );
        worn.seen(browser, &format!("the waiting page on a {size}"));
        browser.shot(&format!("{}-{size}-waiting", worn.id));
        if phone {
            browser.click("giving up", "[name=cancel]");
            browser.wait_for(
                "the sign-in page",
                &format!("location.pathname === '/login' && {ready}"),
            );
        }
    }
    // A page that does not exist is a failure to the browser; asked for here.
    browser.problems.clear();
}

/// The home and one classic page of each kind, as the person signed in now
/// sees them.
fn wears_signed_in(browser: &mut Browser, base: &str, worn: &Worn) {
    for (size, width, height, phone) in SIZES {
        // The device prefers light: a theme that is dark stays dark.
        browser.emulate(width, height, phone, false);
        for (what, path, shown) in [
            ("home", "/shell", "#os .wordmark"),
            ("overview", "/overview", ".hero"),
            ("module", "/infra", "main .shelf"),
            ("settings", "/settings", "main h1"),
            ("settings-form", "/settings/interface", "main form"),
            ("devices", "/sessions", "main h1"),
            ("notifications", "/notifications", "main h1"),
            ("approve", "/device", ".codes button"),
            ("programs", "/get", "h1"),
        ] {
            clear_windows(browser);
            browser.open(&format!("{base}{path}"));
            browser.wait_for(
                path,
                &format!(
                    "location.pathname === '{path}' && document.querySelector('{shown}') && document.readyState === 'complete'"
                ),
            );
            worn.seen(browser, &format!("{path} on a {size}"));
            browser.shot(&format!("{}-{size}-{what}", worn.id));
        }
        browser.nothing_went_wrong(&format!("{size}: {}", worn.id));
    }
}

/// One look on every page a person meets (ADR 86): the default theme with
/// nothing configured, another one set in Settings at the next request, and
/// a person's own choice on their pages and never before the sign-in.
#[test]
fn every_page_wears_the_theme_of_the_server_or_of_the_person() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    let approved = Worn::of("cyberpunk");
    // Nobody signed in to it yet: the page of the initial setup.
    for (size, width, height, phone) in SIZES {
        browser.emulate(width, height, phone, false);
        clear_windows(&mut browser);
        browser.open(&format!("{base}/login"));
        browser.wait_for(
            "the initial setup",
            "document.querySelector('.line code') && document.readyState === 'complete'",
        );
        approved.seen(&mut browser, &format!("the initial setup on a {size}"));
        browser.shot(&format!("cyberpunk-{size}-setup"));
    }
    sign_in(&mut browser, base, &lab.token);
    wears_before_the_sign_in(&mut browser, base, &approved);
    sign_in(&mut browser, base, &lab.token);
    wears_signed_in(&mut browser, base, &approved);

    // The operator changes it for everyone, while the server runs.
    clear_windows(&mut browser);
    browser.open(&format!("{base}/shell"));
    browser.wait_for("the home", "window.paapeosShell && paapeosShell.api");
    let set = browser.eval(
        "(async () => { const { api } = paapeosShell, now = await api('GET', '/api/v1/settings'); \
         const r = await api('POST', '/api/v1/actions/settings_interface_set', \
           { arguments: { theme: 'tokyo-night', version: now.body.version } }); \
         return r.ok ? '' : JSON.stringify(r.body); })()",
    );
    assert_eq!(set, "", "the theme of the server is set");
    let other = Worn::of("tokyo-night");
    wears_signed_in(&mut browser, base, &other);
    wears_before_the_sign_in(&mut browser, base, &other);

    // One person's own choice is on their pages alone.
    sign_in(&mut browser, base, &lab.members[0]);
    browser.wait_for("the home", "window.paapeosShell && paapeosShell.savePrefs");
    let kept = browser.eval("paapeosShell.savePrefs(p => { p.theme = 'light'; })");
    assert_eq!(kept, true, "ana keeps a theme");
    for path in ["/shell", "/sessions", "/notifications"] {
        clear_windows(&mut browser);
        browser.open(&format!("{base}{path}"));
        browser.wait_for(
            path,
            &format!("location.pathname === '{path}' && document.readyState === 'complete'"),
        );
        Worn::of("light").seen(&mut browser, &format!("{path} of ana"));
    }
    browser.click("signing out", "form[action='/logout'] button");
    browser.wait_for(
        "the sign-in page",
        "location.pathname === '/login' && document.readyState === 'complete'",
    );
    other.seen(&mut browser, "/login after ana");
}

/// Somebody on a telephone opens an application behind the reverse proxy
/// (ADR 85): the sign-in page says which and where it is, and each page they
/// may meet on the way is read whole.
#[test]
fn signing_in_for_an_application_names_it_on_a_phone() {
    const WIKI: &str = "wiki.homelab.example";
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::behind_a_proxy();
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    browser.speak("pt-BR");
    // The server is set up: an administrator is signed in (ADR 86).
    sign_in(&mut browser, base, &lab.token);
    // The proxy in front of the wiki is not here: only that the browser
    // gets there is looked at.
    browser.held = (200, "arrived");
    browser.hold(&["https://wiki.homelab.example/*"]);
    let to = |host: &str| format!("{base}/login/continue?to=https%3A//{host}/page%3Fx%3D1");
    let page = format!("{}&try={}", to(WIKI), "A".repeat(43));
    let text = |browser: &mut Browser, selector: &str| {
        let text = browser.eval(&format!("document.querySelector('{selector}').textContent"));
        text.as_str().expect("a text").to_owned()
    };
    let sign_in_as = |browser: &mut Browser, token: &str| {
        browser.click("the way with a token", "a[href^=\"/login?with=token\"]");
        browser.wait_for("the token's page", "document.querySelector('#token')");
        browser.eval(&format!(
            "document.querySelector('#token').value = '{token}'; \
             document.querySelector('#token').form.requestSubmit()"
        ));
    };
    // The server is set up: an administrator came before.
    sign_in(&mut browser, base, &lab.token);
    for (width, height) in [(360, 740), (390, 844)] {
        browser.emulate(width, height, true, true);
        browser.forget();
        let look = |browser: &mut Browser, name: &str| {
            assert_eq!(sticking_out(browser), "", "{name} at {width}");
            browser.shot(&format!("{width}-forward-{name}"));
        };

        clear_windows(&mut browser);
        browser.open(&page);
        browser.wait_for("the sign-in page", "document.querySelector('.fact b')");
        assert_eq!(text(&mut browser, "h1"), "Continuar para Wiki");
        assert_eq!(text(&mut browser, ".fact b"), WIKI);
        let in_order = browser.eval(
            "[...document.querySelectorAll('h1, .fact, .panel button')].slice(0, 3) \
             .map(e => e.getBoundingClientRect()).every((r, i, all) => \
               r.height > 0 && (i === 0 || r.top >= all[i - 1].bottom))",
        );
        assert_eq!(in_order, true, "the title, the host, the first button");
        look(&mut browser, "sign-in");

        // A member whom no rule grants it.
        sign_in_as(&mut browser, &lab.members[0]);
        browser.wait_for("the answer", "location.pathname === '/login/continue'");
        browser.wait_for("its title", "document.querySelector('h1')");
        assert_eq!(text(&mut browser, "h1"), "Acesso negado");
        let said = text(&mut browser, ".zone p");
        assert_eq!(said, "Wiki não está liberado para ana.");
        look(&mut browser, "denied");
        browser.click("another user", "a[href^=\"/login?next=\"]");
        browser.wait_for("the sign-in page", "document.querySelector('.fact b')");
        assert_eq!(text(&mut browser, "h1"), "Continuar para Wiki");

        // What is seen for a moment, kept still: read by a script, the page
        // does not move on.
        browser.eval(&format!(
            "fetch('{page}', {{credentials: 'omit'}}).then(r => r.text()).then(t => {{ document.documentElement.innerHTML = t; }})"
        ));
        assert_eq!(text(&mut browser, "h1"), "Continuando para Wiki");
        look(&mut browser, "continuing");

        for (address, title, name) in [
            (
                to("other.homelab.example"),
                "Aplicativo desconhecido",
                "unknown",
            ),
            (
                format!("{}&problem=cookie", to(WIKI)),
                "Cookies bloqueados",
                "cookies",
            ),
        ] {
            clear_windows(&mut browser);
            browser.open(&address);
            browser.wait_for(
                name,
                &format!("document.querySelector('h1')?.textContent === '{title}'"),
            );
            look(&mut browser, name);
        }

        // Granted: there, with a ticket.
        clear_windows(&mut browser);
        browser.open(&page);
        browser.wait_for(
            "the answer",
            "document.querySelector('a[href^=\"/login?next=\"]')",
        );
        browser.click("another user", "a[href^=\"/login?next=\"]");
        browser.wait_for("the sign-in page", "document.querySelector('.fact b')");
        sign_in_as(&mut browser, &lab.token);
        browser.wait_for(
            "the wiki",
            &format!("location.host === '{WIKI}' && location.pathname === '/.paapeos/enter' && /^\\?ticket=[\\w-]{{43}}$/.test(location.search)"),
        );
    }
}

/// How the sign-in of each application stands (ADR 85) is said on the page of
/// the applications and in Settings, in Portuguese, without a page wider than
/// the phone; no icon of the shell wears it.
#[test]
fn each_application_says_how_its_sign_in_stands() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::behind_a_proxy();
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    let portuguese = serde_json::json!({"headers": {"Accept-Language": "pt-BR"}});
    browser.call("Network.setExtraHTTPHeaders", portuguese);
    browser.emulate(360, 740, true, false);
    sign_in(&mut browser, base, &lab.token);

    let marks = [
        ("wiki", "Exige login"),
        ("handbook", "Aberto na rede"),
        ("journal", "Não verificado"),
    ];
    for (width, height) in [(360, 740), (390, 844), (1280, 800)] {
        let phone = width < 1000;
        browser.emulate(width, height, phone, false);
        for (path, name) in [
            ("/shell", "home"),
            ("/apps", "apps"),
            ("/settings/sign_in", "settings"),
        ] {
            clear_windows(&mut browser);
            browser.open(&format!("{base}{path}"));
            browser.wait_for(path, "document.readyState === 'complete'");
            // The tiles are in the folder of the tools.
            if path == "/shell" {
                home(&mut browser);
                browser.click("All apps in the dock", "#dock [data-sys='launcher']");
                browser.click("the tools", "#layers .lpw .tools");
                browser.click("all of the tools", "#layers .lpw .folder .lnk");
                browser.wait_for(
                    "all the applications",
                    "document.querySelector('#wins .sv[data-key=\"web:handbook\"]')",
                );
                browser.shot(&format!("{width}-sign-in-{name}"));
                let worn = browser.eval(&format!(
                    "[...document.querySelectorAll('[data-key]'), \
                      ...[...document.querySelectorAll('template')].flatMap(t => [...t.content.querySelectorAll('[data-key]')])] \
                     .map(e => e.textContent + (e.getAttribute('aria-label') || '')) \
                     .filter(t => {}.some(w => t.includes(w))).join()",
                    serde_json::json!(marks.map(|(_, words)| words))
                ));
                assert_eq!(worn, "", "an icon says it at {width}");
                // The app with a site of its own opens it, once, from where
                // its operator put it, and its link is no second icon.
                let site = browser.eval(
                    "[...document.querySelector('#launcher').content.querySelectorAll( \
                       '.shelf:not([data-area=\"system\"]) [href^=\"https://bookmarks.homelab.example\"]')] \
                     .map(a => [a.dataset.key, a.getAttribute('href'), a.target, a.rel].join(' ')).join()",
                );
                assert_eq!(
                    site,
                    "app:bookmarks https://bookmarks.homelab.example/all _blank noopener noreferrer"
                );
                assert_eq!(sticking_out(&mut browser), "", "{path} at {width}");
                continue;
            }
            browser.shot(&format!("{width}-sign-in-{name}"));
            let said = browser.eval("document.body.innerText + document.body.textContent");
            let said = said.as_str().expect("a text");
            for (application, words) in marks {
                assert!(
                    said.contains(words),
                    "{path} at {width} says nothing of {application}: {words}"
                );
            }
            assert_eq!(sticking_out(&mut browser), "", "{path} at {width}");
        }
        browser.eval("document.querySelector('.code-box').scrollIntoView({block: 'start'})");
        browser.shot(&format!("{width}-sign-in-lines"));
        // What is open says where.
        let said = browser.eval("document.body.textContent");
        let said = said.as_str().expect("a text");
        assert!(
            said.contains("https://handbook.homelab.example"),
            "at {width}"
        );
        for line in ["paapeos-sign-in", "forward_auth", "auth_request"] {
            assert!(said.contains(line), "the lines of {line} at {width}");
        }
    }
}

/// The browser of a phone with Android, in Portuguese, whose requests reach
/// the server with `more` headers.
fn as_an_android_phone(browser: &mut Browser, more: &[(&str, &str)]) {
    const ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 \
                           (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
    browser.emulate(360, 740, true, false);
    let mut headers = serde_json::json!({"Accept-Language": "pt"});
    for (name, value) in more {
        headers[*name] = (*value).into();
    }
    browser.call(
        "Network.setExtraHTTPHeaders",
        serde_json::json!({ "headers": headers }),
    );
    browser.call(
        "Emulation.setUserAgentOverride",
        serde_json::json!({"userAgent": ANDROID, "acceptLanguage": "pt"}),
    );
    // What is said here is the page's. The service worker is not the page:
    // once it is there it asks for the next one as the computer it runs on.
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": "delete Navigator.prototype.serviceWorker"}),
    );
}

/// Waits for the page called `title`, which is no wider than the phone and
/// has what is pressed on it in sight.
fn arrives(browser: &mut Browser, title: &str, pressed: &str) {
    browser.wait_for(
        title,
        &format!(
            "document.querySelector('h1')?.textContent === '{title}' \
             && document.readyState === 'complete' \
             && !document.querySelector('.panel').getAnimations().length"
        ),
    );
    assert_eq!(sticking_out(browser), "", "{title}");
    in_sight(browser, title, pressed, (360, 740));
}

/// Over plain http (ADR 86): a server with no https says so in the place of
/// a form; one whose certificate is of its own authority leads through
/// installing and comparing it, and goes on when https answers.
#[test]
fn a_page_opened_over_http_says_what_to_do_and_goes_on_by_itself() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    // This computer itself is secure to a browser: another name is not.
    let over_http = |lab: &Lab| {
        let port: u16 = lab.url.rsplit(':').next().unwrap().parse().unwrap();
        (
            port,
            format!("{}:{port}", PUBLIC.replace("https:", "http:")),
        )
    };
    let mut browser = Browser::start(&chromium);
    as_an_android_phone(&mut browser, &[("X-Forwarded-Proto", "http")]);

    let plain = Lab::at_the_door("plain");
    let (_, base) = over_http(&plain);
    clear_windows(&mut browser);
    browser.open(&format!("{base}/login"));
    arrives(&mut browser, "Conexão sem HTTPS", ".acts .button");
    assert_eq!(browser.eval("document.forms.length"), 0);
    browser.shot("360-no-https");
    drop(plain);

    let lab = Lab::at_the_door("certificate");
    let (port, base) = over_http(&lab);
    browser.behind = port;
    let unknown = "Certificado não reconhecido";
    clear_windows(&mut browser);
    browser.open(&format!("{base}/get"));
    arrives(&mut browser, unknown, ".acts .button");
    assert_eq!(browser.eval("document.forms.length"), 0);
    browser.shot("360-certificate");
    browser.click("the download", ".button.primary");
    arrives(
        &mut browser,
        "Instalar o certificado",
        ".acts .button.primary",
    );
    let drawn = browser.eval("document.querySelector('.system').getAttribute('aria-label')");
    let drawn = drawn.as_str().unwrap_or_default().to_owned();
    assert!(drawn.starts_with("Tela do Android"), "{drawn}");
    browser.wait_for(
        "the download told once",
        "location.search.includes('start=0')",
    );
    browser.shot("360-certificate-install");
    // Installed: https answers now, and the page goes on to compare it.
    let answers = serde_json::json!({"patterns": [{"urlPattern": format!("{PUBLIC}/*")}]});
    browser.call("Fetch.enable", answers.clone());
    arrives(&mut browser, "Conferir o certificado", ".acts .button");
    browser.shot("360-certificate-check");
    browser.click("they differ", ".acts .button:not(.primary)");
    arrives(&mut browser, "Certificado diferente", ".acts .button");
    browser.shot("360-certificate-differs");
    // Known already: straight on, to the page that was asked for.
    browser.call("Fetch.disable", serde_json::json!({}));
    clear_windows(&mut browser);
    browser.open(&format!("{base}/get"));
    arrives(&mut browser, unknown, ".acts .button");
    browser.call("Fetch.enable", answers);
    browser.wait_for("https", &format!("location.href === '{PUBLIC}/get'"));
}

/// A browser that keeps no cookie is told which, and is not asked for ever.
#[test]
fn a_browser_that_keeps_no_cookies_says_so() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::at_the_door("no-approver");
    let mut browser = Browser::start_with(
        &chromium,
        Some(r#"{"profile": {"default_content_setting_values": {"cookies": 2}}}"#),
    );
    as_an_android_phone(&mut browser, &[]);
    clear_windows(&mut browser);
    browser.open(&format!("{}/login?with=device", lab.url));
    browser.wait_for("the name", "document.querySelector('input[name=name]')");
    browser.eval("document.querySelector('input[name=name]').value = 'Bo'");
    browser.click("another device", ".button.primary");
    arrives(&mut browser, "Cookies bloqueados", ".acts .button");
    let said = browser.eval("document.querySelector('.zone').innerText");
    let said = said.as_str().unwrap_or_default().to_owned();
    assert!(said.contains("Permita cookies para 127.0.0.1."), "{said}");
    browser.shot("360-cookies");
}

/// The way to the application on a phone with Android, before anybody
/// signed in: the link, the steps, and what is said when it did not open.
#[test]
fn an_android_phone_installs_the_application_before_signing_in() {
    const MAIN: &str = "document.querySelector('.acts .primary').textContent.trim()";
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::at_the_door("no-approver");
    let mut browser = Browser::start(&chromium);
    as_an_android_phone(&mut browser, &[]);
    // The file is of the project's release: nothing is downloaded here.
    browser.held = (204, "");
    browser.hold(&["https://github.com/*"]);
    clear_windows(&mut browser);
    browser.open(&format!("{}/login?with=device", lab.url));
    browser.wait_for(
        "the offer in the page's own letters",
        "document.querySelector('a.offer b') && document.readyState === 'complete' \
         && document.fonts.status === 'loaded' \
         && getComputedStyle(document.querySelector('a.offer b')).display === 'block'",
    );
    for width in [360, 390] {
        browser.emulate(width, 740, true, false);
        assert_eq!(
            browser.eval("document.querySelector('a.offer b').getBoundingClientRect().height"),
            20,
            "the application's name on one line at {width}"
        );
    }
    browser.emulate(360, 740, true, false);
    // A phone raises its keyboard over the page: no field takes the cursor.
    assert_eq!(
        browser.eval("document.activeElement === document.body"),
        true
    );
    browser.click("the application", "a.offer[href^='/get']");
    let title = "Instalar o aplicativo";
    arrives(&mut browser, title, ".acts .button.primary");
    browser.wait_for(
        "the download told once",
        "location.search.includes('start=0')",
    );
    assert_eq!(browser.eval(MAIN), "Abrir o aplicativo");
    browser.shot("360-install");
    // Nothing takes the link here: after a second and a half it is said.
    browser.eval("document.querySelector('[data-opens]').click()");
    browser.wait_for(
        "that it is not there",
        "document.querySelector('.steps .problem')",
    );
    arrives(&mut browser, title, ".acts .button.primary");
    assert_eq!(browser.eval(MAIN), "Baixar novamente");
    browser.shot("360-install-missing");
}

/// A home that stays open after its session ended, as a screen on a wall
/// does, says so and leads back in.
#[test]
fn a_home_whose_session_ended_says_so() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    browser.emulate(390, 844, true, false);
    sign_in(&mut browser, &lab.url, &lab.token);
    browser.wait_for("the home", "window.paapeosShell && paapeosShell.poll");
    browser.eval("paapeosShell.poll()");
    assert_eq!(
        browser.eval("document.querySelector('#offline').hidden"),
        true
    );
    browser.call("Network.clearBrowserCookies", serde_json::json!({}));
    browser.eval("paapeosShell.poll()");
    browser.wait_for(
        "the way back in",
        "document.querySelector('#offline:not([hidden]) a[href^=\"/login\"]') \
         && document.querySelector('#os').dataset.health === 'unknown'",
    );
}

/// What the tab holds of an invitation.
const HELD: &str = "JSON.parse(sessionStorage.getItem('paapeos.invitation'))";

/// On the page of an invitation, on Android: a reloaded tab still offers to
/// open and to get the application, until no invitation can be good any more.
fn survives_a_reload_and_not_a_day(browser: &mut Browser, ticket: &str) {
    const FRESH: &str = "!window.old && document.readyState === 'complete'";
    let reload = |browser: &mut Browser| {
        browser.eval("window.old = true");
        browser.call("Page.reload", serde_json::json!({}));
        browser.wait_for("the page again", FRESH);
    };
    let offers = "[document.querySelector('[data-enrol-app]').hidden, \
                  document.querySelector('[data-enrol-get]').hidden, \
                  document.querySelector('[data-enrol-missing]').hidden, \
                  [...document.querySelectorAll('input[name=ticket]')].map(i => i.value)]";
    let link = "document.querySelector('[data-enrol-app]').href";
    let before = browser.eval(link);
    let whom = "document.querySelector('h1')?.textContent?.startsWith('Invitation for ')";
    browser.wait_for("whom it is for", whom);
    reload(browser);
    let good = serde_json::json!([false, false, true, [ticket, ticket]]);
    assert_eq!(browser.eval(offers), good);
    assert_eq!(browser.eval(link), before);
    browser.wait_for("whom it is for", whom);
    // Near the end it still does; past it, it does not, and says what to
    // do, however often it is reloaded.
    let seen = |browser: &mut Browser, seconds: u32| {
        browser.eval(&format!(
            "sessionStorage.setItem('paapeos.invitation', \
             JSON.stringify({{ticket: '{ticket}', name: 'Ana', seen: Date.now() - {seconds} * 1000}}))"
        ));
        browser.eval("window.old = true");
        browser.call("Page.reload", serde_json::json!({}));
    };
    seen(browser, 86_340);
    browser.wait_for("the page again", FRESH);
    assert_eq!(browser.eval(offers), good, "a minute before");
    // The server's own name for it is kept, before anything else is.
    let kept = "JSON.parse(sessionStorage.getItem('paapeos.invitation'))?.name !== 'Ana'";
    browser.wait_for("whom the server says it is for", kept);
    seen(browser, 86_401);
    let over = "document.querySelector('h1')?.textContent === 'Invitation expired' \
                && document.querySelector('input[name=name]')?.value === 'Ana'";
    browser.wait_for("that it is over", over);
    browser.wait_for("the page again", FRESH);
    reload(browser);
    browser.wait_for("that it is over, again", over);
    let kept = browser.eval("sessionStorage.getItem('paapeos.invitation')");
    assert!(!kept.as_str().unwrap_or_default().contains(ticket));
    browser.shot("invitation-over");
}

#[test]
fn an_invitation_offers_the_application_on_android_and_no_request_holds_its_secret() {
    const ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 \
                           (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
    const COMPUTER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
                            (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) \
                          AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 \
                          Mobile/15E148 Safari/604.1";
    const READY: &str = "document.querySelector('[data-enrol] button:not([disabled])')";
    const OFFERED: &str = "!document.querySelector('[data-enrol-app]').hidden";
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let port = lab
        .url
        .rsplit(':')
        .next()
        .and_then(|port| port.parse().ok());
    browser.behind = port.expect("the lab's port");
    browser.emulate(390, 844, true, false);

    // The operator's program asks for the invitation.
    clear_windows(&mut browser);
    browser.open(&format!("{}/device/enrol", lab.url));
    browser.wait_for("the page", "document.querySelector('[data-enrol-app]')");
    let bearer = serde_json::json!(format!("Bearer {}", lab.token));
    let link = browser.eval(&format!(
        "fetch('/api/v1/device/invite', {{method: 'POST', body: JSON.stringify({{name: 'Pocket', role: 'viewer'}}), \
         headers: {{authorization: {bearer}, 'content-type': 'application/json'}}}}).then(r => r.text())"
    ));
    let link = link.as_str().expect("an answer");
    let ticket = link
        .split_once("/device/enrol#")
        .map(|(_, rest)| rest.chars().take(64).collect::<String>())
        .unwrap_or_else(|| panic!("no link in {link}"));
    browser.requests.clear();

    // A service worker is fetched outside the page, where nothing answers
    // for the HTTPS address: the pages see a browser without them.
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": "delete Navigator.prototype.serviceWorker"}),
    );
    browser.call(
        "Fetch.enable",
        serde_json::json!({"patterns": [{"urlPattern": format!("{PUBLIC}/*")}]}),
    );
    // Each address is another page: a fragment alone would load nothing.
    for (agent, base, offered) in [
        (ANDROID, PUBLIC, true),
        (COMPUTER, PUBLIC, false),
        (IPHONE, PUBLIC, false),
        // The application refuses a server without HTTPS.
        (ANDROID, lab.url.as_str(), false),
    ] {
        browser.call(
            "Emulation.setUserAgentOverride",
            serde_json::json!({"userAgent": agent}),
        );
        browser.leave();
        clear_windows(&mut browser);
        browser.open(&format!("{base}/device/enrol#{ticket}"));
        browser.wait_for("the usual button", READY);
        assert_eq!(browser.eval(OFFERED), offered, "{agent} at {base}");
        let page = format!("{base}/device/enrol");
        assert_eq!(browser.eval("location.href"), page.as_str());
        if offered {
            assert_eq!(
                browser.eval("document.querySelector('[data-enrol-app]').href"),
                format!(
                    "intent://paapeos.homelab.example/device/enrol/{ticket}\
                     #Intent;scheme=paapeos;package=org.paapeos.android;end"
                )
                .as_str()
            );
            browser.shot("invitation-android");
            survives_a_reload_and_not_a_day(&mut browser, &ticket);
        }
        // Another device gets the applications' page, and no file.
        let page_of_them = "[document.querySelector('[data-enrol-apps]').hidden, \
                             document.querySelector('[data-enrol-get]').hidden]";
        if !offered {
            let shown = serde_json::json!([false, true]);
            assert_eq!(browser.eval(page_of_them), shown, "{agent}");
        }
        if agent == IPHONE {
            browser.shot("invitation-iphone");
        }
        browser.nothing_went_wrong(&page);
    }
    assert!(browser.requests.len() >= 3, "the pages were asked for");
    for request in &browser.requests {
        assert!(!request.contains(&ticket), "{request}");
    }

    // Nothing was spent: the usual button still signs this browser in, and
    // the tab then holds the invitation no more, though the button is pressed
    // before the page heard whom it is for.
    assert_eq!(browser.eval(&format!("{HELD}.ticket")), ticket.as_str());
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": "(real => { window.fetch = (path, options) => { \
             const answer = real(path, options); \
             if (!String(path).endsWith('/device/enrol/name')) return answer; \
             return new Promise(go => addEventListener('submit', () => answer.then(go))); }; })(window.fetch)"}),
    );
    // This house keeps no application: the page that says so keeps it too.
    browser.eval("document.querySelector('form[action=\"/device/enrol/app\"]').requestSubmit()");
    browser.wait_for(
        "the refusal",
        "document.readyState === 'complete' && document.querySelector('a[href$=\"/releases/latest\"]')",
    );
    browser.wait_for("the button that is still good", READY);
    assert_eq!(browser.eval("location.pathname"), "/device/enrol");
    browser.shot("invitation-refused");
    let problems = std::mem::take(&mut browser.problems);
    assert!(
        problems.iter().all(|problem| problem.contains("410")),
        "{problems:?}"
    );
    browser.click("the usual button", "[data-enrol] button");
    browser.wait_for("signing in", "location.pathname !== '/device/enrol'");
    browser.wait_for(
        "the page's script",
        "document.readyState === 'complete' && sessionStorage.length === 0",
    );
    browser.nothing_went_wrong("the usual button");
}

/// A server of its own that signs people in with `provider`: `people` is
/// its `[people]`. Stopped when dropped.
struct WithAccounts {
    process: Child,
    /// Removed once the process has ended.
    dir: test_dir::TestDir,
    url: String,
    _port: Port,
}

impl Drop for WithAccounts {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl WithAccounts {
    fn start(provider: &provider::Provider, people: &str) -> WithAccounts {
        let dir = test_dir::TestDir::new("paapeos-shell-accounts-");
        WithAccounts::run(dir, |port, state| {
            format!(
                "[server]\nlisten = \"127.0.0.1:{port}\"\npublic_url = \"http://127.0.0.1:{port}\"\n\
                 [state]\npath = {state}\n[auth]\nmode = \"oidc\"\n{}confirm = \"session\"\n{people}",
                provider.section()
            )
        })
    }

    /// A server with the configuration that `text` gives for a port and for
    /// the file of its state.
    fn run(dir: test_dir::TestDir, text: impl FnOnce(u16, toml::Value) -> String) -> WithAccounts {
        let own = Port::free();
        let port = own.number();
        let state = toml::Value::String(dir.path().join("state.redb").display().to_string());
        let config = dir.path().join("config.toml");
        let text = text(port, state);
        std::fs::write(&config, text).expect("the configuration");
        let process = Command::new(env!("CARGO_BIN_EXE_paaped"))
            .arg("--config")
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("paaped starts");
        let server = WithAccounts {
            process,
            dir,
            url: format!("http://127.0.0.1:{port}"),
            _port: own,
        };
        eventually("the server", || get(port, "/healthz"));
        server
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config.toml")
    }
}

/// Signing in with an account of the identity provider (ADR 84), on a phone
/// and in Portuguese: its button first, the refusal that offers another
/// account, the proof asked for before one is given, and Settings, where
/// one account was signed in with and one was not.
#[test]
fn signing_in_with_an_account_fits_a_phone() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let provider = provider::Provider::start();
    let server = WithAccounts::start(
        &provider,
        "[people.ana]\nrole = \"operator\"\n\
         accounts = [\"ana@example.com\", \"ana.souza.with.a.long.address@mail.example.com\"]\n",
    );
    let base = &server.url;
    let mut browser = Browser::start(&chromium);
    let ready = "document.readyState === 'complete'";
    for (width, height) in [(360, 740), (390, 844)] {
        browser.emulate(width, height, true, true);
        browser.forget();
        let look = |browser: &mut Browser, what: &str| {
            assert_eq!(sticking_out(browser), "", "{what} at {width}");
            browser.shot(&format!("{width}-account-{what}"));
        };
        clear_windows(&mut browser);
        browser.open(&format!("{base}/lang/pt"));
        browser.wait_for("Portuguese", "document.documentElement?.lang === 'pt'");

        clear_windows(&mut browser);
        browser.open(&format!("{base}/login"));
        browser.wait_for(
            "the sign-in page",
            &format!("document.querySelector('form[action=\"/login/sso\"]') && {ready}"),
        );
        let first = browser.eval("document.querySelector('main button').textContent.trim()");
        assert_eq!(first, "Entrar com o Example ID");
        let filled =
            browser.eval("document.querySelectorAll('main button.primary').length === 1 && document.querySelector('main button').classList.contains('primary')");
        assert_eq!(filled, true, "it is the primary one, alone");
        look(&mut browser, "login");

        provider.is("2001", "eve@example.net", true);
        let press = "document.querySelector('main form[action=\"/login/sso\"] button').click()";
        browser.eval(press);
        browser.wait_for(
            "the refusal",
            "document.querySelector('main [role=\"alert\"]') && document.querySelector('[name=\"choose\"]')",
        );
        let text = browser.eval("document.querySelector('main').textContent");
        let text = text.as_str().expect("a text");
        for said in [
            "Esta conta não está cadastrada neste servidor",
            "Usar outra conta",
        ] {
            assert!(text.contains(said), "{said}: {text}");
        }
        assert!(!text.contains("eve@example.net"), "{text}");
        look(&mut browser, "refused");

        // Another one: the provider is asked to let them choose.
        provider.is("2002", "ana@example.com", true);
        browser.eval(press);
        browser.wait_for(
            "the pages of a person who signed in",
            "!location.pathname.startsWith('/login') && document.querySelector('a.nav-link')",
        );
        assert_eq!(provider.last_prompt().as_deref(), Some("select_account"));

        clear_windows(&mut browser);
        browser.open(&format!("{base}/settings/people/ana"));
        browser.wait_for(
            "her accounts",
            &format!("document.querySelector('main')?.textContent.includes('Contas do Example ID') && {ready}"),
        );
        let text = browser.eval("document.querySelector('main').textContent");
        let text = text.as_str().expect("a text");
        for said in ["Vinculada em", "Ainda não usada", "Desvincular"] {
            assert!(text.contains(said), "{said}: {text}");
        }
        browser.eval(
            "[...document.querySelectorAll('main h2')].find(h => h.textContent.includes('Contas do')).scrollIntoView()",
        );
        look(&mut browser, "settings");

        // One more account is given only after a proof.
        let give = format!(
            "(() => {{ const field = document.querySelector('[name=\"accounts\"]'); field.value += '\\nana{width}@example.com'; field.form.elements.dry_run.value = 'false'; field.form.requestSubmit(); }})()"
        );
        browser.eval(&give);
        browser.wait_for(
            "the refusal of a cookie alone",
            "document.querySelector('main')?.textContent.includes('Nada foi alterado')",
        );
        look(&mut browser, "needs-proof");
        browser.eval("document.querySelector('main a[href^=\"/login?why=prove\"]').click()");
        browser.wait_for(
            "the proof",
            &format!("location.pathname === '/login' && document.querySelector('[name=\"fresh\"]') && {ready}"),
        );
        look(&mut browser, "prove");
        let first = browser.eval(
            "document.querySelector('form[action=\"/login/sso\"] button').textContent.trim()",
        );
        assert_eq!(first, "Confirmar com o Example ID");
        // The same account confirms, another is refused and changes nothing.
        provider.is("2003", "eve@example.net", true);
        browser.eval(press);
        browser.wait_for(
            "the other account",
            "document.querySelector('main')?.textContent.includes('Essa é outra conta')",
        );
        look(&mut browser, "other-account");
        clear_windows(&mut browser);
        browser.open(&format!("{base}/login?why=prove&next=/settings/people/ana"));
        browser.wait_for(
            "the proof again",
            &format!("document.querySelector('[name=\"fresh\"]') && {ready}"),
        );
        provider.is("2002", "ana@example.com", true);
        browser.eval(press);
        browser.wait_for(
            "the way back",
            "location.pathname === '/settings/people/ana'",
        );

        clear_windows(&mut browser);
        browser.open(&format!("{base}/settings/people/ana"));
        browser.wait_for(
            "her page again",
            &format!("document.querySelector('[name=\"accounts\"]') && {ready}"),
        );
        browser.eval(&give);
        browser.wait_for(
            "the account given",
            &format!(
                "document.querySelector('main')?.textContent.includes('ana{width}@example.com')"
            ),
        );
    }
}

/// A home that answers a request, takes it back, adds a device, invites a
/// user, signs out and comes back (ADR 86), in Portuguese: one gesture each,
/// with another browser as the other device.
#[test]
fn a_home_lets_devices_and_users_in_and_comes_back_with_one_gesture() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut home = Browser::start(&chromium);
    let mut other = Browser::start(&chromium);
    for browser in [&mut home, &mut other] {
        browser.call(
            "Network.setExtraHTTPHeaders",
            serde_json::json!({ "headers": { "Accept-Language": "pt" } }),
        );
    }
    other.emulate(390, 844, true, false);
    // The computer comes first: it is then the only device.
    for (width, height, phone) in [(1280, 800, false), (360, 740, true)] {
        home.emulate(width, height, phone, false);
        if !phone {
            // A computer has its keyboard out: the cursor waits in the field.
            home.open(&format!("{}/login?with=token", lab.url));
            home.wait_for(
                "the cursor in the first field",
                "document.activeElement === document.querySelector('#token')",
            );
        }
        sign_in(&mut home, &lab.url, &lab.token);
        home.wait_for(
            "its script",
            "window.paapeosShell && paapeosShell.addDevice",
        );
        if !phone {
            home.wait_for(
                "the address on a computer with a single device",
                "document.querySelector('.dv-add .dv-qr')",
            );
            home.click("its X", ".dv-add .x");
        }
        if phone {
            stands_on_its_measures(&mut home);
        }
        walk_a_request(&mut home, &mut other, &lab.url, (width, height), phone);
        walk_another_device(&mut home, &mut other, (width, height));
        walk_an_invitation(&mut home, &mut other, (width, height));
        walk_out_and_back(&mut home, width);
    }
}

/// The home on a phone: 16 on each side, 58 for the search under the thumb and
/// for the way to every app; from it up the places of every day, the glasses
/// and the wordmark, each whole and none over another; and the wordmark is
/// below the whole head of the figure where the screen is tall. With groups of
/// the person's own they stand in the place of the places, 64 high.
fn stands_on_its_measures(home: &mut Browser) {
    let measured = "(() => { const r = q => document.querySelector(q).getBoundingClientRect(); \
        const w = innerWidth, pile = ['#workspace .wordmark', '#glasses', '#everyday', '.group-entry', '#dock'] \
          .map(q => document.querySelector(q)).filter(e => e && e.offsetHeight).map(e => e.getBoundingClientRect()); \
        return JSON.stringify([ \
          ...['#workspace', '#dock'].flatMap(q => [r(q).left, w - r(q).right]), \
          ...['launcher', 'search'].map(q => r(`#dock [data-sys=${q}]`).height), \
          document.querySelector('#pages').offsetHeight ? r('.group-entry').height : r('#everyday').height > 100, \
          pile[0].top >= 48 && pile.every((e, i) => !i || e.top >= pile[i - 1].bottom), \
          getComputedStyle(document.querySelector('.wordmark')).fontFamily.startsWith('Archivo')]); })()";
    for (width, height, by_hand) in [
        (390, 844, false),
        (360, 640, false),
        (360, 740, false),
        (390, 844, true),
        (360, 640, true),
    ] {
        home.emulate(width, height, true, false);
        let base = home.eval("location.origin");
        let base = base.as_str().expect("an origin").to_owned();
        if by_hand {
            arrange_by_hand(home, &base);
        }
        home.open(&format!("{base}/shell"));
        crate::home(home);
        home.wait_for("the phone's home", "document.querySelector('#os.mobile')");
        let part = if by_hand { "64" } else { "true" };
        let wanted = format!("[16,16,16,16,58,58,{part},true,true]");
        assert_eq!(home.eval(measured), wanted.as_str(), "{width} by {height}");
        if !by_hand {
            home.shot(&format!("{width}x{height}-home"));
            continue;
        }
        // No name of a group is cut inside a word, a long one among them; and
        // the line above the dock, when it stands there, is read whole.
        assert_eq!(
            home.eval("document.querySelectorAll('.group-entry.long').length > 0"),
            true,
            "a group with a long word in its name"
        );
        assert_eq!(home.eval(CUT_SHORT), "", "{width} by {height}");
        home.shot(&format!("{width}x{height}-home-by-hand"));
    }
    let restored = home.eval("paapeosShell.savePrefs(prefs => { prefs.arrangement = {}; })");
    assert_eq!(restored, true);
}

/// The names of groups that take more lines than they have words, and the
/// sentence of the home's line when it does not fit.
const CUT_SHORT: &str = "(() => { \
    const lines = e => Math.round(e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight)); \
    const names = [...document.querySelectorAll('.group-name .nm')] \
      .filter(e => lines(e) > e.textContent.trim().split(/\\s+/).length); \
    const said = [...document.querySelectorAll('#notice:not([hidden]) small')] \
      .filter(e => e.scrollWidth > e.clientWidth); \
    return names.concat(said).map(e => e.textContent).join(' | '); })()";

/// The panel over the home: nothing of it is outside the screen, at this
/// height and, on a phone, on the shortest one.
fn panel_in_sight(browser: &mut Browser, what: &str, (width, height): (u32, u32)) {
    let phone = width < 721;
    for tall in if phone {
        vec![640, height]
    } else {
        vec![height]
    } {
        browser.emulate(width, tall, phone, false);
        // It rises into its place.
        std::thread::sleep(Duration::from_millis(600));
        let out = browser.eval(
            "[...document.querySelectorAll('.dv-card, .dv-head h2, .dv-acts button, .dv-acts input, .dv-last button')] \
             .filter(e => { const r = e.getBoundingClientRect(); \
               return r.left < -1 || r.top < -1 || r.right > innerWidth + 1 || r.bottom > innerHeight + 1; }) \
             .map(e => e.tagName + ' ' + e.className + ' ' + e.textContent.slice(0, 30)).join(' | ')",
        );
        assert_eq!(out, "", "{what} at {width} by {tall}");
        assert_eq!(sticking_out(browser), "", "{what} at {width} by {tall}");
        browser.shot(&format!("{width}x{tall}-{}", what.replace(' ', "-")));
    }
}

/// Keeps what the server gives this page for `path`, which a person reads
/// with a camera or sends to somebody.
fn keep_given(browser: &mut Browser, path: &str) {
    browser.eval(&format!(
        "(real => {{ window.given = null; window.fetch = async (...asked) => {{ const answer = await real(...asked); \
         if (String(asked[0]).endsWith('{path}') && answer.ok) answer.clone().json().then(given => {{ window.given = given.url; }}); \
         return answer; }}; }})(window.fetch.bind(window))"
    ));
}

fn given(browser: &mut Browser) -> String {
    browser.wait_for("the address", "window.given");
    browser.eval("window.given").as_str().unwrap().to_owned()
}

/// The code the other device shows, once it asked.
fn code_shown(browser: &mut Browser) -> String {
    browser.wait_for(
        "a code",
        "document.readyState === 'complete' && document.querySelector('.moon.code')",
    );
    let code = browser.eval("document.querySelector('.moon.code').textContent.trim()");
    code.as_str().expect("a code").to_owned()
}

fn walk_a_request(
    home: &mut Browser,
    other: &mut Browser,
    base: &str,
    size: (u32, u32),
    phone: bool,
) {
    other.forget();
    // As the installed home does, which opens on the shell itself.
    other.open(&format!("{base}/login?with=device&next=/shell"));
    other.wait_for(
        "the sign-in page",
        "document.readyState === 'complete' && document.querySelector('input[name=name]')",
    );
    // It taps as soon as the codes are drawn, before anybody could read them.
    home.eval(
        "window.early = 0; new MutationObserver((_, seen) => { \
           const codes = [...document.querySelectorAll('.dv-codes button')]; if (!codes.length) return; seen.disconnect(); \
           const all = tap => { codes.forEach(tap); window.early += 1; }; \
           all(b => b.click()); \
           setTimeout(() => all(b => b.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))), 500); \
           setTimeout(() => all(b => b.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 }))), 1400); \
         }).observe(document.body, { childList: true, subtree: true })",
    );
    other.eval(
        "document.querySelector('input[name=name]').value = 'Beto'; \
         document.querySelector('.button.primary').click()",
    );
    let code = code_shown(other);
    let asked = Instant::now();
    let codes = "document.querySelector('.dv-codes button')";
    home.wait_for("the request over the home", codes);
    let after = asked.elapsed();
    assert!(after < Duration::from_secs(4), "{after:?}");
    assert_eq!(
        home.eval("document.activeElement === document.body"),
        true,
        "it takes no focus"
    );
    let right = format!("document.querySelector('.dv-codes button[aria-label=\"{code}\"]')");
    // A finger that was coming down for the home answers nothing, nor does a
    // tap that began before the codes woke and ends after.
    home.wait_for("the early taps", "window.early === 3");
    assert_eq!(
        home.eval(&format!("!!{right} && !{right}.disabled")),
        true,
        "a tap of the first second"
    );
    panel_in_sight(home, "request", size);
    // Where it asks from, on its line and on one too short for it: no part
    // stands over another, and the dot between two neither begins a line nor
    // ends one.
    for (width, broken) in [("", false), ("150px", true)] {
        let lines = home.eval(&format!(
            "(() => {{ const meta = document.querySelector('.dv-meta'); meta.style.width = '{width}'; \
               const edge = meta.getBoundingClientRect().left; let top = null, end = 0, begun = 0, wrong = []; \
               for (const part of meta.children) {{ const box = part.getBoundingClientRect(); \
                 if (box.top !== top) {{ top = box.top; begun += 1; \
                   if (Math.abs(box.left + parseFloat(getComputedStyle(part).paddingLeft) - edge) > 1) wrong.push(part.textContent); }} \
                 else if (box.left < end - 1) wrong.push('over ' + part.textContent); \
                 end = box.right; }} \
               const cut = getComputedStyle(meta).overflow; meta.style.width = ''; \
               return [meta.children.length > 1, begun > 1, cut, wrong.join()].join(); }})()"
        ));
        let wanted = format!("true,{broken},hidden,");
        assert_eq!(lines, wanted.as_str(), "where it asks from, at '{width}'");
    }
    if phone {
        tap_on(home, &right);
    } else {
        home.eval(&format!("{right}.click()"));
    }
    // Another line may stand there: an approval of a moment ago.
    home.wait_for(
        "the line that says so",
        "document.querySelector('#notice[data-kind=approved]:not([hidden])') \
         && document.querySelector('#notice').innerText.includes('Beto')",
    );
    let line = home.eval("document.querySelector('#notice').innerText");
    let line = line.as_str().unwrap_or_default();
    for said in ["Acesso aprovado", "Beto · ", " · Membro", "Desfazer"] {
        assert!(line.contains(said), "{said}: {line}");
    }
    home.shot(&format!("{}-approved", size.0));
    leaves_the_password_for_later(other);
    other.wait_for(
        "the home of the other device",
        "location.pathname === '/shell' && window.paapeosShell && paapeosShell.look",
    );
    home.click("Undo", "#notice button");
    home.wait_for(
        "that it was undone",
        "document.querySelector('#notice[data-kind=removed]:not([hidden])')",
    );
    let line = home.eval("document.querySelector('#notice').innerText");
    assert!(
        line.as_str()
            .is_some_and(|line| line.contains("Acesso removido")),
        "{line}"
    );
    other.wait_for(
        "that it is out",
        "location.pathname === '/login' && document.querySelector('h1') \
         && document.querySelector('h1')?.textContent === 'Acesso removido'",
    );
    other.shot(&format!("{}-removed", size.0));
}

/// Whoever is let in without a password is offered one before their home
/// (ADR 89).
fn leaves_the_password_for_later(other: &mut Browser) {
    other.wait_for(
        "the offer of a password",
        "location.pathname === '/password' && document.querySelector('.acts a.button')",
    );
    other.eval("document.querySelector('.acts a.button').click()");
}

/// Opens the panel that adds a device, from the control centre.
fn add_device(home: &mut Browser) {
    home.click("the control centre", "#b-control");
    home.click("Add device", "#layers .cs [data-act='add-device']");
}

fn walk_another_device(home: &mut Browser, other: &mut Browser, size: (u32, u32)) {
    keep_given(home, "/device/offer");
    add_device(home);
    home.wait_for("its panel", "document.querySelector('.dv-add .dv-qr')");
    let title = home.eval("document.querySelector('.dv h2').textContent");
    assert_eq!(title, "Adicionar dispositivo");
    panel_in_sight(home, "add", size);
    let address = given(home);
    other.forget();
    other.open(&address);
    // Nothing is typed there: it asks at once.
    let code = code_shown(other);
    home.wait_for(
        "the same panel, asking",
        "document.querySelector('.dv-code')",
    );
    assert_eq!(
        home.eval("document.querySelectorAll('.dv-codes').length"),
        0,
        "its code is typed like any other"
    );
    home.wait_for(
        "the field to wake",
        "!document.querySelector('.dv-code').disabled",
    );
    panel_in_sight(home, "typed", size);
    home.eval("document.querySelector('.dv-code').focus()");
    home.type_text(&code);
    home.enter();
    home.wait_for(
        "the line that says so",
        "document.querySelector('#notice[data-kind=approved]:not([hidden])')",
    );
    // The administrator's own, on its first day: it is offered no password.
    other.wait_for(
        "the home of the new device",
        "location.pathname === '/shell'",
    );
}

fn walk_an_invitation(home: &mut Browser, other: &mut Browser, size: (u32, u32)) {
    let name = format!("Caio {}", size.0);
    keep_given(home, "/device/invitations");
    add_device(home);
    home.click("Invite user", ".dv-add .dv-last button");
    home.wait_for("the name", "document.querySelector('.dv-field input')");
    let title = home.eval("document.querySelector('.dv h2').textContent");
    assert_eq!(title, "Convidar usuário");
    panel_in_sight(home, "invite", size);
    home.eval("document.querySelector('.dv-field input').focus()");
    home.type_text(&name);
    home.enter();
    home.wait_for(
        "the invitation",
        "document.querySelector('.dv-made .dv-qr')",
    );
    panel_in_sight(home, "invited", size);
    // It stays there until somebody uses it.
    let link = given(home);
    other.forget();
    other.open(&link);
    other.wait_for(
        "their own name",
        &format!("document.querySelector('h1') && document.querySelector('h1')?.textContent === 'Convite para {name}'"),
    );
    assert_eq!(
        other.eval("location.hash"),
        "",
        "the ticket left the address"
    );
    other.shot(&format!("{}-invitation", size.0));
    other.click("Sign in", "form[data-enrol] button");
    leaves_the_password_for_later(other);
    other.wait_for(
        "the home of who was invited",
        "location.pathname === '/shell' && document.querySelector('#shell-data') && document.querySelector('#menu')",
    );
    // The search and the menu lead to the password they left for later.
    let leads = other.eval(
        "JSON.parse(document.querySelector('#shell-data').textContent).actions \
           .filter(a => a.id === 'password').map(a => a.name).join() + ' / ' \
         + (document.querySelector('#menu').content.querySelector('[data-act=\"password\"]')?.textContent || '')",
    );
    assert_eq!(leads, "Criar senha / Criar senha");
    home.wait_for(
        "the line in the place of a used invitation",
        &format!(
            "!document.querySelector('.dv-made') \
             && document.querySelector('#notice[data-kind=approved]:not([hidden])')?.innerText.includes('{name} · Membro')"
        ),
    );
}

fn walk_out_and_back(home: &mut Browser, width: u32) {
    // Signing out is in the control centre, at every size.
    home.click("the control centre", "#b-control");
    home.wait_for(
        "the way out",
        "document.querySelector(\".cs form[action='/logout'] button\")",
    );
    home.shot(&format!("{width}-signing-out"));
    home.click("Sign out", ".cs form[action='/logout'] button");
    home.wait_for(
        "who signed out here",
        "document.readyState === 'complete' && document.querySelector('h1') \
         && document.querySelector('h1')?.textContent === 'Sessão encerrada'",
    );
    let shown = home.eval("document.querySelector('main').innerText");
    let shown = shown.as_str().unwrap_or_default();
    for said in [
        "Administrador",
        "Entrar",
        "Outro usuário",
        "Esquecer este dispositivo",
    ] {
        assert!(shown.contains(said), "{said}: {shown}");
    }
    assert_eq!(sticking_out(home), "");
    home.shot(&format!("{width}-signed-out"));
    home.click("Sign in", ".acts .button.primary");
    home.wait_for(
        "the home again",
        "location.pathname === '/shell' && window.paapeosShell && paapeosShell.addDevice",
    );
}
