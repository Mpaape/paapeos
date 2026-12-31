//! Signing in without a token, end to end (ADR 86): the real `paaped`
//! binary as the server and, run again with `approve`, as the server's own
//! command; and browsers that hold nothing but their cookies, sending the
//! fields their pages draw.

mod support;

use reqwest::header::{COOKIE, LOCATION, ORIGIN, SET_COOKIE};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use support::house::hidden;
use support::port::Port;
use support::{toml_string, TempDir};

/// The operator of a server that has one.
const TOKEN: &str = support::OPERATOR_TOKEN;
/// Where the two browsers of the local network ask from, and one elsewhere.
const NEAR: &str = "192.168.0.41";
const NEARER: &str = "192.168.0.42";
const FAR: &str = "203.0.113.9";
const PHONE: &str = "Mozilla/5.0 (Linux; Android 15) Chrome/143.0 Mobile";

/// A server with nothing on it but its door.
struct Server {
    process: Child,
    dir: TempDir,
    config: PathBuf,
    url: String,
    _port: Port,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    /// Token sign-in and a state file, and `more` of the configuration. Its
    /// reverse proxy is on this machine, so a test says where a browser is.
    async fn start(tag: &str, more: &str) -> Server {
        let dir = TempDir::new(tag);
        let port = Port::free();
        let config = dir.path().join("config.toml");
        let state = toml_string(&dir.path().join("state.redb").display().to_string());
        let authority = port.authority();
        let url = format!("http://{authority}");
        let text = format!(
            "[server]\nlisten = \"{authority}\"\npublic_url = \"{url}\"\ntrusted_proxies = [\"127.0.0.1/32\"]\n\n\
             [state]\npath = {state}\n\n[updates]\nkeep_clients = false\n\n[auth]\nmode = \"token\"\n{more}\n"
        );
        std::fs::write(&config, text).unwrap();
        let log = std::fs::File::create(dir.path().join("server.log")).unwrap();
        let process = Command::new(env!("CARGO_BIN_EXE_paaped"))
            .arg("--config")
            .arg(&config)
            .env("RUST_LOG", "info")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut server = Server {
            process,
            dir,
            config,
            url,
            _port: port,
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while reqwest::get(format!("{}/healthz", server.url))
            .await
            .is_err()
        {
            assert!(
                server.process.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "the server did not answer: {}",
                server.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        server
    }

    /// One whose operator holds a token, signed in on a browser.
    async fn with_operator(tag: &str) -> (Server, Browser) {
        Server::with_operator_and(tag, "").await
    }

    /// The same, with `more` of the configuration.
    async fn with_operator_and(tag: &str, more: &str) -> (Server, Browser) {
        let hash = paapeos_web::auth::hash_token(TOKEN);
        let server = Server::start(
            tag,
            &format!(
                "\n[[auth.tokens]]\nname = \"ops\"\nrole = \"operator\"\nsha256 = \"{hash}\"\n{more}"
            ),
        )
        .await;
        let mut operator = Browser::at(&server, NEAR);
        let (status, home) = operator.send("/login", &[("token", TOKEN)]).await;
        assert_eq!(status, 303, "{home}");
        (server, operator)
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("server.log")).unwrap_or_default()
    }

    /// Runs `paaped approve` with `arguments` as the server's account does,
    /// without a terminal: its exit code and what it wrote.
    async fn approve(&self, arguments: &[&str]) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_paaped"));
        command
            .arg("--config")
            .arg(&self.config)
            .arg("approve")
            .args(arguments)
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::null());
        let output = tokio::task::spawn_blocking(move || command.output().unwrap())
            .await
            .unwrap();
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.code().unwrap(), text)
    }

    /// The audit log, as `reader` sees it.
    async fn audit(&self, reader: &mut Browser) -> String {
        let (status, page) = reader.open("/api/v1/audit").await;
        assert_eq!(status, 200, "{page}");
        page
    }
}

/// A browser: an address and the cookies it was given.
struct Browser {
    base: String,
    from: &'static str,
    cookies: Vec<(String, String)>,
    client: reqwest::Client,
}

impl Browser {
    fn at(server: &Server, from: &'static str) -> Browser {
        Browser {
            base: server.url.clone(),
            from,
            cookies: Vec::new(),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
        }
    }

    async fn go(&mut self, request: reqwest::RequestBuilder) -> (u16, String) {
        let cookies = self
            .cookies
            .iter()
            .fold(String::new(), |mut all, (name, value)| {
                let _ = write!(all, "{name}={value}; ");
                all
            });
        let response = request
            .header(COOKIE, cookies)
            .header("user-agent", PHONE)
            .header("x-forwarded-for", self.from)
            .header("accept-language", "en")
            .send()
            .await
            .unwrap();
        for set in response.headers().get_all(SET_COOKIE) {
            let set = set.to_str().unwrap();
            let (name, value) = set.split(';').next().unwrap().split_once('=').unwrap();
            self.cookies.retain(|(known, _)| known != name);
            if !set.contains("Max-Age=0") {
                self.cookies.push((name.to_string(), value.to_string()));
            }
        }
        let status = response.status().as_u16();
        let to = response.headers().get(LOCATION).cloned();
        match to {
            Some(to) => (status, to.to_str().unwrap().to_string()),
            None => (status, response.text().await.unwrap()),
        }
    }

    /// The page at `path`, or where it sends the browser.
    async fn open(&mut self, path: &str) -> (u16, String) {
        let request = self.client.get(format!("{}{path}", self.base));
        self.go(request).await
    }

    async fn send(&mut self, path: &str, fields: &[(&str, &str)]) -> (u16, String) {
        let request = self
            .client
            .post(format!("{}{path}", self.base))
            .header(ORIGIN, &self.base)
            .form(fields);
        self.go(request).await
    }

    /// Asks to be let in with `fields`: the verification code it shows.
    async fn ask(&mut self, fields: &[(&str, &str)]) -> String {
        let (status, to) = self.send("/login/device", fields).await;
        assert_eq!((status, to.as_str()), (303, "/login/device?sent=1"), "{to}");
        code_of(&self.open("/login/device").await.1)
    }

    /// The page of its request again, once enough time went by to look.
    async fn look(&mut self) -> (u16, String) {
        tokio::time::sleep(Duration::from_secs(5)).await;
        self.open("/login/device").await
    }

    /// It was let in: its waiting page goes on to a page of the server.
    async fn goes_on(&mut self) {
        let (status, to) = self.look().await;
        assert_eq!(status, 303, "{to}");
        assert!(!to.starts_with("/login"), "{to}");
    }

    /// Who it is signed in as: the name and the role.
    async fn who(&mut self) -> (String, String) {
        let (status, body) = self.open("/api/v1/whoami").await;
        assert_eq!(status, 200, "{body}");
        let me: Value = serde_json::from_str(&body).unwrap();
        (
            me["name"].as_str().unwrap().to_string(),
            me["role"].as_str().unwrap().to_string(),
        )
    }

    /// Answers the request `/device` shows: the fields its page draws, and
    /// `given`, the code.
    async fn answer(&mut self, path: &str, given: (&str, &str)) -> (u16, String) {
        let (status, page) = self.open(path).await;
        assert_eq!(status, 200, "{page}");
        assert!(
            page.contains(&format!("name=\"{}\"", given.0)),
            "{given:?}: {page}"
        );
        let drawn: Vec<(&str, String)> = ["csrf", "code", "who", "role", "term"]
            .into_iter()
            .filter_map(|name| Some((name, hidden(&page, name)?)))
            .collect();
        let mut fields: Vec<(&str, &str)> = drawn
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        fields.push(given);
        self.send("/device", &fields).await
    }
}

/// The verification code on the moon of a waiting page.
fn code_of(page: &str) -> String {
    let shown = page
        .split("aria-label=\"Verification code ")
        .nth(1)
        .unwrap_or_else(|| panic!("a code: {page}"));
    shown
        .split('"')
        .next()
        .unwrap()
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

/// Whether `text` has `code` as a number of its own: 19 is not said by the
/// address 192.168.0.41.
fn says(text: &str, code: &str) -> bool {
    text.split_whitespace()
        .any(|word| word.trim_matches(|c: char| !c.is_ascii_digit()) == code)
}

/// Another code of as many digits.
fn other_than(code: &str) -> String {
    let next = code.parse::<u32>().unwrap() + 1;
    let first = 10u32.pow(u32::try_from(code.len()).unwrap() - 1);
    if next < first * 10 { next } else { first }.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_server_lets_its_first_administrator_in_with_its_own_command() {
    let server = Server::start("first", "").await;
    let mut phone = Browser::at(&server, NEAR);
    let (status, page) = phone.open("/login").await;
    assert_eq!(status, 200);
    assert!(
        page.contains("Initial setup") && page.contains("No administrator registered."),
        "{page}"
    );
    // The line is logged, with nothing secret in it.
    let key = std::fs::read_to_string(server.dir.path().join("local.key")).unwrap();
    let log = server.log();
    assert!(
        log.contains("approve") && !log.contains(key.trim()),
        "{log}"
    );

    let code = phone.ask(&[("next", "/")]).await;
    assert_eq!(code.len(), 2);
    // Without the code it says what waits, and takes nothing.
    let (end, listed) = server.approve(&[]).await;
    assert_eq!(end, 2, "{listed}");
    assert!(
        listed.contains(NEAR) && listed.contains("Administrator"),
        "{listed}"
    );
    assert!(!says(&listed, &code), "{listed}");
    let (end, said) = server.approve(&[&code]).await;
    assert_eq!(end, 0, "{said}\n{}", server.log());

    let (_, page) = phone.look().await;
    assert!(page.contains("Create the administrator"), "{page}");
    let (status, to) = phone
        .send("/login/administrator", &[("name", "Ana Lima")])
        .await;
    let first = "/password?next=/&sent=1";
    assert_eq!((status, to.as_str()), (303, first), "{}", server.log());
    // They choose a password (ADR 89): another device needs nobody then.
    let (_, page) = phone.open("/password?next=/").await;
    let csrf = page.split("name=\"csrf\" value=\"").nth(1).unwrap()[..64].to_string();
    let chosen = [("csrf", csrf.as_str()), ("password", "a long walk home")];
    let (status, to) = phone.send("/password", &chosen).await;
    let offer = "/second-factor?why=offer&next=/";
    assert_eq!((status, to.as_str()), (303, offer), "{}", server.log());
    // Two-step verification goes with it (ADR 90): asked once, and never again.
    let later = [("csrf", csrf.as_str()), ("step", "later"), ("next", "/")];
    let (status, to) = phone.send("/second-factor", &later).await;
    assert_eq!((status, to.as_str()), (303, "/"), "{}", server.log());
    let mut tablet = Browser::at(&server, NEARER);
    let typed = [("name", "Ana Lima"), ("password", "a long walk home")];
    let (status, to) = tablet.send("/login", &typed).await;
    assert_eq!((status, to.as_str()), (303, "/?sent=1"), "{}", server.log());
    assert_eq!(tablet.who().await, ("ana-lima".into(), "operator".into()));
    let (status, home) = phone.open("/").await;
    assert_eq!(status, 200, "{home}");
    assert_eq!(phone.who().await, ("ana-lima".into(), "operator".into()));
    let audit = server.audit(&mut phone).await;
    assert!(audit.contains("device.approve_local"), "{audit}");
    // Nothing typed is in the log.
    let log = server.log();
    assert!(!log.contains("Ana Lima"), "{log}");
    // The server is set up: nobody becomes the first any more.
    let (_, page) = Browser::at(&server, NEARER).open("/login").await;
    assert!(!page.contains("Initial setup"), "{page}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_code_at_the_command_ends_the_request_and_admits_nobody() {
    let server = Server::start("wrong", "").await;
    let mut phone = Browser::at(&server, NEAR);
    let code = phone.ask(&[]).await;
    let (end, said) = server.approve(&[&other_than(&code)]).await;
    assert_eq!(end, 1, "{said}");
    assert!(said.contains("Wrong code"), "{said}");
    let (end, _) = server.approve(&[&code]).await;
    assert_ne!(end, 0, "one try, and it was wrong");
    let (_, page) = phone.look().await;
    assert!(page.contains("The code given does not match."), "{page}");
    let (_, to) = phone.send("/login/administrator", &[("name", "Eve")]).await;
    assert_ne!(to, "/");
    assert_eq!(phone.open("/api/v1/whoami").await.0, 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_browser_is_let_in_as_a_new_member_with_one_tap() {
    let (server, mut operator) = Server::with_operator("member").await;
    let mut phone = Browser::at(&server, NEARER);
    let code = phone.ask(&[("name", "Bo")]).await;
    let (status, page) = operator.answer("/device", ("choice", &code)).await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("Access approved"), "{page}");
    phone.goes_on().await;
    assert_eq!(phone.who().await, ("bo".into(), "member".into()));
    let (_, people) = operator.open("/settings/people").await;
    assert!(people.contains("Bo"), "{people}");
}

/// The application of a phone sends the name its page asked for: somebody
/// nobody has is added and it is let in as them, not as whoever approved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_application_of_a_new_member_is_let_in_as_them() {
    let (server, mut operator) = Server::with_operator("application").await;
    let mut phone = Browser::at(&server, NEARER);
    let ask = [("device_name", "paapeOS Android"), ("name", "Bo")];
    let (status, asked) = phone.send("/api/v1/device/code", &ask).await;
    assert_eq!(status, 200, "{asked}");
    let asked: Value = serde_json::from_str(&asked).unwrap();
    let code = asked["verification_code"].as_str().unwrap();
    let (status, page) = operator.answer("/device", ("choice", code)).await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("paapeOS application · Bo · Member"), "{page}");
    let collect = [
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("device_code", asked["device_code"].as_str().unwrap()),
    ];
    let (status, given) = phone.send("/api/v1/device/token", &collect).await;
    assert_eq!(status, 200, "{given}");
    let given: Value = serde_json::from_str(&given).unwrap();
    let request = phone
        .client
        .get(format!("{}/api/v1/whoami", server.url))
        .bearer_auth(given["access_token"].as_str().unwrap());
    let (status, me) = phone.go(request).await;
    assert_eq!(status, 200, "{me}");
    let me: Value = serde_json::from_str(&me).unwrap();
    assert_eq!((&me["name"], &me["role"]), (&"bo".into(), &"member".into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wrong_one_of_three_admits_nobody_and_makes_no_user() {
    let (server, mut operator) = Server::with_operator("tap").await;
    let mut phone = Browser::at(&server, NEARER);
    let code = phone.ask(&[("name", "Bo")]).await;
    let (_, page) = operator.open("/device").await;
    let wrong = page
        .split("name=\"choice\" value=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|choice| *choice != code)
        .expect("three codes")
        .to_string();
    let (status, page) = operator.answer("/device", ("choice", &wrong)).await;
    assert_eq!(status, 403, "{page}");
    assert!(page.contains("No access was granted."), "{page}");
    let (_, page) = phone.look().await;
    assert!(page.contains("The code given does not match."), "{page}");
    let (_, people) = operator.open("/settings/people").await;
    assert!(!people.contains("people/bo"), "{people}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_administrator_is_let_in_by_the_typed_code_only() {
    let (server, mut operator) = Server::with_operator("operator").await;
    // The name is the approver's: it will be an administrator's device.
    let mut computer = Browser::at(&server, NEARER);
    let code = computer.ask(&[("name", "ops")]).await;
    let (_, page) = operator.open("/device").await;
    assert!(
        page.contains("name=\"typed\"") && !page.contains("name=\"choice\""),
        "{page}"
    );
    // A choice sent all the same is refused, and ends the request.
    let csrf = hidden(&page, "csrf").unwrap();
    let id = hidden(&page, "code").unwrap();
    let forged = [
        ("csrf", csrf.as_str()),
        ("code", id.as_str()),
        ("who", "me"),
        ("role", "operator"),
        ("choice", code.as_str()),
    ];
    let (status, page) = operator.send("/device", &forged).await;
    assert_eq!(status, 403, "{page}");
    let (_, page) = computer.look().await;
    assert!(page.contains("The code given does not match."), "{page}");

    let mut computer = Browser::at(&server, "192.168.0.43");
    let code = computer.ask(&[("name", "ops")]).await;
    let (status, page) = operator.answer("/device", ("typed", &code)).await;
    assert_eq!(status, 200, "{page}");
    computer.goes_on().await;
    assert_eq!(computer.who().await, ("ops".into(), "operator".into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browser_from_outside_shows_six_digits_that_are_typed() {
    let (server, mut operator) = Server::with_operator("outside").await;
    let mut phone = Browser::at(&server, FAR);
    let code = phone.ask(&[("name", "Bo")]).await;
    assert_eq!(code.len(), 6);
    let (_, page) = operator.open("/device").await;
    assert!(
        page.contains(FAR) && page.contains("external network") && !page.contains("(via"),
        "{page}"
    );
    assert!(
        !page.contains("name=\"choice\"") && !page.contains(&code),
        "{page}"
    );
    let (status, page) = operator.answer("/device", ("typed", &code)).await;
    assert_eq!(status, 200, "{page}");
    phone.goes_on().await;
    assert_eq!(phone.who().await, ("bo".into(), "member".into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_administrator_signed_in_nowhere_comes_back_by_the_command() {
    let (server, mut operator) =
        Server::with_operator_and("back", "\n[people.ana]\nrole = \"member\"\n").await;
    let (_, page) = operator.open("/sessions").await;
    let csrf = hidden(&page, "csrf").unwrap();
    operator.send("/logout", &[("csrf", &csrf)]).await;
    let mut phone = Browser::at(&server, NEAR);
    let (_, page) = phone.open("/login").await;
    assert!(page.contains("No signed-in device to approve."), "{page}");
    // Not said to who is elsewhere.
    let (_, page) = Browser::at(&server, FAR).open("/login").await;
    assert!(!page.contains("No signed-in device"), "{page}");

    let code = phone.ask(&[("server", "on")]).await;
    let (end, said) = server.approve(&[&code, "--user", "nobody"]).await;
    assert_eq!(end, 2, "{said}");
    // Of several users it does not guess, and it may be told which.
    let (end, said) = server.approve(&[&code]).await;
    assert_eq!(end, 2, "{said}");
    assert!(said.contains("--user") && said.contains("ana"), "{said}");
    let (end, said) = server.approve(&[&code, "--user", "ops"]).await;
    assert_eq!(end, 0, "{said}");
    phone.goes_on().await;
    assert_eq!(phone.who().await, ("ops".into(), "operator".into()));
    let audit = server.audit(&mut phone).await;
    assert!(audit.contains("device.approve_local"), "{audit}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_still_signs_in_on_a_page_of_its_own() {
    let hash = paapeos_web::auth::hash_token(TOKEN);
    let server = Server::start(
        "token",
        &format!("\n[[auth.tokens]]\nname = \"ops\"\nrole = \"operator\"\nsha256 = \"{hash}\"\n"),
    )
    .await;
    let mut browser = Browser::at(&server, NEAR);
    let (_, page) = browser.open("/login").await;
    assert!(
        page.contains("/login?with=token") && !page.contains("name=\"token\""),
        "{page}"
    );
    let (_, page) = browser.open("/login?with=token").await;
    assert!(page.contains("name=\"token\""), "{page}");
    let (status, page) = browser.send("/login", &[("token", "not the token")]).await;
    assert_eq!(status, 401);
    assert!(page.contains("name=\"token\""), "{page}");
    let (status, _) = browser.send("/login", &[("token", TOKEN)]).await;
    assert_eq!(status, 303);
    assert_eq!(browser.who().await, ("ops".into(), "operator".into()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_is_still_approved_by_its_link() {
    let (server, mut operator) = Server::with_operator("program").await;
    let client = reqwest::Client::new();
    let asked: Value = client
        .post(format!("{}/api/v1/device/code", server.url))
        .header("x-forwarded-for", NEAR)
        .form(&[("device_name", "Terminal")])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        asked["verification_code"].as_str().map(str::len),
        Some(2),
        "{asked}"
    );
    let link = asked["verification_uri_complete"].as_str().unwrap();
    let path = link.strip_prefix(&server.url).expect("an address of ours");
    let shown = asked["user_code"].as_str().unwrap();
    let (status, page) = operator.answer(path, ("typed", shown)).await;
    assert_eq!(status, 200, "{page}");
    let credential: Value = client
        .post(format!("{}/api/v1/device/token", server.url))
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("device_code", asked["device_code"].as_str().unwrap()),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(credential["access_token"].is_string(), "{credential}");
}

/// The script of a signed-in browser's home: it asks with the CSRF token of
/// its session.
struct Home<'a> {
    browser: &'a mut Browser,
    csrf: String,
}

impl Home<'_> {
    async fn of(browser: &mut Browser) -> Home<'_> {
        let (status, page) = browser.open("/sessions").await;
        assert_eq!(status, 200, "{page}");
        let csrf = hidden(&page, "csrf").unwrap();
        Home { browser, csrf }
    }

    /// The answer's status, and its body or null.
    async fn ask(&mut self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let url = format!("{}/api/v1/device/{path}", self.browser.base);
        let request = self
            .browser
            .client
            .request(method.parse().unwrap(), url)
            .header("x-csrf-token", &self.csrf)
            .header(ORIGIN, &self.browser.base);
        let request = match method {
            "POST" => request.json(body),
            _ => request,
        };
        let (status, text) = self.browser.go(request).await;
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn look(&mut self) -> Value {
        let (status, now) = self.ask("GET", "requests", &Value::Null).await;
        assert_eq!(status, 200, "{now}");
        now
    }

    /// Answers the request that waits with `code`: what is said of it.
    async fn let_in(&mut self, code: &str) -> Value {
        let now = self.look().await;
        let id = now["requests"][0]["id"].as_str().expect("a request");
        let (status, given) = self
            .ask(
                "POST",
                &format!("requests/{id}"),
                &json!({ "answer": code }),
            )
            .await;
        assert_eq!(status, 200, "{given}");
        given["approved"].clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_is_answered_on_the_home_and_undone() {
    let (server, mut operator) = Server::with_operator("home").await;
    let mut phone = Browser::at(&server, NEARER);
    let code = phone.ask(&[("name", "Bo")]).await;
    let mut home = Home::of(&mut operator).await;
    let now = home.look().await;
    let one = &now["requests"][0];
    assert_eq!(
        (&one["answer"], &one["local"], &one["role"]),
        (&json!("choose"), &json!(true), &json!("member")),
        "{one}"
    );
    assert!(
        one["choices"].as_array().unwrap().contains(&json!(code)),
        "{one}"
    );
    let approved = home.let_in(&code).await;
    assert_eq!(approved["line"], "Bo · Member");
    phone.goes_on().await;
    assert_eq!(phone.who().await, ("bo".into(), "member".into()));

    let id = approved["id"].as_str().unwrap();
    let undo = format!("approvals/{id}/undo");
    let (status, gone) = home.ask("POST", &undo, &json!({})).await;
    assert_eq!(status, 200, "{gone}");
    assert_eq!(phone.open("/api/v1/whoami").await.0, 401);
    let (_, state) = phone.open("/login/device/state").await;
    assert!(state.contains("\"removed\""), "{state}");
    let (_, page) = phone.open("/login").await;
    assert!(page.contains("Access removed"), "{page}");
    // The user this approval made goes with it; the audit keeps both.
    let (_, people) = operator.open("/settings/people").await;
    assert!(!people.contains("people/bo"), "{people}");
    let audit = server.audit(&mut operator).await;
    for action in ["device.request", "device.admit", "session.revoke"] {
        assert!(audit.contains(action), "{action}: {audit}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undoing_an_approval_keeps_a_user_who_has_another_device() {
    let (server, mut operator) = Server::with_operator("kept").await;
    let mut phone = Browser::at(&server, NEARER);
    let mut tablet = Browser::at(&server, "192.168.0.43");
    let code = phone.ask(&[("name", "Cora")]).await;
    let mut home = Home::of(&mut operator).await;
    let made = home.let_in(&code).await;
    phone.goes_on().await;
    let code = tablet.ask(&[("name", "Cora")]).await;
    home.let_in(&code).await;
    tablet.goes_on().await;
    assert_eq!(tablet.who().await, ("cora".into(), "member".into()));

    let undo = format!("approvals/{}/undo", made["id"].as_str().unwrap());
    let (status, gone) = home.ask("POST", &undo, &json!({})).await;
    assert_eq!(status, 200, "{gone}");
    assert_eq!(phone.open("/api/v1/whoami").await.0, 401);
    assert_eq!(tablet.who().await, ("cora".into(), "member".into()));
    let (_, people) = operator.open("/settings/people").await;
    assert!(people.contains("people/cora"), "{people}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_of_ones_own_is_added_by_an_address_and_a_typed_code() {
    let (server, mut operator) = Server::with_operator("add").await;
    let mut home = Home::of(&mut operator).await;
    let (status, offer) = home.ask("POST", "offer", &json!({})).await;
    assert_eq!(status, 200, "{offer}");
    let marker = offer["url"].as_str().unwrap().split("add=").nth(1).unwrap();

    let mut computer = Browser::at(&server, NEARER);
    let (_, page) = computer.open(&format!("/login?add={marker}")).await;
    assert!(page.contains("data-ask") && !page.contains("ops"), "{page}");
    let code = computer.ask(&[("add", marker)]).await;
    let mut late = Browser::at(&server, "192.168.0.43");
    let (status, page) = late.send("/login/device", &[("add", marker)]).await;
    assert_eq!(status, 409, "{page}");

    let now = home.look().await;
    let one = &now["requests"][0];
    assert_eq!(
        (&one["added"], &one["answer"], &one["choices"]),
        (&json!(true), &json!("type"), &Value::Null),
        "the address has no power: {one}"
    );
    assert_eq!(now["offer"]["contested"], true, "{now}");
    home.let_in(&code).await;
    computer.goes_on().await;
    assert_eq!(computer.who().await, ("ops".into(), "operator".into()));

    // Let in today, it makes no administrator and invites nobody as one.
    let mut young = Home::of(&mut computer).await;
    let more = json!({ "name": "Eve", "role": "operator" });
    let (status, refused) = young.ask("POST", "invitations", &more).await;
    assert_eq!(
        (status, &refused["code"]),
        (403, &json!("first_day")),
        "{refused}"
    );
    let (_, people) = operator.open("/settings/people").await;
    assert!(!people.contains("people/eve"), "{people}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_is_invited_by_a_link_that_is_used_once() {
    let (server, mut operator) = Server::with_operator("invite").await;
    let mut home = Home::of(&mut operator).await;
    let asked = json!({ "name": "Ana Lima", "role": "member" });
    let (status, made) = home.ask("POST", "invitations", &asked).await;
    assert_eq!(status, 200, "{made}");
    let ticket = made["url"].as_str().unwrap().split('#').nth(1).unwrap();
    let mut phone = Browser::at(&server, FAR);
    let (status, name) = phone
        .send("/device/enrol/name", &[("ticket", ticket)])
        .await;
    assert_eq!((status, name.as_str()), (200, "{\"name\":\"Ana Lima\"}"));
    let (status, page) = phone.send("/device/enrol", &[("ticket", ticket)]).await;
    assert_eq!(status, 303, "{page}");
    assert_eq!(phone.who().await, ("ana-lima".into(), "member".into()));
    let mut second = Browser::at(&server, FAR);
    let (status, _) = second
        .send("/device/enrol/name", &[("ticket", ticket)])
        .await;
    assert_eq!(status, 410, "used");
    let (status, _) = second.send("/device/enrol", &[("ticket", ticket)]).await;
    assert_eq!(status, 410);
    assert_eq!(second.open("/api/v1/whoami").await.0, 401);

    // Taken back before it is used, with the user it made.
    let asked = json!({ "name": "Caio", "role": "member" });
    let (_, made) = home.ask("POST", "invitations", &asked).await;
    let path = format!("invitations/{}", made["id"].as_str().unwrap());
    let (status, _) = home.ask("DELETE", &path, &Value::Null).await;
    assert_eq!(status, 204);
    let ticket = made["url"].as_str().unwrap().split('#').nth(1).unwrap();
    let (status, _) = second.send("/device/enrol", &[("ticket", ticket)]).await;
    assert_eq!(status, 410);
    let (_, people) = operator.open("/settings/people").await;
    assert!(
        people.contains("people/ana-lima") && !people.contains("people/caio"),
        "{people}"
    );
    let audit = server.audit(&mut operator).await;
    for action in ["device.invite", "device.enrol", "device.invite_cancel"] {
        assert!(audit.contains(action), "{action}: {audit}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browser_that_signed_out_is_nobody_until_it_comes_back() {
    let (server, _operator) = Server::with_operator("locked").await;
    let mut phone = Browser::at(&server, NEARER);
    let fields = [("token", TOKEN), ("remember", "on")];
    assert_eq!(phone.send("/login", &fields).await.0, 303);
    let before = phone.cookies.clone();
    let (_, page) = phone.open("/sessions").await;
    let csrf = hidden(&page, "csrf").unwrap();
    phone.send("/logout", &[("csrf", &csrf)]).await;
    assert_eq!(phone.open("/api/v1/whoami").await.0, 401);
    let (_, page) = phone.open("/login").await;
    assert!(
        page.contains("Signed out") && page.contains("Forget this device"),
        "{page}"
    );
    let csrf = hidden(&page, "csrf").unwrap();
    // Not without what its page drew.
    phone.send("/login/known", &[("csrf", "0")]).await;
    assert_eq!(phone.open("/api/v1/whoami").await.0, 401);
    let (status, to) = phone.send("/login/known", &[("csrf", &csrf)]).await;
    assert_eq!(status, 303, "{to}");
    assert_eq!(phone.who().await, ("ops".into(), "operator".into()));
    let audit = server.audit(&mut phone).await;
    for action in ["session.lock", "session.unlock"] {
        assert!(audit.contains(action), "{action}: {audit}");
    }
    // The cookie from before it signed out opens nothing, and ends it all.
    let mut copy = Browser::at(&server, FAR);
    copy.cookies = before;
    assert_eq!(copy.open("/api/v1/whoami").await.0, 401);
}

/// A password set on the server itself (ADR 89) opens a session, and what was
/// typed, right or wrong, is in no log, no audit and no answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_password_set_on_the_server_is_written_nowhere() {
    use std::io::Write as _;
    const CHOSEN: &str = "a long walk home";
    const WRONG: &str = "nothing of the kind";
    let (server, mut operator) = Server::with_operator("password").await;
    let mut command = Command::new(env!("CARGO_BIN_EXE_paaped"));
    command
        .arg("--config")
        .arg(&server.config)
        .args(["password", "--user", "ops"])
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let set = tokio::task::spawn_blocking(move || {
        let mut set = command.spawn().unwrap();
        let mut typed = set.stdin.take().unwrap();
        typed.write_all(format!("{CHOSEN}\n").as_bytes()).unwrap();
        drop(typed);
        set.wait_with_output().unwrap()
    });
    let set = set.await.unwrap();
    let mut said = format!("{set:?}");
    assert!(set.status.success(), "{said}");
    let mut phone = Browser::at(&server, NEARER);
    for (password, expected) in [(WRONG, 401), (CHOSEN, 303)] {
        let typed = [("name", "ops"), ("password", password)];
        let (status, answer) = phone.send("/login", &typed).await;
        assert_eq!(status, expected, "{answer}");
        said.push_str(&answer);
    }
    assert_eq!(phone.who().await, ("ops".into(), "operator".into()));
    let audit = server.audit(&mut operator).await;
    assert!(audit.contains("password.set"), "{audit}");
    said.push_str(&audit);
    said.push_str(&server.log());
    for typed in [CHOSEN, WRONG] {
        assert!(!said.contains(typed), "{typed}: {said}");
    }
}

/// The two-step verification of a user on a real server (ADR 90): turned on in
/// a browser, asked of another, turned off by the server's command; and no key
/// and no code, right or wrong, is in a log, in the audit log or in an answer
/// after the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_factor_is_written_nowhere_and_the_command_turns_it_off() {
    const CHOSEN: &str = "a long walk home";
    let (server, mut operator) = Server::with_operator("second").await;
    let (_, page) = operator.open("/password").await;
    let csrf = hidden(&page, "csrf").unwrap();
    let fields = [("csrf", csrf.as_str()), ("password", CHOSEN)];
    assert_eq!(operator.send("/password", &fields).await.0, 303);
    let step = [
        ("csrf", csrf.as_str()),
        ("step", "password"),
        ("password", CHOSEN),
    ];
    let (status, to) = operator.send("/second-factor", &step).await;
    assert_eq!((status, to.as_str()), (303, "/second-factor"));
    let (_, page) = operator.open("/second-factor").await;
    let address = page.split("href=\"otpauth:").nth(1).unwrap();
    let address = format!("otpauth:{}", address.split('"').next().unwrap());
    let address = address.replace("&amp;", "&");
    let app = totp_rs::Totp::from_url(&address).unwrap();
    let key = address.split("secret=").nth(1).unwrap();
    let key = key.split('&').next().unwrap().to_string();
    let now = paapeos_core::model::time::now_unix;
    let first = app.generate(now()).to_string();
    let on = [
        ("csrf", csrf.as_str()),
        ("step", "on"),
        ("code", first.as_str()),
    ];
    let (status, page) = operator.send("/second-factor", &on).await;
    assert_eq!(status, 200, "{page}");
    let codes = page.split("<ul class=\"kept\">").nth(1).unwrap();
    let codes = codes.split("</ul>").next().unwrap();
    let codes: Vec<String> = codes
        .split("<li>")
        .skip(1)
        .map(|one| one.trim_end_matches("</li>").to_string())
        .collect();
    assert_eq!(codes.len(), 10);

    let mut said = String::new();
    let mut phone = Browser::at(&server, NEARER);
    let typed = [("name", "ops"), ("password", CHOSEN)];
    let (status, to) = phone.send("/login", &typed).await;
    assert_eq!((status, to.as_str()), (303, "/login/code?sent=1"));
    assert_eq!(phone.open("/api/v1/whoami").await.0, 401);
    // The code that turned it on is used, and the next one is good.
    let next = app.generate(now() + 30).to_string();
    for (code, expected) in [(&first, 401), (&next, 303)] {
        let (status, answer) = phone.send("/login/code", &[("code", code)]).await;
        assert_eq!(status, expected, "{answer}");
        said.push_str(&answer);
    }
    assert_eq!(phone.who().await, ("ops".into(), "operator".into()));

    let command = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_paaped"));
        command
            .arg("--config")
            .arg(&server.config)
            .arg("second-factor")
            .args(arguments)
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::null());
        async move {
            let run = tokio::task::spawn_blocking(move || command.output().unwrap());
            let run = run.await.unwrap();
            let mut text = String::from_utf8_lossy(&run.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&run.stderr));
            (run.status.code().unwrap(), text)
        }
    };
    let (end, text) = command(&["--user", "ops"]).await;
    assert_eq!(end, 2, "{text}");
    let (end, text) = command(&["--user", "nobody", "--off"]).await;
    assert_eq!(end, 1, "{text}");
    for expected in [
        "Two-step verification of ops is off.",
        "ops does not use two-step verification.",
    ] {
        let (end, text) = command(&["--user", "ops", "--off"]).await;
        assert_eq!((end, text.trim()), (0, expected));
    }
    let mut other = Browser::at(&server, FAR);
    let (status, to) = other.send("/login", &typed).await;
    assert_eq!((status, to.as_str()), (303, "/?sent=1"));

    let audit = server.audit(&mut operator).await;
    for action in ["second_factor.on", "second_factor.off"] {
        assert!(audit.contains(action), "{action}: {audit}");
    }
    said.push_str(&audit);
    said.push_str(&server.log());
    let (_, notices) = operator.open("/notifications").await;
    said.push_str(&notices);
    for secret in codes.iter().chain([&key, &first, &next]) {
        assert!(!said.contains(secret.as_str()), "{secret}: {said}");
    }
}

/// With no token in the file, whoever is let in is kept in the state: without
/// one nobody could sign in, and the server says so instead of starting.
#[test]
fn a_server_with_neither_a_token_nor_a_state_does_not_start() {
    let dir = TempDir::new("no-way-in");
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "[auth]\nmode = \"token\"\n").unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_paaped"))
        .arg("--config")
        .arg(&config)
        .arg("--check")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&checked.stderr).into_owned();
    assert!(!checked.status.success(), "{said}");
    assert!(said.contains("Set [state] path"), "{said}");
}
