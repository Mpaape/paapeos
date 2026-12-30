//! One sign-in for the applications behind a reverse proxy, end to end
//! (ADR 85): the real `paaped` binary, and the test in the proxy's place
//! over HTTP. Somebody opens an application without being signed in, signs
//! in with a token or by an invitation, arrives where they were going,
//! opens a second application with nothing to press, and is out of both as
//! soon as their session is revoked. (The provider's way is walked in
//! `paapeos-web`, whose tests have one.)

mod support;

use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use std::cell::RefCell;
use std::collections::BTreeMap;
use support::house::{browser, browser_of, hidden};
use support::{Lab, LabOptions};

const BASE: &str = "https://paapeos.home.example.org";
const WIKI: &str = "wiki.home.example.org";
const NOTES: &str = "notes.home.example.org";

fn options() -> LabOptions {
    LabOptions {
        server: format!("public_url = \"{BASE}\"\ntrusted_proxies = [\"127.0.0.1\"]"),
        extra: format!(
            "[[apps]]\nname = \"Wiki\"\nurl = \"https://{WIKI}\"\n\
             [[services]]\nid = \"notes\"\nadapter = \"web\"\nurl = \"http://127.0.0.1:1\"\n\
             [people.ana]\nrole = \"member\"\ndisplay = \"Ana\"\n\
             [access.links.wiki]\nhousehold = \"open\"\n\
             [forward_auth.apps.wiki]\nhost = \"{WIKI}\"\nname = \"Wiki\"\nlink = \"wiki\"\n\
             skip = [\"/api/\"]\nidentity_headers = true\n\
             [forward_auth.apps.notes]\nhost = \"{NOTES}\"\nservice = \"notes\"\n"
        ),
        ..LabOptions::default()
    }
}

struct Answer {
    status: u16,
    headers: reqwest::header::HeaderMap,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    /// Where it leads: by a redirect, or by a page that moves on by itself.
    fn next(&self) -> String {
        let refresh = self.header("refresh");
        let to = refresh
            .strip_prefix("0;url=")
            .unwrap_or(self.header("location"));
        assert!(!to.is_empty(), "{}: {}", self.status, self.body);
        to.to_string()
    }
}

/// A browser that reaches paapeOS and the applications through the proxy.
struct Browser<'a> {
    lab: &'a Lab,
    client: reqwest::Client,
    /// The cookies, by host and name.
    jar: RefCell<BTreeMap<(String, String), String>>,
}

impl<'a> Browser<'a> {
    fn new(lab: &'a Lab) -> Browser<'a> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Browser {
            lab,
            client,
            jar: RefCell::default(),
        }
    }

    /// With the session cookies `cookies` of paapeOS.
    fn holding(self, cookies: &str) -> Browser<'a> {
        for pair in cookies.split("; ") {
            let (name, value) = pair.split_once('=').unwrap();
            let key = ("paapeos".to_string(), name.to_string());
            self.jar.borrow_mut().insert(key, value.to_string());
        }
        self
    }

    fn cookies(&self, host: &str) -> String {
        let jar = self.jar.borrow();
        let of_host = jar.iter().filter(|((at, _), _)| at == host);
        let pairs: Vec<String> = of_host.map(|((_, k), v)| format!("{k}={v}")).collect();
        pairs.join("; ")
    }

    async fn send(&self, host: &str, request: reqwest::RequestBuilder) -> Answer {
        let response = request
            .header(COOKIE, self.cookies(host))
            .send()
            .await
            .unwrap();
        for value in response.headers().get_all(SET_COOKIE) {
            let value = value.to_str().unwrap();
            let (name, content) = value.split(';').next().unwrap().split_once('=').unwrap();
            let key = (host.to_string(), name.to_string());
            if value.contains("Max-Age=0") {
                self.jar.borrow_mut().remove(&key);
            } else {
                self.jar.borrow_mut().insert(key, content.to_string());
            }
        }
        Answer {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.text().await.unwrap(),
        }
    }

    /// Opens `address`: a page of paapeOS, or of an application, about
    /// which the proxy asks first.
    async fn open(&self, address: &str) -> Answer {
        let path = address.strip_prefix(BASE).unwrap_or(address);
        if path.starts_with('/') {
            let url = format!("{}{path}", self.lab.url());
            return self.send("paapeos", self.client.get(url)).await;
        }
        let rest = path.strip_prefix("https://").unwrap();
        let (host, uri) = rest.split_at(rest.find('/').unwrap());
        let question = self.ask(host, uri);
        let question = question
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document");
        self.send(host, question).await
    }

    fn ask(&self, host: &str, uri: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}/forward-auth", self.lab.url()))
            .header("x-forwarded-method", "GET")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-host", host)
            .header("x-forwarded-uri", uri)
            .header("x-forwarded-for", "192.0.2.77")
    }

    /// What a script of a page of `host` is answered.
    async fn script(&self, host: &str, uri: &str) -> Answer {
        let question = self.ask(host, uri).header("sec-fetch-mode", "cors");
        self.send(host, question).await
    }

    /// Follows from `address` until a page is there to read, or the
    /// application is reached: its answer, and where it was.
    async fn arrive(&self, address: &str) -> (Answer, String) {
        let mut at = address.to_string();
        for _ in 0..8 {
            let answer = self.open(&at).await;
            let leads =
                answer.headers.contains_key(LOCATION) || answer.headers.contains_key("refresh");
            if !leads {
                return (answer, at);
            }
            at = answer.next();
        }
        panic!("it goes round: {at}");
    }
}

/// Opens the wiki signed in and then the notes, and sees both close when the
/// session is revoked. `notes` says whether this person is granted them.
async fn opens_both(browser: &Browser<'_>, name: &str, notes: bool) {
    let page = format!("https://{WIKI}/page?x=1");
    let (wiki, at) = browser.arrive(&page).await;
    assert_eq!((wiki.status, at), (200, page), "{}", wiki.body);
    assert_eq!(wiki.header("remote-user"), name);
    let second = format!("https://{NOTES}/today");
    let (opened, at) = browser.arrive(&second).await;
    if notes {
        assert_eq!((opened.status, at), (200, second));
        assert_eq!(opened.header("remote-user"), "", "not asked for");
    } else {
        assert_eq!(opened.status, 403, "{}", opened.body);
        assert!(opened.body.contains("Access denied"), "{}", opened.body);
    }
}

async fn revoke(browser: &Browser<'_>) {
    let cookies = browser.cookies("paapeos");
    let session = cookies
        .split("; ")
        .find_map(|pair| pair.strip_prefix("__Host-paapeos_session="))
        .and_then(|value| value.split('.').next())
        .unwrap();
    let url = format!("{}/api/v1/sessions/{session}", browser.lab.url());
    let done = reqwest::Client::new()
        .delete(url)
        .bearer_auth(support::OPERATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(done.status().as_u16(), 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_sign_in_opens_every_application_and_its_end_closes_them() {
    let mut lab = Lab::start_with("forward-auth", options()).await;

    // The server is set up: an administrator is signed in (ADR 86).
    let ops = Browser::new(&lab).holding(&browser(&lab, support::OPERATOR_TOKEN).await);

    // ---- With a token, from the application's own address.
    let eva = Browser::new(&lab);
    let page = format!("https://{WIKI}/page?x=1");
    let (form, at) = eva.arrive(&page).await;
    assert_eq!(form.status, 200, "{}", lab.server_log());
    assert!(at.starts_with("/login?next="), "{at}");
    assert!(
        form.body.contains("<h1>Continue to Wiki</h1>"),
        "{}",
        form.body
    );
    let next = hidden(&form.body, "next").unwrap();
    let url = format!("{}/login", lab.url());
    let fields = [("token", support::VIEWER_TOKEN), ("next", next.as_str())];
    let signed = eva
        .send("paapeos", eva.client.post(url).form(&fields))
        .await;
    assert_eq!(signed.status, 303, "{}", signed.body);
    let (wiki, at) = eva.arrive(&signed.next()).await;
    assert_eq!((wiki.status, at), (200, page));
    opens_both(&eva, "viewer", true).await;

    // ---- By an invitation: a member, granted the wiki by its rule.
    let ana = Browser::new(&lab).holding(&browser_of(&lab, "ana").await);
    opens_both(&ana, "ana", false).await;

    // ---- Signed in already.
    opens_both(&ops, "operator", true).await;

    // ---- What the application answers for by itself, and who is not there.
    let nobody = Browser::new(&lab);
    assert_eq!(nobody.script(WIKI, "/api/x").await.status, 200);
    let refused = nobody.script(WIKI, "/x").await;
    assert_eq!(refused.status, 401);
    assert!(
        refused.body.contains("sign_in_required"),
        "{}",
        refused.body
    );

    // ---- Revoked: closed at the next request, and only theirs.
    revoke(&eva).await;
    assert_eq!(eva.script(WIKI, "/x").await.status, 401);
    assert_eq!(eva.script(NOTES, "/x").await.status, 401);
    let (again, _) = eva.arrive(&format!("https://{WIKI}/")).await;
    assert!(again.body.contains("Continue to Wiki"), "{}", again.body);
    assert_eq!(ana.script(WIKI, "/x").await.status, 200);

    let entries = lab.audit().await;
    let entries: Vec<_> = entries
        .iter()
        .filter(|event| event.action == "forward_auth_enter")
        .map(|event| (event.actor.as_str(), event.target.as_str()))
        .collect();
    assert_eq!(entries.len(), 5, "{entries:?}");
    assert!(entries.contains(&("ana", "Wiki (wiki.home.example.org) from 192.0.2.77")));

    // ---- A restart keeps who was in.
    let (kept, gone) = (ana.cookies(WIKI), eva.cookies(WIKI));
    drop((eva, ana, ops, nobody));
    lab.restart().await;
    for (cookies, status) in [(kept, 200), (gone, 401)] {
        let browser = Browser::new(&lab);
        let question = browser.ask(WIKI, "/x").header(COOKIE, cookies);
        assert_eq!(question.send().await.unwrap().status().as_u16(), status);
    }
}

/// The file gives the notes to ana alone, and the proxy asks about them. Ana
/// was made in Settings, so the notes are nobody's: that closes the
/// application to everybody and does not stop the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_application_whose_service_is_nobodys_is_closed_and_the_server_starts() {
    let mut lab = Lab::start_with("forward-nobody", options()).await;
    lab.configure(|text| text.replace("[people.ana]\nrole = \"member\"\ndisplay = \"Ana\"\n", ""));
    lab.restart().await;
    let version = support::house::version(&lab).await;
    let ana = serde_json::json!({ "name": "ana", "role": "member", "version": version });
    let (status, added) = support::house::act(&lab, "people_add", ana).await;
    assert_eq!(status, 200, "{added}");
    let folder = lab.dir.path().join("notes");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = support::toml_string(&folder.display().to_string());
    lab.configure(|text| {
        let web = "adapter = \"web\"\nurl = \"http://127.0.0.1:1\"\n";
        assert!(text.contains(web), "{text}");
        let files = format!(
            "adapter = \"folder\"\n[services.options]\npath = {folder}\nreaders = [\"ana\"]\n"
        );
        text.replace(web, &files)
    });
    lab.restart().await;
    for cookies in [
        browser(&lab, support::OPERATOR_TOKEN).await,
        browser(&lab, support::VIEWER_TOKEN).await,
        browser_of(&lab, "ana").await,
    ] {
        let person = Browser::new(&lab).holding(&cookies);
        let (notes, _) = person.arrive(&format!("https://{NOTES}/today")).await;
        assert_eq!(notes.status, 403, "{}", notes.body);
        let (wiki, _) = person.arrive(&format!("https://{WIKI}/")).await;
        assert_eq!(wiki.status, 200, "{}", wiki.body);
    }
}
