//! One sign-in for the applications behind a real Traefik, Caddy and nginx
//! (ADR 85), each started by its `.github/live/reach/forward-auth-*.sh` in
//! the workflow `live.yml`: the real `paaped` on this machine, two
//! applications behind the proxy, and a browser that reaches everything
//! through it. The proofs are the same for the three. Without the product a
//! test says it was skipped and passes, and proves nothing.

mod support;

use futures::{SinkExt, StreamExt};
use reqwest::header::{HeaderMap, COOKIE, SET_COOKIE};
use reqwest::Method;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;
use support::house::{browser, browser_of, hidden};
use support::{Lab, LabOptions};
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

const BASE: &str = "https://paapeos.home.example.org";
const WIKI: &str = "https://wiki.home.example.org";
const NOTES: &str = "https://notes.home.example.org";

/// What a browser says when it opens a page.
const PAGE: [(&str, &str); 3] = [
    ("accept", "text/html,*/*;q=0.8"),
    ("sec-fetch-mode", "navigate"),
    ("sec-fetch-dest", "document"),
];
/// What it says for a script.
const SCRIPT: [(&str, &str); 3] = [
    ("accept", "*/*"),
    ("sec-fetch-mode", "cors"),
    ("sec-fetch-dest", "empty"),
];

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    /// Where it leads, by a redirect or by itself.
    fn leads(&self) -> Option<String> {
        let refresh = self.header("refresh").strip_prefix("0;url=");
        let to = refresh.unwrap_or(self.header("location"));
        (!to.is_empty()).then(|| to.to_string())
    }

    /// The application answered: it writes down the request it was given.
    fn reached(&self) -> bool {
        self.body.contains("Hostname: ")
    }

    /// The lines of the request as the application got it, in lowercase.
    fn told(&self, start: &str) -> Vec<String> {
        assert!(self.reached(), "{}: {}", self.status, self.body);
        self.body
            .lines()
            .map(str::to_ascii_lowercase)
            .filter(|line| line.starts_with(start))
            .collect()
    }
}

/// A browser: every name leads to the proxy, the cookies are kept by host,
/// and no redirect is followed by itself.
struct Browser {
    client: reqwest::Client,
    jar: Mutex<BTreeMap<(String, String), String>>,
}

fn host_of(address: &str) -> &str {
    let rest = address.split_once("://").unwrap().1;
    rest.split('/').next().unwrap()
}

impl Browser {
    fn new() -> Browser {
        let mut client = reqwest::Client::builder()
            .no_proxy()
            .http1_only()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            // The laboratory's own certificate.
            .danger_accept_invalid_certs(true);
        for address in [BASE, WIKI, NOTES] {
            // With no port, that of the address asked for is used.
            let proxy = SocketAddr::from(([127, 0, 0, 1], 0));
            client = client.resolve(host_of(address), proxy);
        }
        Browser {
            client: client.build().unwrap(),
            jar: Mutex::default(),
        }
    }

    fn holding(self, cookies: &str) -> Browser {
        for pair in cookies.split("; ") {
            let (name, value) = pair.split_once('=').unwrap();
            let key = (host_of(BASE).to_string(), name.to_string());
            self.jar.lock().unwrap().insert(key, value.to_string());
        }
        self
    }

    fn cookies(&self, address: &str) -> String {
        let jar = self.jar.lock().unwrap();
        let of_host = jar.iter().filter(|((at, _), _)| at == host_of(address));
        let pairs: Vec<String> = of_host.map(|((_, k), v)| format!("{k}={v}")).collect();
        pairs.join("; ")
    }

    fn request(
        &self,
        method: Method,
        address: &str,
        headers: &[(&str, &str)],
    ) -> reqwest::RequestBuilder {
        let mut request = self.client.request(method, address);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let cookies = self.cookies(address);
        if cookies.is_empty() {
            request
        } else {
            request.header(COOKIE, cookies)
        }
    }

    async fn send(&self, address: &str, request: reqwest::RequestBuilder) -> Answer {
        let response = request.send().await.unwrap();
        for value in response.headers().get_all(SET_COOKIE) {
            let value = value.to_str().unwrap();
            let (name, content) = value.split(';').next().unwrap().split_once('=').unwrap();
            let key = (host_of(address).to_string(), name.to_string());
            let mut jar = self.jar.lock().unwrap();
            if value.contains("Max-Age=0") {
                jar.remove(&key);
            } else {
                jar.insert(key, content.to_string());
            }
        }
        Answer {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.text().await.unwrap(),
        }
    }

    async fn get(&self, address: &str, headers: &[(&str, &str)]) -> Answer {
        let request = self.request(Method::GET, address, headers);
        self.send(address, request).await
    }

    /// Follows from `address` to a page that leads no further; also where
    /// the ticket was handed over.
    async fn arrive(&self, address: &str) -> (Answer, String, Option<String>) {
        let (mut at, mut entered) = (address.to_string(), None);
        for _ in 0..8 {
            let answer = self.get(&at, &PAGE).await;
            assert!(!(answer.leads().is_some() && answer.reached()));
            let Some(next) = answer.leads() else {
                return (answer, at, entered);
            };
            if at.contains("/.paapeos/enter") {
                entered = Some(at);
            }
            at = if next.starts_with('/') {
                format!("{BASE}{next}")
            } else {
                next
            };
        }
        panic!("it goes round: {at}");
    }
}

fn options(port: u16) -> LabOptions {
    LabOptions {
        // Where the proxy's container reaches this machine.
        listen: Some(SocketAddr::from(([0, 0, 0, 0], port))),
        server: format!("public_url = \"{BASE}\"\ntrusted_proxies = [\"192.0.2.0/24\"]"),
        extra: format!(
            "[[apps]]\nname = \"Wiki\"\nurl = \"{WIKI}\"\n\
             [[apps]]\nname = \"Notes\"\nurl = \"{NOTES}\"\n\
             [people.ana]\nrole = \"member\"\n\
             [forward_auth.apps.wiki]\nhost = \"{}\"\nname = \"Wiki\"\nlink = \"wiki\"\n\
             skip = [\"/api/\"]\nidentity_headers = true\n\
             [forward_auth.apps.notes]\nhost = \"{}\"\nlink = \"notes\"\n",
            host_of(WIKI),
            host_of(NOTES)
        ),
        ..LabOptions::default()
    }
}

/// The names somebody outside may try to call themselves by.
const CLAIMED: [(&str, &str); 6] = [
    ("Remote-User", "mallory"),
    ("remote-groups", "mallory"),
    ("Remote_User", "mallory"),
    ("REMOTE_USER", "mallory"),
    ("Remote.User", "mallory"),
    ("Remote_Email", "mallory"),
];

/// What the application at `address` answers over a web socket, or the
/// status it was refused with.
async fn echoed(browser: &Browser, address: &str) -> Result<String, u16> {
    let headers = [
        ("connection", "Upgrade"),
        ("upgrade", "websocket"),
        ("sec-websocket-version", "13"),
        ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ("sec-fetch-mode", "websocket"),
    ];
    let request = browser.request(Method::GET, address, &headers);
    let response = request.send().await.unwrap();
    if response.status().as_u16() != 101 {
        return Err(response.status().as_u16());
    }
    let stream = response.upgrade().await.unwrap();
    let mut socket = WebSocketStream::from_raw_socket(stream, Role::Client, None).await;
    socket.send(Message::text("hello")).await.unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(10), socket.next()).await;
    Ok(answer
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap()
        .to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn traefik() {
    proofs("traefik").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn caddy() {
    proofs("caddy").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nginx() {
    proofs("nginx").await;
}

/// What every proxy has to do, when the script of `product` started it.
async fn proofs(product: &str) {
    let variable = format!(
        "PAAPEOS_LIVE_FORWARD_AUTH_{}_PORT",
        product.to_ascii_uppercase()
    );
    let Ok(port) = std::env::var(variable) else {
        assert!(
            std::env::var_os("PAAPEOS_LIVE_REQUIRED").is_none(),
            "{product} was not started"
        );
        eprintln!("skipped: .github/live/reach/forward-auth-{product}.sh was not run");
        return;
    };
    let name = format!("live-forward-auth-{product}");
    let mut lab = Lab::start_with(&name, options(port.parse().unwrap())).await;
    let page = format!("{WIKI}/page?x=1");
    let nobody = Browser::new();

    // ---- With no pass, whoever they say they are.
    for claim in [
        ("user-agent", "Mozilla/5.0"),
        ("user-agent", "paapeos/1"),
        ("authorization", "Bearer x"),
    ] {
        let headers: Vec<_> = PAGE.into_iter().chain([claim]).collect();
        let sent = nobody.get(&page, &headers).await;
        assert_eq!(sent.status, 302, "{claim:?}: {}", sent.body);
        let to = sent.leads().unwrap();
        assert!(
            to.starts_with(&format!("{BASE}/login/continue?to=")),
            "{to}"
        );
        assert!(!sent.reached());
        let headers: Vec<_> = SCRIPT.into_iter().chain([claim]).collect();
        let refused = nobody.get(&page, &headers).await;
        assert_eq!(refused.status, 401, "{claim:?}");
        assert!(
            refused.body.contains("\"sign_in_required\""),
            "{}",
            refused.body
        );
    }
    assert_eq!(echoed(&nobody, &format!("{WIKI}/echo")).await, Err(401));

    // ---- By http, to https, once.
    let http = page.replacen("https", "http", 1);
    let sent = nobody.get(&http, &PAGE).await;
    assert_eq!((sent.status, sent.leads()), (302, Some(page.clone())));

    // ---- What the wiki answers for by itself, with nobody's name.
    let headers: Vec<_> = SCRIPT.into_iter().chain(CLAIMED).collect();
    let api = nobody.get(&format!("{WIKI}/api/x"), &headers).await;
    assert_eq!(api.status, 200);
    assert!(!api.body.contains("mallory"), "{}", api.body);
    assert!(api.told("remote-").is_empty(), "{}", api.body);

    // The server is set up: an administrator is signed in (ADR 86).
    browser(&lab, support::OPERATOR_TOKEN).await;

    // ---- Signed in at the server, through the proxy.
    let eva = Browser::new();
    let (form, at, _) = eva.arrive(&page).await;
    assert!(at.starts_with(&format!("{BASE}/login?next=")), "{at}");
    assert!(
        form.body.contains("<h1>Continue to Wiki</h1>"),
        "{}",
        form.body
    );
    let next = hidden(&form.body, "next").unwrap();
    let login = format!("{BASE}/login");
    let request = eva
        .request(Method::POST, &login, &[("origin", BASE)])
        .form(&[("token", support::VIEWER_TOKEN), ("next", &next)]);
    let signed = eva.send(&login, request).await;
    assert_eq!(signed.status, 303, "{}", signed.body);
    let (wiki, at, entered) = eva
        .arrive(&format!("{BASE}{}", signed.leads().unwrap()))
        .await;
    assert_eq!((wiki.status, at.as_str()), (200, page.as_str()));
    assert!(
        wiki.told("get ")[0].starts_with("get /page?x=1 "),
        "{}",
        wiki.body
    );
    assert_eq!(wiki.told("remote-user"), ["remote-user: viewer"]);
    assert_eq!(wiki.told("remote-groups"), ["remote-groups: viewer"]);

    // ---- The pass of one is nothing to the other.
    let pass = eva.cookies(WIKI);
    let other = nobody
        .request(Method::GET, NOTES, &SCRIPT)
        .header(COOKIE, pass);
    assert_eq!(nobody.send(NOTES, other).await.status, 401);
    let notes = format!("{NOTES}/today");
    let (opened, at, _) = eva.arrive(&notes).await;
    assert_eq!((opened.status, at.as_str()), (200, notes.as_str()));
    assert!(opened.told("remote-").is_empty(), "{}", opened.body);

    // ---- Nobody calls themselves by another name.
    for (address, name) in [(&page, &["remote-user: viewer"][..]), (&notes, &[])] {
        let headers: Vec<_> = PAGE.into_iter().chain(CLAIMED).collect();
        let answer = eva.get(address, &headers).await;
        assert_eq!(answer.status, 200);
        assert!(!answer.body.contains("mallory"), "{}", answer.body);
        assert_eq!(answer.told("remote-user"), name);
    }

    // ---- A ticket spent twice does not open.
    let copy = Browser::new();
    let again = copy.get(&entered.unwrap(), &PAGE).await;
    let to = again.leads().unwrap();
    assert!(to.ends_with("&problem=cookie"), "{to}");
    assert!(copy.cookies(WIKI).is_empty());

    // ---- What is not a page goes through too.
    let echo = format!("{WIKI}/echo");
    assert_eq!(echoed(&eva, &echo).await.as_deref(), Ok("hello"));
    // The application gives back what it is sent while it still reads it.
    // nginx stops sending a request once its answer has begun, so there it
    // is given what fits in one piece.
    let times = if product == "nginx" { 1024 } else { 128 * 1024 };
    let text = "paapeos/".repeat(times);
    let form = format!("{WIKI}/form");
    let request = eva.request(Method::POST, &form, &SCRIPT).body(text.clone());
    let kept = eva.send(&form, request).await;
    assert_eq!(kept.status, 200);
    assert!(kept.body.contains(&text), "{} bytes", kept.body.len());
    // A megabyte arrives to its last byte through each of them: the
    // application takes the number at its end for what it answers next.
    let health = format!("{WIKI}/health");
    let megabyte = format!("{}207", " ".repeat(1024 * 1024));
    let request = eva.request(Method::POST, &health, &SCRIPT).body(megabyte);
    assert_eq!(eva.send(&health, request).await.status, 200);
    assert_eq!(eva.get(&health, &SCRIPT).await.status, 207);

    // ---- A member with no grant.
    let ana = Browser::new().holding(&browser_of(&lab, "ana").await);
    let (denied, _, _) = ana.arrive(&page).await;
    assert_eq!(denied.status, 403);
    assert!(denied.body.contains("Access denied"), "{}", denied.body);
    assert!(!denied.reached());

    // ---- The session revoked, the very next request is refused.
    assert_eq!(eva.get(&page, &SCRIPT).await.status, 200);
    let cookies = eva.cookies(BASE);
    let session = cookies
        .split("; ")
        .find_map(|pair| pair.strip_prefix("__Host-paapeos_session="))
        .and_then(|value| value.split('.').next())
        .unwrap();
    let revoked = reqwest::Client::new()
        .delete(format!("{}/api/v1/sessions/{session}", lab.url()))
        .bearer_auth(support::OPERATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status().as_u16(), 200);
    assert_eq!(eva.get(&page, &SCRIPT).await.status, 401);
    assert_eq!(eva.get(&notes, &SCRIPT).await.status, 401);
    assert_eq!(eva.get(&page, &PAGE).await.status, 302);

    // ---- With the server stopped nothing passes, not even what is skipped.
    lab.kill().await;
    for address in [&page, &format!("{WIKI}/api/x")] {
        let answer = eva.get(address, &PAGE).await;
        assert!((500..600).contains(&answer.status), "{}", answer.status);
        assert!(!answer.reached());
    }
}

/// The configuration the guide shows is the one that was tried: the lines
/// of each proxy, as the settings page gives them, and the sites around them.
#[test]
fn the_guide_shows_the_configuration_that_was_tried() {
    let read = |path: &str| {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
        let text = std::fs::read_to_string(format!("{root}{path}")).unwrap();
        text.replace("\r\n", "\n")
    };
    let guide = read("docs/how-to/put-apps-behind-the-same-provider.md");
    let ask = "http://paapeos.internal:18090/forward-auth";
    for (name, lines) in paapeos_providers::exposure::lines::proxy_lines(ask) {
        assert!(
            guide.contains(lines.trim_end()),
            "the guide does not have the lines of {name}"
        );
    }
    for (product, file, end) in [
        ("traefik", "applications.toml\" <<'TOML'\n", "\nTOML\n"),
        ("caddy", "Caddyfile\" <<'SITES'\n", "\nSITES\n"),
        ("nginx", "default.conf\" <<'SITES'\n", "\nSITES\n"),
    ] {
        let script = read(&format!(".github/live/reach/forward-auth-{product}.sh"));
        let tried = script
            .split_once(file)
            .and_then(|(_, rest)| rest.split_once(end))
            .unwrap_or_else(|| panic!("{product}"))
            .0;
        assert!(guide.contains(tried), "the guide does not have:\n{tried}");
    }
}
