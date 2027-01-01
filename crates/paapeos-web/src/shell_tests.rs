//! The visual shell over HTTP: off by default, each person's preferences
//! read strictly and kept apart, a browser session's writes guarded by its
//! CSRF token, and the theme served as variables only.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::shell::Shell;
use paapeos_app::Providers;
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const MEMBER: &str = "paapeos_member-token-0123456789abcdef";

pub(crate) fn shell_lab(on: bool, open: bool) -> Router {
    shell_lab_with(on, open, paapeos_core::sections::SectionCatalog::default())
}

pub(crate) fn shell_lab_with(
    on: bool,
    open: bool,
    sections: paapeos_core::sections::SectionCatalog,
) -> Router {
    shell_lab_full(on, open, sections, Vec::new())
}

pub(crate) fn shell_lab_full(
    on: bool,
    open: bool,
    sections: paapeos_core::sections::SectionCatalog,
    services: Vec<paapeos_core::service::ServiceInfo>,
) -> Router {
    shell_lab_on(
        on,
        open,
        sections,
        services,
        Arc::new(MemoryStore::default()),
        |service| service,
    )
}

/// A lab on `store`, with more given to its service by `more`.
pub(crate) fn shell_lab_on(
    on: bool,
    open: bool,
    sections: paapeos_core::sections::SectionCatalog,
    services: Vec<paapeos_core::service::ServiceInfo>,
    store: Arc<MemoryStore>,
    more: impl FnOnce(Service) -> Service,
) -> Router {
    let raw = if open {
        "mode = \"open\"\n".to_string()
    } else {
        format!(
            "mode = \"token\"\n\
             [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
             [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\
             [[tokens]]\nname = \"kid\"\nrole = \"member\"\nsha256 = \"{}\"\n",
            auth::hash_token(OPERATOR),
            auth::hash_token(VIEWER),
            auth::hash_token(MEMBER)
        )
    };
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_shell(Arc::new(Shell::new(store.clone())))
        .with_services(services);
    router(AppState {
        service: Arc::new(more(service)),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings {
            shell: on,
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections,
        version: "test",
    })
}

pub(crate) struct Answer {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
}

impl Answer {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

pub(crate) async fn call(
    router: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Answer {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[tokio::test]
async fn the_shell_is_off_by_default() {
    let lab = shell_lab(false, false);
    let auth = bearer(OPERATOR);
    for (method, path) in [
        ("GET", "/api/v1/shell/prefs"),
        ("GET", "/api/v1/shell/themes"),
        ("GET", "/shell/theme.css"),
        ("GET", "/shell/figure?module=infra"),
    ] {
        let answer = call(&lab, method, path, &[("authorization", &auth)], "").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
    }
    // The logos the classic pages share with the shell are served too.
    let logo = call(&lab, "GET", "/shell/logos/plex.svg", &[], "").await;
    assert_eq!(logo.status, StatusCode::OK);
    let answer = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &auth)],
        "{}",
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}

/// The menu in words, as the API served it: each group by its id, with the
/// keys of its places and `-` before one that is off.
fn menu_said(answer: &serde_json::Value) -> Vec<String> {
    let groups = answer["groups"].as_array().cloned().unwrap_or_default();
    let line = |group: &serde_json::Value| {
        let places = group["places"].as_array().cloned().unwrap_or_default();
        let keys: Vec<String> = places
            .iter()
            .map(|place| {
                let off = if place["on"] == true { "" } else { "-" };
                format!("{off}{}", place["key"].as_str().unwrap_or_default())
            })
            .collect();
        format!(
            "{}: {}",
            group["id"].as_str().unwrap_or_default(),
            keys.join(" ")
        )
    };
    groups.iter().map(line).collect()
}

/// Every front end asks one place for the menu, and is answered what the
/// person arranged: their order, the group they moved a place to, and what
/// they turned off, which is told as off and never left out in silence.
#[tokio::test]
async fn the_menu_is_served_as_each_person_arranged_it() {
    let lab = shell_lab(true, false);
    let (operator, viewer) = (bearer(OPERATOR), bearer(VIEWER));
    let menu = |who: String| {
        let lab = lab.clone();
        async move {
            let headers = [("authorization", who.as_str()), ("accept-language", "pt")];
            call(&lab, "GET", "/api/v1/menu", &headers, "").await
        }
    };
    let first = menu(operator.clone()).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let said = menu_said(&first.json());
    assert_eq!(said[0], "media: m:media", "{said:?}");
    assert!(
        said.contains(&"work: m:code m:agents m:ml m:pool".to_string()),
        "{said:?}"
    );
    assert_eq!(said[said.len() - 1], "system: sys:settings", "{said:?}");
    // Named in the reader's language, and each place says what it stands for.
    let json = first.json();
    assert_eq!(json["groups"][0]["name"], "Mídia");
    assert_eq!(
        json["groups"][0]["places"][0]["stands_for"],
        json!(["media"])
    );
    let network = json["groups"].as_array().unwrap().iter();
    let network = network
        .clone()
        .find(|group| group["id"] == "network")
        .unwrap();
    assert_eq!(network["places"][0]["key"], "sys:network");
    assert_eq!(
        network["places"][0]["stands_for"],
        json!(["infra", "network", "networking", "monitoring"])
    );
    let sent = json!({ "arrangement": { "menu": {
        "groups": ["work"], "places": { "m:vault": "work" },
        "order": { "work": ["m:pool"] }, "off": ["m:ml", "sys:network"]
    } } });
    let kept = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &operator)],
        &sent.to_string(),
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let said = menu_said(&menu(operator.clone()).await.json());
    assert_eq!(
        said[0], "work: m:pool m:code m:vault m:agents -m:ml",
        "{said:?}"
    );
    assert_eq!(said[1], "media: m:media", "{said:?}");
    assert!(
        said.contains(&"network: -sys:network m:security".to_string()),
        "{said:?}"
    );
    // Somebody else has the order of the system.
    let theirs = menu_said(&menu(viewer).await.json());
    assert_eq!(theirs, menu_said(&first.json()));
    // Nobody turns the settings off.
    let wrong = json!({ "arrangement": { "menu": { "off": ["sys:settings"] } } });
    let refused = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &operator)],
        &wrong.to_string(),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.body
    );
}

/// The menu of the classic pages is the shell's menu: the same groups, the
/// person's order and off places, the shell's icons, and the account apart
/// from the folded groups and always in reach.
#[tokio::test]
async fn the_classic_pages_have_the_groups_and_order_of_the_shell_menu() {
    let lab = shell_lab(true, false);
    let auth = bearer(OPERATOR);
    // A browser, whose session is what signing out ends.
    let (_, cookie) = signs_in(&lab, OPERATOR).await;
    let page = |cookie: String| {
        let lab = lab.clone();
        async move {
            let headers = [("cookie", cookie.as_str()), ("accept-language", "pt")];
            call(&lab, "GET", "/overview", &headers, "").await
        }
    };
    let groups = |body: &str| -> Vec<String> {
        let start = body.find("<nav class=\"rail\"").expect("the rail");
        let rail = &body[start..];
        let rail = &rail[..rail.find("</nav>").expect("the end of the rail")];
        assert!(rail.contains("class=\"rail-foot\""));
        assert!(rail.contains("action=\"/logout\""));
        // The places have the icons of the shell. The account under them has
        // the small signs of its buttons.
        let places = &rail[..rail.find("class=\"rail-foot\"").unwrap()];
        assert!(places.contains("class=\"ic sys g-"));
        assert!(!places.contains("class=\"icon\""));
        rail.split("<details class=\"nav-group\"")
            .skip(1)
            .map(|chunk| {
                let name = chunk
                    .split("<summary>")
                    .nth(1)
                    .expect("a summary")
                    .split("</summary>")
                    .next()
                    .expect("its name");
                name.to_string()
            })
            .collect()
    };
    let first = page(cookie.clone()).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(
        groups(&first.body),
        [
            "Mídia",
            "Arquivos",
            "Trabalho",
            "Rede e segurança",
            "Sistema"
        ],
        "{}",
        first.body
    );
    let sent = json!({ "arrangement": { "menu": {
        "groups": ["system", "work"], "off": ["m:ml"],
    } } });
    let kept = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &auth)],
        &sent.to_string(),
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let second = page(cookie).await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    assert_eq!(
        groups(&second.body),
        [
            "Sistema",
            "Trabalho",
            "Mídia",
            "Arquivos",
            "Rede e segurança"
        ],
        "{}",
        second.body
    );
    let at = second.body.find(">Trabalho</summary>").unwrap();
    let start = second.body[..at]
        .rfind("<details class=\"nav-group\"")
        .unwrap();
    let work = &second.body[start..];
    let work = &work[..work.find("</details>").unwrap()];
    assert!(
        work.contains("Código") && work.contains("Agentes"),
        "{work}"
    );
    assert!(!work.contains("Modelos"), "{work}");
}

#[tokio::test]
async fn each_person_keeps_their_own_preferences() {
    let lab = shell_lab(true, false);
    let (operator, viewer) = (bearer(OPERATOR), bearer(VIEWER));
    let mine = call(
        &lab,
        "GET",
        "/api/v1/shell/prefs",
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(mine.status, StatusCode::OK);
    assert_eq!(mine.json()["theme"], "default");
    assert_eq!(mine.json()["server_theme"], "cyberpunk");
    let sent = json!({
        "theme": "cyberpunk",
        "unknown": "<script>",
        "arrangement": { "dock": ["m:media"], "groups": [{ "id": "own:1", "name": " Mine " }] }
    });
    let kept = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &operator)],
        &sent.to_string(),
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert!(kept.json().get("unknown").is_none());
    assert_eq!(kept.json()["arrangement"]["groups"][0]["name"], "Mine");
    let again = call(
        &lab,
        "GET",
        "/api/v1/shell/prefs",
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(again.json()["theme"], "cyberpunk");
    // Someone else has their own.
    let theirs = call(
        &lab,
        "GET",
        "/api/v1/shell/prefs",
        &[("authorization", &viewer)],
        "",
    )
    .await;
    assert_eq!(theirs.json()["theme"], "default");
    // A viewer arranges their own screen too: it changes nothing of the lab.
    let theirs = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &viewer)],
        r#"{"theme":"dark"}"#,
    )
    .await;
    assert_eq!(theirs.status, StatusCode::OK);
    // The theme is served as variables.
    let css = call(
        &lab,
        "GET",
        "/shell/theme.css",
        &[("authorization", &operator)],
        "",
    )
    .await;
    assert_eq!(css.status, StatusCode::OK);
    assert!(css.body.contains("--acc:#ff2f92;"), "{}", css.body);
    assert!(css.body.contains("/shell/wallpapers/night-city.webp"));
    assert!(!css.body.contains('<'));
}

#[tokio::test]
async fn wrong_preferences_are_refused_whole_and_nothing_changes() {
    let lab = shell_lab(true, false);
    let auth = bearer(OPERATOR);
    for (body, code) in [
        (
            r#"{"themes":[{"id":"t1","doc":{"format":"paapeos.theme","version":1,"name":"x","base":"dark","colors":{"text":"url(x)"}}}]}"#,
            "colour",
        ),
        (r#"{"arrangement":{"dock":["a:1","a:1"]}}"#, "prefs"),
        (r#"{"theme":"t7"}"#, "prefs"),
        ("not json", "prefs"),
    ] {
        let answer = call(
            &lab,
            "PUT",
            "/api/v1/shell/prefs",
            &[("authorization", &auth)],
            body,
        )
        .await;
        assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(answer.json()["code"], code, "{body}");
    }
    let answer = call(
        &lab,
        "GET",
        "/api/v1/shell/prefs",
        &[("authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(answer.json()["theme"], "default");
}

#[tokio::test]
async fn only_a_person_with_a_bearer_credential_is_marked_as_needing_no_token() {
    const MARK: &str = "<meta name=\"paapeos-bearer\" content=\"true\">";
    const CLIENT_LINKS: [&str; 2] = ["/shell/client/sign-out", "/shell/client/server"];
    let lab = shell_lab(true, false);
    for token in [OPERATOR, VIEWER, MEMBER] {
        let page = call(
            &lab,
            "GET",
            "/shell",
            &[("authorization", &bearer(token))],
            "",
        )
        .await;
        assert!(page.body.contains(MARK), "{}", page.body);
        // In the control centre or the menu, and under About, for the client
        // to answer.
        for path in CLIENT_LINKS {
            let link = format!("href=\"{path}\"");
            assert_eq!(page.body.matches(&link).count(), 2, "{link}");
            let served = call(&lab, "GET", path, &[("authorization", &bearer(token))], "").await;
            assert_eq!(served.status, StatusCode::NOT_FOUND, "{path}");
        }
        assert!(!page.body.contains(token));
        assert!(!page.body.contains("name=\"csrf-token\""));
    }
    let signed = call(
        &lab,
        "POST",
        "/login",
        &[("content-type", "application/x-www-form-urlencoded")],
        &format!("token={OPERATOR}&next=%2F"),
    )
    .await;
    let cookie = signed
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(auth::SESSION_COOKIE))
        .and_then(|v| v.split(';').next())
        .unwrap()
        .to_string();
    let page = call(&lab, "GET", "/shell", &[("cookie", &cookie)], "").await;
    assert!(page.body.contains("name=\"csrf-token\""), "{}", page.body);
    assert!(!page.body.contains("paapeos-bearer"));
    assert!(!page.body.contains("/shell/client/"));
    // The session's own command still needs its token.
    let refused = call(
        &lab,
        "POST",
        "/api/v1/commands",
        &[("cookie", &cookie), ("content-type", "application/json")],
        "{}",
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

    let nobody = shell_lab(true, true);
    let page = call(&nobody, "GET", "/shell", &[], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.body.contains("paapeos-bearer"));
}

fn csrf_in(page: &str) -> String {
    let marker = "name=\"csrf\" value=\"";
    let start = page.find(marker).expect("a form with a CSRF token") + marker.len();
    page[start..start + 64].to_string()
}

#[tokio::test]
async fn a_browser_session_must_send_its_csrf_token_to_keep_preferences() {
    let lab = shell_lab(true, false);
    let signed = call(
        &lab,
        "POST",
        "/login",
        &[("content-type", "application/x-www-form-urlencoded")],
        &format!("token={OPERATOR}&next=%2F"),
    )
    .await;
    assert_eq!(signed.status, StatusCode::SEE_OTHER);
    let cookie = signed
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(auth::SESSION_COOKIE))
        .and_then(|v| v.split(';').next())
        .unwrap()
        .to_string();
    let page = call(&lab, "GET", "/sessions", &[("cookie", &cookie)], "").await;
    let csrf = csrf_in(&page.body);
    let body = r#"{"theme":"dark"}"#;
    // Without the token, or with a wrong one: refused, nothing kept.
    for headers in [
        vec![("cookie", cookie.as_str())],
        vec![
            ("cookie", cookie.as_str()),
            ("x-csrf-token", "0".repeat(64).leak()),
        ],
    ] {
        let answer = call(&lab, "PUT", "/api/v1/shell/prefs", &headers, body).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN);
    }
    let kept = call(
        &lab,
        "GET",
        "/api/v1/shell/prefs",
        &[("cookie", &cookie)],
        "",
    )
    .await;
    assert_eq!(kept.json()["theme"], "default");
    let answer = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        body,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
}

#[tokio::test]
async fn nobody_keeps_preferences_in_open_mode_but_sees_the_default_theme() {
    let lab = shell_lab(true, true);
    let answer = call(&lab, "GET", "/api/v1/shell/prefs", &[], "").await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    let answer = call(&lab, "PUT", "/api/v1/shell/prefs", &[], "{}").await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    // The approved look by day and by night, on every page.
    for path in ["/shell/theme.css", "/theme.css"] {
        let css = call(&lab, "GET", path, &[], "").await;
        assert_eq!(css.status, StatusCode::OK, "{path}");
        assert!(css.body.contains("--bg:#08070f;"), "{path}: {}", css.body);
        assert!(css.body.contains("#ff2f92"), "{path}");
        assert!(!css.body.contains("prefers-color-scheme"), "{path}");
    }
}

/// A lab whose server's theme is `theme`.
fn shell_lab_in(theme: &str) -> Router {
    let interface = paapeos_core::settings::Interface {
        theme: Some(theme.to_string()),
        ..Default::default()
    };
    shell_lab_on(
        true,
        false,
        paapeos_core::sections::SectionCatalog::default(),
        Vec::new(),
        Arc::new(MemoryStore::default()),
        |service| service.with_interface(interface),
    )
}

#[tokio::test]
async fn the_theme_of_the_server_reaches_every_page() {
    let ground = |id: &str| {
        paapeos_core::shell::theme::builtin(id)
            .unwrap()
            .colors
            .get(paapeos_core::shell::theme::Role::Background)
            .to_string()
    };
    for theme in ["cyberpunk", "tokyo-night", "light"] {
        let lab = shell_lab_in(theme);
        let auth = bearer(VIEWER);
        let headers: [&[(&str, &str)]; 2] = [&[], &[("authorization", &auth)]];
        for headers in headers {
            for path in ["/shell/theme.css", "/theme.css"] {
                if headers.is_empty() && path == "/shell/theme.css" {
                    continue;
                }
                let css = call(&lab, "GET", path, headers, "").await;
                let wanted = format!("--bg:{};", ground(theme));
                assert!(css.body.contains(&wanted), "{theme} {path}: {}", css.body);
            }
        }
        // What a page says before its stylesheet arrives, and an installed
        // home before its page does.
        let mark = format!("name=\"theme-color\" content=\"{}\"", ground(theme));
        for path in ["/login", "/offline", "/sessions", "/shell", "/nowhere"] {
            // Whoever is in is sent home from there.
            let whom = if path == "/login" { 0 } else { 1 };
            let page = call(&lab, "GET", path, headers[whom], "").await;
            assert!(page.body.contains(&mark), "{theme} {path}: {}", page.body);
            assert!(!page.body.contains("prefers-color-scheme"), "{path}");
        }
        let manifest = call(&lab, "GET", "/manifest.webmanifest", &[], "").await;
        assert_eq!(manifest.json()["background_color"], ground(theme));
        assert_eq!(manifest.json()["theme_color"], ground(theme));
    }
    // `auto` is still there for whoever sets it.
    let lab = shell_lab_in("auto");
    let css = call(&lab, "GET", "/theme.css", &[], "").await;
    assert!(css.body.contains("@media (prefers-color-scheme: dark)"));
    let login = call(&lab, "GET", "/login", &[], "").await;
    assert!(login.body.contains("content=\"light dark\""));
}

#[tokio::test]
async fn before_the_sign_in_a_page_says_nothing_of_who_uses_the_device() {
    let lab = shell_lab(true, false);
    let (_, cookie) = signs_in(&lab, VIEWER).await;
    let page = call(&lab, "GET", "/sessions", &[("cookie", &cookie)], "").await;
    let csrf = csrf_in(&page.body);
    let kept = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        r#"{"theme":"light"}"#,
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let mine = call(&lab, "GET", "/theme.css", &[("cookie", &cookie)], "").await;
    assert!(mine.body.contains("--bg:#f3f5f5;"), "{}", mine.body);
    assert_eq!(mine.headers["cache-control"], "private, no-cache");
    let etag = mine.headers["etag"].to_str().unwrap().to_string();
    let again = [("cookie", cookie.as_str()), ("if-none-match", &etag)];
    let again = call(&lab, "GET", "/theme.css", &again, "").await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    // Signed out, the browser asks again with what it kept and is given the
    // server's, on the page and in its stylesheet.
    let out = call(
        &lab,
        "POST",
        "/logout",
        &[
            ("cookie", &cookie),
            ("content-type", "application/x-www-form-urlencoded"),
        ],
        &format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(out.status, StatusCode::SEE_OTHER);
    let ended = [("cookie", cookie.as_str()), ("if-none-match", &etag)];
    let theirs = call(&lab, "GET", "/theme.css", &ended, "").await;
    assert_eq!(theirs.status, StatusCode::OK);
    assert!(theirs.body.contains("--bg:#08070f;"), "{}", theirs.body);
    let login = call(&lab, "GET", "/login", &[("cookie", &cookie)], "").await;
    assert!(login.body.contains("content=\"#08070f\""), "{}", login.body);
}

#[tokio::test]
async fn light_or_dark_asked_on_a_classic_page_wins_there() {
    let lab = shell_lab(true, false);
    let auth = bearer(VIEWER);
    let page = call(
        &lab,
        "GET",
        "/sessions",
        &[("authorization", &auth), ("cookie", "paapeos_theme=light")],
        "",
    )
    .await;
    assert!(page.body.contains("href=\"/theme.css?base=light\""));
    assert!(page.body.contains("content=\"#f3f5f5\""));
    let css = call(&lab, "GET", "/theme.css?base=light", &[], "").await;
    assert!(css.body.contains("--bg:#f3f5f5;"), "{}", css.body);
    // Any other word is nobody's theme.
    let css = call(&lab, "GET", "/theme.css?base=pink", &[], "").await;
    assert!(css.body.contains("--bg:#08070f;"));
}

#[tokio::test]
async fn a_page_drawn_for_nobody_never_tells_the_theme_of_who_asked() {
    let lab = shell_lab(true, false);
    let auth = bearer(VIEWER);
    let signed_in: [(&str, &str); 2] = [
        ("authorization", &auth),
        ("content-type", "application/json"),
    ];
    let kept = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &signed_in,
        r#"{"theme":"light"}"#,
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let mine = call(&lab, "GET", "/sessions", &signed_in, "").await;
    assert!(mine.body.contains("content=\"#f3f5f5\""), "{}", mine.body);
    // The device keeps this one, and shows it to whoever holds it.
    let kept = call(&lab, "GET", "/offline", &signed_in, "").await;
    assert!(kept.body.contains("content=\"#08070f\""), "{}", kept.body);
}

#[tokio::test]
async fn an_address_that_leads_nowhere_names_no_section_to_a_stranger() {
    let lab = shell_lab(true, false);
    let auth = bearer(VIEWER);
    let known = call(&lab, "GET", "/nowhere", &[("authorization", &auth)], "").await;
    assert_eq!(known.status, StatusCode::NOT_FOUND);
    assert!(
        known.body.contains("href=\"/infra/topology\""),
        "{}",
        known.body
    );
    let stranger = call(&lab, "GET", "/nowhere", &[], "").await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    assert!(!stranger.body.contains("href=\"/infra"));
    assert!(stranger.body.contains("href=\"/login\""));
    assert!(stranger.body.contains("href=\"/theme.css\""));
}

/// The colours written in the stylesheet, for a page drawn without the
/// theme's, are those of the default theme.
#[test]
fn the_stylesheets_own_colours_are_the_default_themes() {
    let css = include_str!("../assets/app.css").replace("\r\n", "\n");
    let theme = paapeos_core::shell::theme::builtin(paapeos_core::settings::DEFAULT_THEME);
    let wanted: String = theme
        .unwrap()
        .page_variables()
        .into_iter()
        .map(|(name, value)| format!("  {name}: {value};\n"))
        .collect();
    assert!(css.contains(&wanted), "write in app.css:\n{wanted}");
}

/// The same for the pages before the sign-in, which use some of them.
#[test]
fn the_gates_own_colours_are_the_default_themes() {
    let css = include_str!("../assets/gate.css");
    let theme = paapeos_core::shell::theme::builtin(paapeos_core::settings::DEFAULT_THEME);
    let wanted: std::collections::BTreeMap<_, _> =
        theme.unwrap().page_variables().into_iter().collect();
    let root = css.split(":root {").nth(1).unwrap();
    let mut compared = 0;
    for written in root.split('}').next().unwrap().split(';') {
        let Some((name, value)) = written.trim().split_once(": ") else {
            continue;
        };
        if let Some(wanted) = wanted.get(name) {
            assert_eq!(value, wanted, "{name} in gate.css");
            compared += 1;
        }
    }
    assert!(compared > 15, "{compared}");
    // What it uses it sets, but for the place of a picture that is no city.
    for used in css.split("var(").skip(1) {
        let name = used.split([',', ')']).next().unwrap();
        assert!(
            css.contains(&format!("{name}: ")) || name == "--wallpaper-place",
            "{name} is set nowhere"
        );
    }
}

#[test]
fn the_scripts_show_server_moments_in_the_readers_zone() {
    for script in [
        include_str!("../assets/pwa.js"),
        include_str!("../assets/shell/shell.js"),
    ] {
        assert!(script.contains("Intl.DateTimeFormat"));
        assert!(script.contains("Intl.RelativeTimeFormat"));
        assert!(script.contains(r"(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}) UTC\b"));
    }
}

/// A lab whose people have a notification centre.
async fn shell_lab_with_centre() -> Router {
    use paapeos_app::events::{Bus, Notifier};
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(paapeos_core::ports::ManualClock::new(1_000_000));
    let bus = Arc::new(Bus::new(store.clone(), clock, 1000, 8).await.unwrap());
    let notifier = Arc::new(Notifier::new(bus, store.clone(), Some(store.clone())));
    shell_lab_on(
        true,
        false,
        paapeos_core::sections::SectionCatalog::default(),
        Vec::new(),
        store,
        |service| service.with_notifier(notifier),
    )
}

#[tokio::test]
async fn the_bell_and_the_servers_settings_are_drawn_only_for_who_has_them() {
    // Open mode: nobody signed in has a notification centre nor may read
    // the server's settings, so neither is drawn, and nothing the page
    // asks for answers 401 or 403.
    let open = shell_lab(true, true);
    let page = call(&open, "GET", "/shell", &[], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.body.contains("id=\"b-bell\""));
    assert!(!page.body.contains("data-place="));
    assert!(page.body.contains("\"centre\":false"));
    // Signed in, without events: no centre either.
    let lab = shell_lab(true, false);
    let auth = bearer(OPERATOR);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    assert!(!page.body.contains("id=\"b-bell\""));
    // Signed in, with events: the bell is there for whoever may read
    // the notifications, and its route answers.
    let lab = shell_lab_with_centre().await;
    for token in [OPERATOR, VIEWER] {
        let auth = bearer(token);
        let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
        assert!(page.body.contains("id=\"b-bell\""), "{token}");
        assert!(page.body.contains("\"centre\":true"));
        for path in [
            "/api/v1/notifications?unread=true&limit=1",
            "/api/v1/overview",
            "/api/v1/events?limit=20",
        ] {
            let answer = call(&lab, "GET", path, &[("authorization", &auth)], "").await;
            assert_eq!(
                answer.status,
                StatusCode::OK,
                "{token} {path}: {}",
                answer.body
            );
        }
    }
    // Members see their notices but cannot read lab health or events.
    let auth = bearer(MEMBER);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    assert!(page.body.contains("id=\"b-bell\""));
    assert!(page.body.contains("\"lab\":false"));
    for path in [
        "/api/v1/notifications",
        "/api/v1/overview",
        "/api/v1/events",
    ] {
        let answer = call(&lab, "GET", path, &[("authorization", &auth)], "").await;
        let expected = if path.ends_with("notifications") {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(answer.status, expected, "{path}");
    }
    let whoami = call(
        &lab,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(whoami.status, StatusCode::OK);
}

#[tokio::test]
async fn a_theme_is_checked_with_its_accent_and_fixed_on_request() {
    let lab = shell_lab(true, false);
    let auth = bearer(VIEWER);
    let mut doc = paapeos_core::shell::theme::builtin("light")
        .unwrap()
        .to_value();
    let answer = call(
        &lab,
        "POST",
        "/api/v1/shell/themes/check",
        &[("authorization", &auth)],
        &json!({ "theme": doc, "accent": "#6a4de0" }).to_string(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    let body = answer.json();
    assert_eq!(body["theme"]["colors"]["accent"], "#6a4de0");
    assert_eq!(body["variables"]["--acc"], "#6a4de0");
    assert_eq!(body["passes"], true);
    doc["colors"]["text_secondary"] = json!("#eeeeee");
    let unreadable = call(
        &lab,
        "POST",
        "/api/v1/shell/themes/check",
        &[("authorization", &auth)],
        &json!({ "theme": doc }).to_string(),
    )
    .await;
    assert_eq!(unreadable.json()["passes"], false);
    let fixed = call(
        &lab,
        "POST",
        "/api/v1/shell/themes/check",
        &[("authorization", &auth)],
        &json!({ "theme": doc, "fix": true }).to_string(),
    )
    .await;
    assert_eq!(fixed.json()["passes"], true);
    let wrong = call(
        &lab,
        "POST",
        "/api/v1/shell/themes/check",
        &[("authorization", &auth)],
        &json!({ "theme": doc, "accent": "red" }).to_string(),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(wrong.json()["field"], "accent");
}

#[tokio::test]
async fn only_known_wallpapers_are_served() {
    let lab = shell_lab(true, true);
    let city = call(&lab, "GET", "/shell/wallpapers/night-city.png", &[], "").await;
    assert_eq!(city.status, StatusCode::OK);
    assert_eq!(city.headers[header::CONTENT_TYPE], "image/png");
    let answer = call(&lab, "GET", "/shell/wallpapers/horizon-dark.svg", &[], "").await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.headers[header::CONTENT_TYPE], "image/svg+xml");
    assert!(answer.body.starts_with("<svg"));
    for wrong in ["horizon.svg", "x-dark.svg", "..%2Fcity-dark.svg"] {
        let answer = call(&lab, "GET", &format!("/shell/wallpapers/{wrong}"), &[], "").await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{wrong}");
    }
}

fn declared(raw: &str) -> paapeos_core::sections::SectionCatalog {
    let sections: Vec<paapeos_core::sections::SectionDeclaration> = raw
        .split("\n\n")
        .map(|one| toml::from_str(one).unwrap())
        .collect();
    paapeos_core::sections::SectionCatalog::new(sections).unwrap()
}

#[tokio::test]
async fn the_page_draws_every_section_with_no_code_change() {
    let lab = shell_lab_with(
        true,
        false,
        declared(
            "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n\n\
             id = \"study\"\nicon = \"school\"\norder = 95\nnames = { en = \"Study\", es = \"Estudio\", pt = \"Estudo\" }\n\n\
             id = \"garden\"\nicon = \"plant\"\norder = 96\nnames = { en = \"Garden\", es = \"Jardín\", pt = \"Jardim\" }",
        ),
    );
    let auth = bearer(OPERATOR);
    let page = call(
        &lab,
        "GET",
        "/shell",
        &[("authorization", &auth), ("accept-language", "pt")],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    let html = &page.body;
    for section in paapeos_core::sections::builtin() {
        let module = section.module.unwrap();
        let own = matches!(module, Module::Overview | Module::Apps | Module::Services);
        // The parts of the network are one group (ADR 92).
        let part = module != Module::Network
            && paapeos_core::shell::launcher::NetworkTab::of(module).is_some();
        assert_eq!(
            html.contains(&format!("id=\"group-{}\"", section.id.as_str())),
            !own && !part,
            "{}",
            section.id.as_str()
        );
    }
    for id in ["finance", "study", "garden"] {
        assert!(html.contains(&format!("id=\"group-{id}\"")), "{id}");
        // Of every day: in the dock, and on the home of a phone.
        let place = format!("data-key=\"s:{id}\"");
        assert!(html.matches(&place).count() > 2, "{id}");
    }
    // Nobody arranged this home: no group repeats a shelf of the launcher.
    assert!(html.contains("data-home=\"glasses\"") && !html.contains("data-group="));
    // Ready icons for the sections to come; one with an icon nobody drew
    // wears its letter, and no neutral shape that others would share.
    assert!(html.contains("ic sys g-finance") && html.contains("ic sys g-study"));
    assert!(html.contains("ic sys g-app mono m") && html.contains("<b aria-hidden=\"true\">J</b>"));
    assert!(!html.contains("ic sys g-neutral"));
    assert!(html.contains("Finanças"));
    // Nothing of the prototype's example data.
    for example in [
        "Tocando agora",
        "node-1",
        "nas",
        "Seerr",
        "Kavita",
        "Sonarr",
        "Hermes",
    ] {
        assert!(!html.contains(&format!(">{example}<")), "{example}");
    }
}

#[tokio::test]
async fn the_page_holds_no_inline_script_nor_style() {
    let lab = shell_lab(true, false);
    let auth = bearer(OPERATOR);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    let html = &page.body;
    assert!(!html.contains(" style=") && !html.contains("<style"));
    assert!(!html.contains(" onclick") && !html.contains("javascript:"));
    // The only inline script is data, which is never run.
    assert_eq!(html.matches("<script").count(), 5);
    for script in ["shell", "launcher", "lens", "desk"] {
        let wanted = format!("<script src=\"/shell/assets/{script}.js\" defer>");
        assert!(html.contains(&wanted), "{script}");
    }
    assert!(html.contains("<script type=\"application/json\" id=\"shell-data\">"));
    assert!(page.headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .contains("script-src 'self'"));
    // The script and the logos are served by this server.
    for path in [
        "/shell/assets/shell.js",
        "/shell/assets/shell.css",
        "/shell/assets/launcher.js",
        "/shell/assets/launcher.css",
        "/shell/assets/glass.css",
        "/shell/assets/lens.js",
        "/shell/assets/desk.js",
        "/shell/assets/lens-corner-tl.png",
        "/shell/assets/lens-edge-r.png",
        "/shell/assets/city-soft.webp",
        "/shell/assets/files-parts.js",
        "/shell/assets/files.js",
        "/shell/assets/files-do.js",
        "/shell/assets/files-send.js",
        "/shell/assets/files-see.js",
        "/shell/assets/files.css",
        "/shell/assets/files-glyphs.svg",
        "/shell/assets/files-folder.svg",
        "/shell/assets/files-sheet.svg",
        "/shell/assets/pdf.min.mjs",
        "/shell/assets/pdf.worker.min.mjs",
        "/shell/assets/jbig2_nowasm_fallback.js",
        "/shell/assets/openjpeg_nowasm_fallback.js",
        "/shell/assets/city-day-soft.webp",
        "/shell/assets/city-blue-soft.webp",
        "/shell/assets/city-graphite-soft.webp",
        "/shell/wallpapers/night-city.webp",
        "/shell/wallpapers/city-day.webp",
        "/shell/wallpapers/city-blue.webp",
        "/shell/wallpapers/city-graphite.webp",
        crate::shell::GLASSKIT,
        "/shell/logos/plex.svg",
    ] {
        let answer = call(&lab, "GET", path, &[], "").await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
    }
    assert_eq!(
        call(&lab, "GET", "/shell/logos/x.svg", &[], "")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&lab, "GET", "/shell/assets/x.js", &[], "")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn names_from_the_configuration_are_text_never_markup() {
    let lab = shell_lab_with(
        true,
        false,
        declared(
            "id = \"evil\"\nicon = \"xx\"\norder = 35\nnames = { en = \"<img src=x>\", es = \"a\", pt = \"b\" }",
        ),
    );
    let auth = bearer(OPERATOR);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    assert!(!page.body.contains("<img src=x>"));
    assert!(page.body.contains("&lt;img src=x&gt;"));
}

fn info(
    id: &str,
    adapter: &str,
    module: Module,
    runs_on: Option<&str>,
) -> paapeos_core::service::ServiceInfo {
    paapeos_core::service::ServiceInfo {
        place: None,
        id: id.into(),
        name: id.into(),
        adapter: adapter.into(),
        capabilities: Vec::new(),
        modules: vec![module],
        url: Some(format!("https://{id}.example.org")),
        runs_on: runs_on.map(Into::into),
        health_url: None,
        url_is_page: true,
    }
}

#[tokio::test]
async fn services_are_explored_by_function_and_machine_with_only_what_is_known() {
    let lab = shell_lab_full(
        true,
        false,
        paapeos_core::sections::SectionCatalog::default(),
        vec![
            info("plex", "plex", Module::Media, Some("node-a")),
            info("prom", "prometheus", Module::Monitoring, None),
        ],
    );
    let auth = bearer(OPERATOR);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    let html = &page.body;
    assert!(html.contains("<template id=\"services\">"));
    assert!(html.contains("data-filter=\"f:media\"") && html.contains("data-filter=\"f:network\""));
    // Monitoring is a part of the network (ADR 92), and the sheet says which.
    assert!(!html.contains("data-filter=\"f:monitoring\""));
    assert!(html.contains("Network \u{b7} Alerts"));
    assert!(html.contains("data-filter=\"m:node-a\""));
    // One sheet per service: where it runs and where its data shows, when known.
    let plex = &html[html.find("<template id=\"svc-plex\">").unwrap()..];
    let plex = &plex[..plex.find("</template>").unwrap()];
    assert!(plex.contains("node-a") && plex.contains("data-open=\"module:media\""));
    assert!(plex.contains("href=\"https://plex.example.org\""));
    let prom = &html[html.find("<template id=\"svc-prom\">").unwrap()..];
    let prom = &prom[..prom.find("</template>").unwrap()];
    assert!(!prom.contains("Runs on"));
    // Nobody found a machine, and the sheet says that and not a guess.
    assert!(prom.contains("Not known") && prom.contains("prom.example.org"));
    // Nothing is said about what a service needs: the API does not know.
    assert!(!html.contains("Needs") && !html.contains("Used by"));
    // The real logo of a real app; the home's media group holds plex.
    assert!(html.contains("/shell/logos/plex.svg"));
}

#[tokio::test]
async fn the_check_without_a_theme_measures_the_callers_own_and_thumbnails_are_served() {
    let lab = shell_lab(true, false);
    let auth = bearer(OPERATOR);
    call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &auth)],
        r##"{"theme":"cyberpunk","accent":"#6a4de0","themes":[{"id":"t1","doc":{"format":"paapeos.theme","version":1,"name":"Mine","base":"light"}}]}"##,
    )
    .await;
    let mine = call(
        &lab,
        "POST",
        "/api/v1/shell/themes/check",
        &[("authorization", &auth)],
        "{}",
    )
    .await;
    assert_eq!(mine.status, StatusCode::OK);
    assert_eq!(mine.json()["theme"]["name"], "Cyberpunk");
    assert_eq!(mine.json()["theme"]["colors"]["accent"], "#6a4de0");
    let css = call(
        &lab,
        "GET",
        "/shell/theme.css",
        &[("authorization", &auth)],
        "",
    )
    .await;
    for id in ["light", "cyberpunk", "tokyo-night", "t1"] {
        assert!(css.body.contains(&format!(".th-{id}{{")), "{id}");
    }
    // Settings is drawn by the server, with every theme to choose from.
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    assert!(page.body.contains("<template id=\"settings\">"));
    assert!(page.body.contains("data-theme=\"t1\"") && page.body.contains(">Mine<"));
}

#[tokio::test]
async fn a_member_sees_only_their_audience_and_keeps_their_own_screen() {
    let lab = shell_lab_full(
        true,
        false,
        declared(
            "id = \"family\"\nicon = \"games\"\norder = 35\naudience = \"member\"\nnames = { en = \"Family\", es = \"Familia\", pt = \"Família\" }\n\n\
             id = \"books\"\nicon = \"library\"\norder = 36\nnames = { en = \"Books\", es = \"Libros\", pt = \"Livros\" }",
        ),
        vec![info("plex", "plex", Module::Media, Some("node-a"))],
    );
    let member = bearer(MEMBER);
    let page = call(&lab, "GET", "/shell", &[("authorization", &member)], "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let html = &page.body;
    assert!(html.contains("id=\"group-family\""));
    for hidden in [
        "id=\"group-books\"",
        "id=\"group-media\"",
        "id=\"group-network\"",
        "sys:network",
        "sys:topology",
        "plex",
        "node-a",
        "sys:services",
    ] {
        assert!(!html.contains(hidden), "{hidden}");
    }
    // Their own arrangement is theirs to keep.
    let kept = call(
        &lab,
        "PUT",
        "/api/v1/shell/prefs",
        &[("authorization", &member)],
        r#"{"theme":"dark"}"#,
    )
    .await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    // A viewer sees the lab, and the member's section is theirs too.
    let viewer = call(
        &lab,
        "GET",
        "/shell",
        &[("authorization", &bearer(VIEWER))],
        "",
    )
    .await;
    assert!(viewer.body.contains("id=\"group-books\"") && viewer.body.contains("plex"));
    for visible in [
        "id=\"group-network\"",
        "data-open=\"module:infra\"",
        "data-open=\"module:networking\"",
        "data-open=\"network:map\"",
    ] {
        assert!(viewer.body.contains(visible), "{visible}");
    }
    for path in ["/api/v1/networking", "/api/v1/ui/networking"] {
        let viewer = call(&lab, "GET", path, &[("authorization", &bearer(VIEWER))], "").await;
        assert_eq!(viewer.status, StatusCode::OK, "{path}");
        let member = call(&lab, "GET", path, &[("authorization", &member)], "").await;
        assert_eq!(member.status, StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn a_member_has_tiles_for_what_a_rule_grants_them_and_no_lab() {
    let rules = "[services.plex]\npeople = { kid = \"open\" }\n\
                 [services.prom]\npeople = { kid = \"discover\" }\n";
    let lab = shell_lab_on(
        true,
        false,
        paapeos_core::sections::SectionCatalog::default(),
        vec![
            info("plex", "plex", Module::Media, Some("node-a")),
            info("prom", "prometheus", Module::Monitoring, Some("node-a")),
            info("wiki", "web", Module::Apps, None),
        ],
        Arc::new(MemoryStore::default()),
        |service| service.with_access(toml::from_str(rules).unwrap()),
    );
    let auth = bearer(MEMBER);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let html = &page.body;
    // The one they may open leads to it; the one they only know of, nowhere.
    let tile = |key: &str| {
        let at = html
            .find(&format!("data-key=\"{key}\""))
            .unwrap_or_else(|| panic!("no tile {key}"));
        let start = html[..at].rfind("<a ").unwrap();
        &html[start..at + html[at..].find('>').unwrap()]
    };
    assert!(tile("svc:plex").contains("href=\"https://plex.example.org\""));
    assert!(tile("svc:plex").contains("data-open=\"url\""));
    assert!(tile("svc:prom").contains("data-open=\"none\""));
    assert!(!html.contains("https://prom.example.org"));
    for hidden in [
        "wiki",
        "node-a",
        "sys:services",
        "sys:topology",
        "<template id=\"svc-",
    ] {
        assert!(!html.contains(hidden), "{hidden}");
    }
}

#[tokio::test]
async fn appearance_offers_the_theme_in_every_block() {
    let lab = shell_lab(true, false);
    let page = call(
        &lab,
        "GET",
        "/shell",
        &[("authorization", &bearer(OPERATOR))],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    let settings = &page.body[page.body.find("<template id=\"settings\">").unwrap()..];
    let settings = &settings[..settings.find("</template>").unwrap()];
    let appearance = settings
        .split("data-pane=\"appearance\"")
        .nth(1)
        .unwrap()
        .split("data-pane=\"home\"")
        .next()
        .unwrap();
    for attr in [
        "data-accent=\"theme\"",
        "data-wall=\"theme\"",
        "data-tr=\"theme\"",
    ] {
        assert!(appearance.contains(attr), "{attr}");
    }
    assert_eq!(appearance.matches(">From the theme<").count(), 3);
    let account = settings.split("data-cat=\"account\"").nth(1).unwrap();
    let account = &account[..account.find("</button>").unwrap()];
    assert!(
        account.contains(">P<") && !account.contains("g-people"),
        "{account}"
    );
    // This lab keeps no settings of the server: only the ones of a person
    // (with their devices) and of the system stand there. The walk in a
    // browser counts them all.
    assert_eq!(settings.matches("class=\"sb\"").count(), 5, "the sections");
    assert!(settings.contains(">Personal</h3>"));
}

#[test]
fn theme_names_wrap_instead_of_being_cut() {
    let sheet = include_str!("../assets/shell/shell.css");
    let rule = sheet
        .split(".tn{")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    assert!(!rule.contains("nowrap"), "{rule}");
    assert!(!rule.contains("text-overflow"), "{rule}");
    assert!(!rule.contains("ellipsis"), "{rule}");
    assert!(rule.contains("white-space:normal"), "{rule}");
    assert!(rule.contains("overflow-wrap:anywhere"), "{rule}");
}

#[tokio::test]
async fn settings_can_sign_out_where_the_bar_has_no_system_menu() {
    let lab = shell_lab(true, false);
    let signed = call(
        &lab,
        "POST",
        "/login",
        &[("content-type", "application/x-www-form-urlencoded")],
        &format!("token={OPERATOR}&next=%2F"),
    )
    .await;
    let cookie = signed
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(auth::SESSION_COOKIE))
        .and_then(|v| v.split(';').next())
        .unwrap()
        .to_string();
    let page = call(&lab, "GET", "/shell", &[("cookie", &cookie)], "").await;
    let settings = &page.body[page.body.find("<template id=\"settings\">").unwrap()..];
    let settings = &settings[..settings.find("</template>").unwrap()];
    assert!(settings.contains("action=\"/logout\""));
    // In the sidebar, where a phone and a computer both see it: their
    // devices and approving one.
    let side = settings.split("data-pane=\"account\"").next().unwrap();
    for act in ["devices", "approve"] {
        assert!(side.contains(&format!("data-act=\"{act}\"")), "{act}");
    }
    // Beside it, under the person's name: their devices and approving one,
    // which All apps and the search have too, all in windows of the shell.
    let account = settings.split("data-pane=\"account\"").nth(1).unwrap();
    for (act, name) in [("devices", "Devices"), ("approve", "Approve a device")] {
        assert!(account.contains(&format!("data-act=\"{act}\"")), "{act}");
        let entry = format!("data-open=\"{act}\" data-name=\"{name}\"");
        assert!(page.body.contains(&entry), "{entry}");
    }
    // The first-day notice says which application, and for which device.
    assert!(
        page.body
            .contains("paapeOS application is available for Android."),
        "{}",
        page.body
    );
    assert!(account.contains("href=\"/credentials\""));
    assert!(page.body.contains("\"id\":\"sign-out\""));
    // Without a browser session there is nothing to sign out of.
    let auth = bearer(OPERATOR);
    let page = call(&lab, "GET", "/shell", &[("authorization", &auth)], "").await;
    assert!(!page.body.contains("action=\"/logout\""));
}

#[tokio::test]
async fn the_system_menu_is_short_grouped_and_keeps_every_place_in_the_shell() {
    let lab = shell_lab(true, false);
    let (_, cookie) = signs_in(&lab, VIEWER).await;
    let page = call(
        &lab,
        "GET",
        "/shell",
        &[("cookie", &cookie), ("accept-language", "pt")],
        "",
    )
    .await;
    let menu = &page.body[page.body.find("<template id=\"menu\">").unwrap()..];
    let menu = &menu[..menu.find("</template>").unwrap()];
    assert!(menu.matches("role=\"menuitem\"").count() <= 6, "{menu}");
    for group in ["Aparência", "Conta", "Sair"] {
        assert!(menu.contains(group), "{group}: {menu}");
    }
    for act in ["devices", "approve"] {
        assert!(menu.contains(&format!("data-act=\"{act}\"")), "{act}");
    }
    assert!(menu.contains("data-act=\"place:programs\""));
    assert!(menu.contains("Instalar o paapeOS"));
    for old in ["/sessions", "/device", "/password", "/credentials"] {
        assert!(!menu.contains(&format!("href=\"{old}\"")), "{old}: {menu}");
    }
    let settings = &page.body[page.body.find("<template id=\"settings\">").unwrap()..];
    let settings = &settings[..settings.find("</template>").unwrap()];
    assert!(settings.contains("Credenciais de programas"));
}

/// Signs in on the sign-in page with no page asked for; returns where the
/// browser is sent and the session's cookie.
async fn signs_in(lab: &Router, token: &str) -> (String, String) {
    let answer = call(
        lab,
        "POST",
        "/login",
        &[("content-type", "application/x-www-form-urlencoded")],
        &format!("token={token}&next=%2F"),
    )
    .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    let cookie = answer.headers["set-cookie"].to_str().unwrap();
    (
        answer.headers["location"].to_str().unwrap().to_string(),
        cookie.split(';').next().unwrap().to_string(),
    )
}

fn household() -> paapeos_core::sections::SectionCatalog {
    let home: paapeos_core::sections::SectionDeclaration = toml::from_str(
        "id = \"home\"\nicon = \"home\"\norder = 5\naudience = \"member\"\nnames = { en = \"Home\", es = \"Casa\", pt = \"Casa\" }\n",
    )
    .unwrap();
    paapeos_core::sections::SectionCatalog::new(vec![home]).unwrap()
}

#[tokio::test]
async fn a_person_lands_on_their_home() {
    let off = shell_lab_with(false, false, household());
    let (to, cookie) = signs_in(&off, MEMBER).await;
    assert_eq!(to, "/sections/home?sent=1");
    let root = call(&off, "GET", "/", &[("cookie", &cookie)], "").await;
    assert_eq!(root.status, StatusCode::SEE_OTHER);
    assert_eq!(root.headers["location"], "/sections/home");
    assert_eq!(signs_in(&off, VIEWER).await.0, "/?sent=1");
    // With no section to open, their devices.
    assert_eq!(
        signs_in(&shell_lab(false, false), MEMBER).await.0,
        "/sessions?sent=1"
    );

    let on = shell_lab_with(true, false, household());
    for token in [MEMBER, VIEWER, OPERATOR] {
        assert_eq!(signs_in(&on, token).await.0, "/shell?sent=1");
    }
    // Whoever opens the server's address, or closes a page of the sign-in, is
    // on the page where a request of another device rises; an operator who
    // asks for the overview gets the overview.
    let (_, cookie) = signs_in(&on, OPERATOR).await;
    let root = call(&on, "GET", "/", &[("cookie", &cookie)], "").await;
    assert_eq!(root.status, StatusCode::SEE_OTHER);
    assert_eq!(root.headers["location"], "/shell");
    let overview = call(&on, "GET", "/overview", &[("cookie", &cookie)], "").await;
    assert_eq!(overview.status, StatusCode::OK);
    let home = call(&on, "GET", "/shell", &[("cookie", &cookie)], "").await;
    assert!(home.body.contains("href=\"/overview\"") && !home.body.contains("href=\"/\""));
    // Signing out is the person's: in the control centre, which a phone has
    // too, and in Settings; never among the applications, nor in the menu of
    // the system.
    let template = |id: &str| {
        let start = format!("<template id=\"{id}\">");
        let rest = home.body.split(&start).nth(1).unwrap();
        rest.split("</template>").next().unwrap()
    };
    for own in ["control", "settings"] {
        let own = template(own);
        assert!(own.contains("action=\"/logout\"") && own.contains("Sign out"));
    }
    for apps in ["launcher", "menu"] {
        assert!(!template(apps).contains("/logout"), "{apps}");
    }
    assert_eq!(home.body.matches("action=\"/logout\"").count(), 2);
    // The search still finds it.
    assert!(home.body.contains("\"id\":\"sign-out\""));
}

#[tokio::test]
async fn a_member_is_refused_a_page_in_words_and_a_stale_form_leads_back() {
    let lab = shell_lab_with(true, false, household());
    let (_, cookie) = signs_in(&lab, MEMBER).await;
    let page = call(&lab, "GET", "/infra", &[("cookie", &cookie)], "").await;
    assert_eq!(page.status, StatusCode::FORBIDDEN);
    assert!(
        page.body.contains("This page is not one of yours"),
        "{}",
        page.body
    );
    assert!(page.body.contains("href=\"/shell\""), "{}", page.body);
    assert!(page.body.contains("href=\"/sessions\""), "{}", page.body);
    let api = call(&lab, "GET", "/api/v1/infra", &[("cookie", &cookie)], "").await;
    assert_eq!(api.status, StatusCode::FORBIDDEN);
    assert_eq!(api.json()["error"], "a member may not use this route");
    let stale = call(
        &lab,
        "POST",
        "/sessions/revoke",
        &[
            ("cookie", &cookie),
            ("content-type", "application/x-www-form-urlencoded"),
        ],
        "id=x&csrf=old",
    )
    .await;
    assert_eq!(stale.status, StatusCode::FORBIDDEN);
    assert!(
        stale.body.contains("Go back and try again"),
        "{}",
        stale.body
    );
    assert!(stale.body.contains("href=\"/sessions\""), "{}", stale.body);
}

#[tokio::test]
async fn the_shell_installs_and_leads_to_devices_and_the_language() {
    for (on, start, shortcuts) in [(true, "/shell", 0), (false, "/", 3)] {
        let lab = shell_lab(on, false);
        let manifest = call(&lab, "GET", "/manifest.webmanifest", &[], "")
            .await
            .json();
        assert_eq!(manifest["id"], "/");
        assert_eq!(manifest["start_url"], start);
        assert_eq!(manifest["shortcuts"].as_array().unwrap().len(), shortcuts);
        let (_, cookie) = signs_in(&lab, VIEWER).await;
        let classic = call(&lab, "GET", "/sessions", &[("cookie", &cookie)], "").await;
        assert_eq!(classic.body.contains("href=\"/shell\""), on);
    }
    let lab = shell_lab(true, false);
    let (_, cookie) = signs_in(&lab, VIEWER).await;
    let shell = call(&lab, "GET", "/shell", &[("cookie", &cookie)], "")
        .await
        .body;
    for wanted in [
        "rel=\"manifest\" href=\"/manifest.webmanifest\"",
        "name=\"theme-color\"",
        "rel=\"apple-touch-icon\"",
        "href=\"/sessions\"",
        "href=\"/device\"",
        "href=\"/lang/en\"",
        "href=\"/lang/es\"",
        "href=\"/lang/pt\"",
    ] {
        assert!(shell.contains(wanted), "{wanted}");
    }
    // The script registers a worker only where this mark is absent: in a
    // browser, never in a program that brings its own credential.
    assert!(!shell.contains("paapeos-bearer"));
    let program = call(
        &lab,
        "GET",
        "/shell",
        &[("authorization", &bearer(VIEWER))],
        "",
    )
    .await
    .body;
    assert!(program.contains("name=\"paapeos-bearer\""));
    let script = call(&lab, "GET", "/shell/assets/shell.js", &[], "")
        .await
        .body;
    assert!(script.contains("!bearer && 'serviceWorker' in navigator"));
    let chosen = call(
        &lab,
        "GET",
        "/lang/es",
        &[("referer", "https://paapeos.homelab.example/shell")],
        "",
    )
    .await;
    assert_eq!(chosen.headers["location"], "/shell");
}

#[tokio::test]
async fn what_can_go_wrong_is_told_to_anyone_in_their_language_as_the_core_has_it() {
    use paapeos_core::failure::{FailureKind, Remedy};
    use paapeos_core::presentation::i18n::Lang;

    let lab = shell_lab(true, false);
    let i18n = I18n::load().unwrap();
    for lang in Lang::ALL {
        // With no credential: whoever sees the sign-in page may read it.
        let answer = call(
            &lab,
            "GET",
            "/api/v1/failures",
            &[("accept-language", lang.code())],
            "",
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK);
        let table = answer.json();
        let kinds = table["kinds"].as_array().unwrap();
        assert_eq!(kinds.len(), FailureKind::ALL.len());
        for (kind, told) in FailureKind::ALL.into_iter().zip(kinds) {
            assert_eq!(told["kind"], kind.slug());
            assert_eq!(told["letters"], kind.letters());
            assert_eq!(told["remedies"], json!(kind.remedies()));
            assert_eq!(told["recovers"], kind.recovers());
            for part in ["title", "text"] {
                let key = format!("failure.{}.{part}", kind.slug());
                assert!(i18n.has(lang, &key), "{key}");
                assert_eq!(told[part], i18n.t(lang, &key));
            }
        }
        // Read as a client reads it, every status is of the core's kind.
        for status in 100..600_u16 {
            let own = &table["statuses"][status.to_string()];
            let class = &table["statuses"][format!("{}xx", status / 100)];
            let kind = if own.is_null() { class } else { own };
            assert_eq!(kind, FailureKind::from_status(status).slug(), "{status}");
        }
        for name in Remedy::ALL
            .map(Remedy::slug)
            .into_iter()
            .chain(["details", "report", "send"])
        {
            assert_eq!(
                table["do"][name],
                i18n.t(lang, &format!("failure.do.{name}"))
            );
        }
        for name in ["empty", "slow", "code", "sent"] {
            assert_eq!(table[name], i18n.t(lang, &format!("failure.{name}")));
        }
        assert_eq!(table["clients"]["web"], "W");
        assert_eq!(table["reports"], true);
        assert_eq!(table["version"], "test");
    }
}

#[tokio::test]
async fn figure_route_asks_who_reads() {
    let lab = shell_lab(true, false);
    let asked = |token: Option<&'static str>, query: &'static str| {
        let (lab, auth) = (lab.clone(), token.map(bearer));
        async move {
            let headers: Vec<(&str, &str)> = auth
                .as_deref()
                .map(|auth| ("authorization", auth))
                .into_iter()
                .collect();
            let path = format!("/shell/figure?{query}");
            call(&lab, "GET", &path, &headers, "").await
        }
    };
    // Nobody is sent to sign in, and a screen refuses its figure as itself.
    let nobody = asked(None, "module=infra").await;
    assert!(
        nobody.status.is_redirection() || nobody.status == StatusCode::UNAUTHORIZED,
        "{}",
        nobody.status
    );
    let screen = call(
        &lab,
        "GET",
        "/api/v1/ui/infra",
        &[("authorization", &bearer(MEMBER))],
        "",
    )
    .await;
    let figure = asked(Some(MEMBER), "module=infra").await;
    assert_eq!(figure.status, StatusCode::FORBIDDEN);
    assert_eq!((figure.status, figure.body), (screen.status, screen.body));
    // Without a figure, not there, or not told apart: the same words.
    let none = asked(Some(VIEWER), "module=monitoring").await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
    for query in [
        "",
        "module=nonsense",
        "app=nobodys&screen=secret",
        "app=nobodys",
        "module=vault&app=nobodys&screen=secret",
    ] {
        let answer = asked(Some(VIEWER), query).await;
        assert_eq!(
            (answer.status, &answer.body),
            (StatusCode::NOT_FOUND, &none.body),
            "{query}"
        );
    }
    let odd = asked(Some(VIEWER), "module=vault&frame=odd").await;
    assert_eq!(odd.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_screen_with_a_figure_is_answered_with_its_drawing() {
    use paapeos_core::presentation::figure::Figure;
    use paapeos_core::presentation::ui::Screen;
    let figure = Figure::Decks {
        decks: Vec::new(),
        ahead: Vec::new(),
    };
    let screen = Screen {
        module: Module::Infra,
        title: "t".into(),
        blocks: vec![figure.block("Nothing is due.")],
    };
    let answer = crate::shell::drawn(
        &screen,
        crate::shell::figures::Frame::Phone,
        &crate::shell::figures::tests::words(),
    );
    assert_eq!(answer.status(), StatusCode::OK);
    let header = |name| answer.headers()[name].to_str().unwrap();
    assert_eq!(header(header::CONTENT_TYPE), "image/svg+xml");
    assert_eq!(header(header::CACHE_CONTROL), "no-store");
    assert!(header(header::CONTENT_SECURITY_POLICY).starts_with("default-src 'none'"));
    // What it refers to is served by this server, whether or not the shell is on.
    let lab = shell_lab(false, false);
    let texture = call(&lab, "GET", "/assets/moon.webp", &[], "").await;
    assert_eq!(texture.status, StatusCode::OK);
    assert_eq!(texture.headers[header::CONTENT_TYPE], "image/webp");
    // The type is asked for once.
    let letters = call(&lab, "GET", "/assets/archivo.woff2", &[], "").await;
    assert_eq!(
        letters.headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
}

#[tokio::test]
async fn the_shell_is_told_how_a_list_is_called_and_what_is_wide() {
    let lab = shell_lab(true, false);
    let auth = bearer(OPERATOR);
    for (lang, list, all) in [
        ("en", "{n} {things}, open the list", "See all {count}"),
        ("es", "{n} {things}, abrir la lista", "Ver los {count}"),
        ("pt", "{n} {things}, abrir a lista", "Ver todos os {count}"),
    ] {
        let asked = [("authorization", auth.as_str()), ("accept-language", lang)];
        let page = call(&lab, "GET", "/shell", &asked, "").await.body;
        let data = page.split_once("id=\"shell-data\">").unwrap().1;
        let data: Value = serde_json::from_str(data.split_once("</script>").unwrap().0).unwrap();
        assert_eq!(data["texts"]["open_list"], list);
        assert_eq!(data["texts"]["see_all"], all);
        assert_eq!(data["wide"], serde_json::json!(crate::shell::figures::WIDE));
        // What a narrow telephone writes is no longer than what it stands for.
        for (whole, short) in data["short"].as_object().unwrap() {
            assert!(short.as_str().unwrap().chars().count() <= whole.chars().count());
        }
    }
}

#[test]
fn the_search_lists_scheduled_jobs_with_their_last_run_and_state() {
    let job = paapeos_core::model::ScheduledJob {
        namespace: "db".into(),
        name: "db-backup".into(),
        schedule: "0 3 * * *".into(),
        suspended: false,
        active: 0,
        last_schedule: Some("2026-01-10T03:00:00Z".into()),
        last_success: Some("2026-01-09T03:01:00Z".into()),
        last_failure: Some("2026-01-10T03:02:00Z".into()),
        labels: std::collections::BTreeMap::new(),
    };
    let page = page_of_jobs(&[paapeos_core::model::Health::Up; 34], 0, &[job]);
    let data = page.split_once("id=\"shell-data\">").unwrap().1;
    let data: Value = serde_json::from_str(data.split_once("</script>").unwrap().0).unwrap();
    let job = &data["jobs"][0];
    assert_eq!(job["name"], "db-backup");
    let said = job["where"].as_str().unwrap();
    assert!(said.contains("última execução falhou"), "{said}");
    assert!(said.contains("2026-01-10 03:00 UTC"), "{said}");
    assert!(job["words"].as_str().unwrap().contains("tarefas agendadas"));
    let actions = data["actions"].as_array().unwrap();
    assert!(
        actions.iter().any(|one| one["id"] == "place:notifications"),
        "{actions:?}"
    );
}

#[test]
fn the_corners_of_a_screen_with_a_figure_are_8_and_16_in_the_approved_theme() {
    // A control's corner is the least of 8 and what the theme's corners give,
    // a panel's twice that: 8 and 16 in the approved theme.
    let sheet = include_str!("../assets/shell/shell.css");
    let rule = "--r1:min(8px,calc(10px*var(--r,1) + 4px));--r2:calc(2*var(--r1));";
    assert!(sheet.contains(rule));
    let approved = paapeos_core::shell::theme::builtin("cyberpunk").unwrap();
    let r = f64::from(approved.corners) / 100.0;
    assert!(10.0 * r + 4.0 >= 8.0, "{r}");
}

/// The page of a home of 34 things, one a service, with these states, and
/// with `dials` for the first of its apps.
fn page_of(states: &[paapeos_core::model::Health], dials: usize) -> String {
    page_with(states, dials, &[], None)
}

fn page_with(
    states: &[paapeos_core::model::Health],
    dials: usize,
    attention: &[paapeos_core::api::Attention],
    overview: Option<&paapeos_core::api::Overview>,
) -> String {
    page_drawn(states, dials, attention, overview, &[])
}

fn page_of_jobs(
    states: &[paapeos_core::model::Health],
    dials: usize,
    jobs: &[paapeos_core::model::ScheduledJob],
) -> String {
    page_drawn(states, dials, &[], None, jobs)
}

fn page_drawn(
    states: &[paapeos_core::model::Health],
    dials: usize,
    attention: &[paapeos_core::api::Attention],
    overview: Option<&paapeos_core::api::Overview>,
    jobs: &[paapeos_core::model::ScheduledJob],
) -> String {
    use crate::shell::{home, page, Look};
    use paapeos_core::shell::theme::{builtin, Base};
    let modules = [
        Module::Infra,
        Module::Network,
        Module::Storage,
        Module::Media,
        Module::Monitoring,
        Module::Agents,
    ];
    let services: Vec<_> = states
        .iter()
        .enumerate()
        .map(|(i, health)| paapeos_core::service::ServiceStatus {
            service: paapeos_core::service::ServiceInfo {
                place: None,
                id: format!("alfa-{i:02}"),
                name: format!("alfa {i:02}"),
                adapter: "http".into(),
                capabilities: Vec::new(),
                modules: vec![modules[i % modules.len()]],
                url: None,
                runs_on: None,
                health_url: None,
                url_is_page: true,
            },
            health: *health,
            found: Default::default(),
            checked_at: None,
            on_purpose: false,
        })
        .collect();
    let sections = paapeos_core::sections::SectionCatalog::default();
    let i18n = I18n::load().unwrap();
    let mut home = home::build(
        &home::Sources {
            lang: "pt",
            sections: &sections,
            services: &services,
            apps: &[],
            installed: &[],
            attention: Some(attention),
            sites: &[],
            network_names: (
                "Rede",
                ["Mapa", "Máquinas", "Endereços", "Conexão", "Alertas"],
            ),
            folders: &[],
            titles_name: None,
            requests_name: None,
            own_names: ("Serviços", "Ajustes", "Dispositivos", "Aprovar"),
            caller: None,
        },
        &paapeos_core::shell::prefs::Arrangement::default(),
    );
    // Only the services are watched here.
    for item in &mut home.items {
        if !item.key.starts_with("svc:") {
            item.health = None;
        }
    }
    for item in home.items.iter().take(dials) {
        let dial = format!("<path d=\"{}\"/>", "M0 0L1 1".repeat(80));
        home.dials.insert(item.key.clone(), dial);
    }
    let theme = builtin("cyberpunk").unwrap();
    let health = home::worst(states.iter().copied()).unwrap_or(states[0]);
    let certificates = paapeos_core::exposure::Certificates::default();
    page::render(&page::PageInput {
        lang: Lang::Pt,
        i18n: &i18n,
        site: "alfa",
        home: &home,
        health: Some(health),
        attention,
        app_requests: &[],
        overview,
        jobs,
        playing: None,
        theme: &theme,
        moon: true,
        look: Look::plain(Base::Dark),
        server_follows_device: false,
        csrf: None,
        person: None,
        bearer: false,
        kept: false,
        centre: true,
        its_own: false,
        lab: true,
        server_settings: false,
        pool: false,
        outbox: false,
        devices: None,
        password: None,
        two_steps: None,
        prefs: json!({}),
        services: &services,
        certificates: &certificates,
        sections: &sections,
        own_themes: Vec::new(),
        version: "test",
    })
    .into_string()
}

/// Two things stopped, three that ask for attention, twenty-nine in order.
fn a_bad_day() -> Vec<paapeos_core::model::Health> {
    use paapeos_core::model::Health;
    (0..34)
        .map(|i| match i {
            4 | 24 => Health::Down,
            9 | 20 | 28 => Health::Degraded,
            _ => Health::Up,
        })
        .collect()
}

/// The ring in `page`: its name, and how many pieces of each kind it has.
fn ring_in(page: &str) -> (String, usize, usize, usize) {
    let ring = page.split_once("id=\"ring\"").unwrap().1;
    let ring = ring.split_once("</svg>").unwrap().0;
    let name = ring.split_once("aria-label=\"").unwrap().1;
    let pieces = |colour: &str| {
        let of = format!("stroke=\"{colour}\"");
        ring.split("<path ")
            .filter(|path| path.contains(&of) && path.contains("class=\"l\""))
            .map(|path| path.matches('M').count())
            .sum()
    };
    (
        name.split_once('"').unwrap().0.to_string(),
        pieces("#f0f4ff"),
        pieces("#ffc24b"),
        ring.matches("#ff6b78").count(),
    )
}

#[test]
fn the_ring_says_the_state_of_everything_the_home_watches() {
    let bad = page_of(&a_bad_day(), 0);
    let words = "Estado do sistema: 2 parados, 3 pedem atenção, 29 em ordem";
    assert_eq!(ring_in(&bad), (words.to_string(), 29, 3, 2));
    // The sentences: three at once, what stopped first, then how many more.
    let state = bad.split_once("<template id=\"health\">").unwrap().1;
    let state = state.split_once("</template>").unwrap().0;
    assert_eq!(state.matches("class=\"hl\"").count(), 5);
    assert_eq!(state.matches(" hidden").count(), 2, "{state}");
    assert!(state.contains("Mais 2 pedem atenção"), "{state}");
    let at = |words: &str| state.find(words).unwrap();
    assert!(at("alfa 24 parou") < at("alfa 09 pede atenção"), "{state}");
}

#[test]
fn the_state_counts_each_kind_and_says_since_when() {
    use paapeos_core::api::{Attention, AttentionKind, Overview};
    use paapeos_core::model::{time, Health, Module};
    use paapeos_core::Section;
    let item = |kind: AttentionKind, title: &str, severity: Health, since: u64| Attention {
        kind,
        severity,
        title: title.into(),
        detail: "https://bazarr.example.org".into(),
        module: Module::Overview,
        suggestion: None,
        source: None,
        id: String::new(),
        since: Some(time::rfc3339(since)),
        known_until: None,
        told_by: Vec::new(),
        affects: Vec::new(),
        symptoms: Vec::new(),
    };
    let attention = vec![
        item(
            AttentionKind::SignIn,
            "Bazarr",
            Health::Degraded,
            1_700_000_000,
        ),
        item(AttentionKind::App, "Plex", Health::Degraded, 1_700_000_100),
        item(
            AttentionKind::App,
            "Sonarr",
            Health::Degraded,
            1_700_000_200,
        ),
        item(
            AttentionKind::Job,
            "backup/night",
            Health::Down,
            1_700_000_300,
        ),
    ];
    let overview = Overview {
        health: Health::Down,
        attention: attention.clone(),
        checks: Section::NotConfigured,
        machines: Section::NotConfigured,
        apps: Section::NotConfigured,
        sources: Vec::new(),
        on_purpose: Vec::new(),
        read: None,
    };
    let page = page_with(&[Health::Up; 34], 0, &attention, Some(&overview));
    assert!(page.contains("with-text"), "{page}");
    assert!(page.contains("4 pedem atenção"), "{page}");
    let state = page.split_once("<template id=\"health\">").unwrap().1;
    let state = state.split_once("</template>").unwrap().0;
    assert!(
        state.contains("A tarefa agendada backup/night falhou"),
        "{state}"
    );
    assert!(state.contains("2 aplicativos não respondem"), "{state}");
    assert!(state.contains("Bazarr abre sem login"), "{state}");
    assert!(!state.contains("bazarr.example.org"), "{state}");
    let at = |words: &str| state.find(words).unwrap();
    assert!(at("A tarefa agendada backup/night falhou") < at("Bazarr abre sem login"));
    let when = time::rfc3339(1_700_000_000);
    assert!(state.contains(&format!("datetime=\"{when}\"")), "{state}");
    assert!(state.contains("desde 2023-11-14 22:13 UTC"), "{state}");
    let ring = page.split_once("id=\"ring\"").unwrap().1;
    let ring = ring.split_once("</svg>").unwrap().0;
    let name = ring.split_once("aria-label=\"").unwrap().1;
    let name = name.split_once('"').unwrap().0;
    assert!(name.contains("1 parado"), "{name}");
    assert!(name.contains("3 pedem atenção"), "{name}");
    assert!(name.contains("30 em ordem"), "{name}");
}

#[test]
fn on_an_ordinary_day_the_home_has_no_colour_of_a_state() {
    let calm = page_of(&[paapeos_core::model::Health::Up; 34], 6);
    let words = "Estado do sistema: tudo em ordem";
    assert_eq!(ring_in(&calm), (words.to_string(), 34, 0, 0));
    for colour in ["#ffc24b", "#ff6b78"] {
        assert!(!calm.contains(colour), "{colour}");
    }
    assert!(!calm.contains("class=\"bdg\""));
    assert!(calm.contains("Tudo funcionando."));
}

#[test]
fn a_small_dial_is_written_once_and_the_home_stays_light() {
    let (without, with) = (page_of(&a_bad_day(), 0), page_of(&a_bad_day(), 6));
    assert_eq!(with.matches("<symbol id=\"dl-").count(), 6);
    // In its group; the launcher and the dock show the icon of each place.
    assert!(with.contains("href=\"#dl-sys-network\""));
    // Six dials of 650 bytes and their places.
    let gained = with.len() - without.len();
    assert!(gained < 6 * 650 + 3 * 1024, "{gained}");
    let ring = with.split_once("<svg xmlns").unwrap().1;
    assert!(ring.split_once("</svg>").unwrap().0.len() < 4096);
}

#[tokio::test]
async fn the_ring_is_drawn_again_by_itself() {
    let lab = shell_lab(true, false);
    let auth = bearer(MEMBER);
    let headers = [("authorization", auth.as_str()), ("accept-language", "pt")];
    let ring = call(&lab, "GET", "/shell/figure?home=ring", &headers, "").await;
    assert_eq!(ring.status, StatusCode::OK, "{}", ring.body);
    assert_eq!(ring.headers[header::CONTENT_TYPE], "image/svg+xml");
    assert!(ring.body.starts_with("<svg xmlns="));
    // Nothing is watched: it says so, and never that all is in order.
    assert_eq!(ring_in(&ring.body).0, "Sem leitura do estado do sistema.");
    let other = call(&lab, "GET", "/shell/figure?home=moon", &headers, "").await;
    assert_eq!(other.status, StatusCode::BAD_REQUEST);
}

#[test]
fn the_home_keeps_the_measures_it_was_approved_with() {
    let sheet = include_str!("../assets/shell/glass.css").replace("\r\n", "\n");
    for rule in [
        // A phone: 16 at each side, 58 for the search under the thumb, 64 for a group with 8 between.
        "left:16px;right:16px;width:auto;--group:64px}",
        "#os.mobile #dock{left:16px;right:16px;bottom:calc(28px + env(safe-area-inset-bottom));",
        "#os.mobile .drop{width:58px;height:58px;flex:none}",
        "--group-gap:8px}",
        // The home on a phone has two zones: the name and the glasses at the top, the groups over the dock, and the picture between them.
        "#os.mobile:not(.told)[data-home=\"groups\"] #workspace{top:calc(56px + env(safe-area-inset-top))}",
        "#os.mobile:not(.told)[data-home=\"groups\"] #workspace .page-heading{margin-top:auto}",
        "#os.mobile #dots button{width:44px}",
        "#os.mobile .caps{height:auto;min-height:62px;flex:1;min-width:0;overflow:auto hidden;",
        // Four groups to a page on a short telephone, as high as on any other.
        "#os.mobile .pg{grid-template-rows:repeat(2,var(--group))}",
        // A computer: a window between the bar and the dock, 8 from each side, and two with 8 between.
        "--top:52px;--foot:96px;--side:8px;",
        ".win[data-place=\"left\"]{right:calc(50% + 4px)}.win[data-place=\"right\"]{left:calc(50% + 4px)}",
    ] {
        assert!(sheet.contains(rule), "{rule}");
    }
}

#[test]
fn the_launcher_on_a_phone_keeps_its_touch_targets() {
    let sheet = include_str!("../assets/shell/launcher.css").replace("\r\n", "\n");
    for rule in [
        // The launcher clears the bar's safe area, and Organize has a target of 44 pixels.
        "#os.mobile .lpw{padding-top:calc(48px + env(safe-area-inset-top))}",
        "min-height:44px;padding:0 14px 0 12px;font-size:13.5px;",
        // A phone's names in All apps are read at 13.5 pixels on 17-pixel lines.
        "#os.mobile .lpw .gi .nm{font-size:13.5px;line-height:17px;",
    ] {
        assert!(sheet.contains(rule), "{rule}");
    }
}

#[test]
fn a_mark_and_a_hatch_have_one_amber() {
    use paapeos_core::shell::theme::{builtin, Role};
    let approved = builtin("cyberpunk").unwrap();
    assert_eq!(approved.colors.get(Role::Attention).to_string(), "#ffc24b");
}

#[test]
fn no_rule_of_the_shell_asks_the_whole_page_what_it_holds() {
    // With `#os:has(...)` a browser styles every element of the page again at
    // each change in a window, and a figure stops while it does. The bar and
    // the home ask what stands beside them: `#bar:has(~#wins>.fw.on)`.
    for sheet in [
        include_str!("../assets/shell/shell.css"),
        include_str!("../assets/shell/glass.css"),
        include_str!("../assets/shell/launcher.css"),
    ] {
        for (at, _) in sheet.match_indices("#os") {
            let rule = &sheet[at..];
            let compound = &rule[..rule.find([' ', '>', '~', '+', '{']).unwrap_or(rule.len())];
            assert!(!compound.contains(":has("), "{compound}");
        }
    }
}

/// Nothing answers.
struct Silent;

#[paapeos_core::async_trait]
impl paapeos_core::ports::AppProber for Silent {
    async fn probe(&self, _url: &str) -> paapeos_core::model::Health {
        paapeos_core::model::Health::Down
    }
}

#[tokio::test]
async fn a_stopped_service_carries_since_when_before_it_is_opened() {
    use paapeos_core::model::Health;
    use paapeos_core::ports::HealthHistory as _;

    let config = Config::from_toml(
        "[[services]]\nid = \"wiki\"\nname = \"Wiki\"\nadapter = \"web\"\n\
         url = \"https://wiki.example.org\"\nhealth_path = \"/\"\n",
    )
    .unwrap();
    let (mut providers, services) =
        paapeos_providers::registry::build(&config.services, &Default::default()).unwrap();
    providers.prober = Some(Arc::new(Silent));
    let store = Arc::new(MemoryStore::default());
    let now = paapeos_core::model::time::now_unix();
    for (ago, health) in [(7300, Health::Up), (7200, Health::Down), (60, Health::Down)] {
        let sample = [("wiki".to_string(), health)];
        store.record(now - ago, &sample).await.unwrap();
    }
    let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
        .with_services(services)
        .with_history(store.clone(), Some(Duration::from_secs(86_400)))
        .with_shell(Arc::new(Shell::new(store.clone())));
    let settings: auth::AuthSettings = toml::from_str("mode = \"open\"\n").unwrap();
    let lab = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings {
            shell: true,
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&settings).unwrap(),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let page = call(&lab, "GET", "/shell", &[], "").await;
    let since = format!("data-stopped=\"{}\"", now - 7200);
    // Its icon, and the button of its sheet.
    assert!(page.body.matches(&since).count() >= 2, "{}", page.body);
    assert!(page
        .body
        .contains("\"stopped_when\":\"It stopped {when}.\""));
}
