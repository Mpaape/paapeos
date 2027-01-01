use super::*;
use crate::events::Bus;
use paapeos_core::access::Subject;
use paapeos_core::api::apps::ActionRequest;
use paapeos_core::async_trait;
use paapeos_core::credentials::ActorKind;
use paapeos_core::events::EventPage;
use paapeos_core::model::Role;
use paapeos_core::people::OwnGrant;
use paapeos_core::ports::{EventLog, FileGoing, ManualClock, Pieces, ProviderResult};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::{Cell, Target};
use paapeos_core::sections::SectionDeclaration;
use paapeos_store::MemoryStore;
use serde_json::json;

mod buttons;
mod fields;
mod files;
mod forms;
mod marks;
mod members;
mod notices;
mod places;

const LINK: &str = include_str!("../../../paapeos-core/src/apps/manifest/fixtures/link.toml");
const HTTP: &str = include_str!("../../../paapeos-core/src/apps/manifest/fixtures/http.toml");
const ENDPOINT: &str = "http://192.0.2.40:8080";

/// One call the fake app received.
#[derive(Debug, Clone)]
struct Seen {
    path: String,
    secret: Option<String>,
    actor: Option<String>,
    person: Option<String>,
    body: Option<Value>,
}

/// An app server that answers what the test scripts, by path prefix, and
/// remembers every call.
#[derive(Default)]
struct FakeApp {
    answers: Mutex<Vec<(String, ProviderResult<Vec<u8>>)>>,
    statuses: Mutex<HashMap<String, u16>>,
    seen: Mutex<Vec<Seen>>,
    /// The sizes of the pieces of each file that arrived whole.
    files: Mutex<Vec<Vec<usize>>>,
    /// Files wait here for a permit, when there is one.
    gate: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
}

impl FakeApp {
    fn answer(&self, prefix: &str, answer: ProviderResult<Vec<u8>>) {
        let mut answers = lock(&self.answers);
        answers.retain(|(known, _)| known != prefix);
        answers.push((prefix.to_string(), answer));
    }

    fn json(&self, prefix: &str, value: Value) {
        self.answer(prefix, Ok(serde_json::to_vec(&value).unwrap()));
    }

    fn manifest(&self, text: &str) {
        let manifest = Manifest::from_toml(text).unwrap();
        self.answer(
            "/.well-known/paapeos/manifest",
            Ok(serde_json::to_vec(&manifest).unwrap()),
        );
    }

    fn seen(&self, prefix: &str) -> Vec<Seen> {
        lock(&self.seen)
            .iter()
            .filter(|seen| seen.path.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn reply(
        &self,
        call: AppCall<'_>,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> ProviderResult<Vec<u8>> {
        assert_eq!(call.endpoint, ENDPOINT);
        lock(&self.seen).push(Seen {
            path: path.to_string(),
            secret: call.secret.map(str::to_string),
            actor: call.actor.map(|a| a.name.clone()),
            person: call.person.map(str::to_string),
            body: body.map(|b| serde_json::from_slice(&b).unwrap()),
        });
        lock(&self.answers)
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix.as_str()))
            .map_or_else(
                || Err(ProviderError::NotFound(format!("{path}: HTTP 404"))),
                |(_, answer)| answer.clone(),
            )
    }
}

/// The protocol's routes, as the HTTP adapter writes them, so the tests
/// read like the wire.
fn path_of(request: AppRequest<'_>) -> (String, Option<Vec<u8>>) {
    let encode = |text: &str| {
        text.bytes()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    char::from(byte).to_string()
                } else {
                    format!("%{byte:02X}")
                }
            })
            .collect::<String>()
    };
    match request {
        AppRequest::Manifest => ("/.well-known/paapeos/manifest".into(), None),
        AppRequest::Screen { screen, item: None } => {
            (format!("/paapeos/v1/screens/{screen}"), None)
        }
        AppRequest::Screen {
            screen,
            item: Some(item),
        } => (
            format!("/paapeos/v1/screens/{screen}?item={}", encode(item)),
            None,
        ),
        AppRequest::Action { action, body } => {
            (format!("/paapeos/v1/actions/{action}"), Some(body.to_vec()))
        }
        AppRequest::Events { after } => {
            (format!("/paapeos/v1/events?after={}", encode(after)), None)
        }
        AppRequest::Search { query, limit } => (
            format!("/paapeos/v1/search?q={}&limit={limit}", encode(query)),
            None,
        ),
    }
}

#[async_trait]
impl AppClient for FakeApp {
    async fn ask(&self, call: AppCall<'_>, request: AppRequest<'_>) -> ProviderResult<Vec<u8>> {
        let (path, body) = path_of(request);
        self.reply(call, &path, body)
    }
    async fn send_file(
        &self,
        call: AppCall<'_>,
        file: FileGoing<'_>,
        pieces: &mut dyn Pieces,
    ) -> ProviderResult<Vec<u8>> {
        let gate = lock(&self.gate).clone();
        if let Some(gate) = gate {
            gate.acquire().await.unwrap().forget();
        }
        let mut sizes = Vec::new();
        while let Some(piece) = pieces.next().await? {
            sizes.push(piece.len());
        }
        lock(&self.files).push(sizes);
        let path = format!("/paapeos/v1/files/{}/{}", file.action, file.param);
        let told = json!({ "type": file.content_type, "length": file.length });
        self.reply(call, &path, Some(serde_json::to_vec(&told).unwrap()))
    }
    async fn picture(&self, call: AppCall<'_>, id: &str, _: usize) -> ProviderResult<Vec<u8>> {
        self.reply(call, &format!("/paapeos/v1/pictures/{id}"), None)
    }
    async fn is_up(
        &self,
        url: &str,
        check: &paapeos_core::apps::HealthCheck,
    ) -> ProviderResult<bool> {
        Ok(lock(&self.statuses).get(url).is_some_and(|status| {
            if check.expect_status.is_empty() {
                (200..300).contains(status)
            } else {
                check.expect_status.contains(status)
            }
        }))
    }
}

struct World {
    store: Arc<MemoryStore>,
    app: Arc<FakeApp>,
    apps: Apps,
    i18n: I18n,
    clock: Arc<ManualClock>,
}

fn operator() -> Principal {
    Principal {
        name: "owner".into(),
        role: Role::Operator,
    }
}

fn viewer() -> Principal {
    Principal {
        name: "guest".into(),
        role: Role::Viewer,
    }
}

async fn world_with(enabled: bool, hosts: &[&str]) -> World {
    let store = Arc::new(MemoryStore::default());
    let app = Arc::new(FakeApp::default());
    let clock = Arc::new(ManualClock::new(1_000_000));
    let finance: SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    let settings = AppsSettings {
        platform: AppPlatform {
            enabled,
            allowed_hosts: hosts.iter().map(|h| (*h).to_string()).collect(),
        },
        sections: SectionCatalog::new(vec![finance]).unwrap(),
        adapters: Vec::new(),
        services: Vec::new(),
        core: "0.10.0".parse().unwrap(),
        limit: Duration::from_secs(2),
        action_limit: ActionLimit {
            burst: 1000,
            window: Duration::from_secs(60),
        },
    };
    let bus = Bus::new(store.clone(), clock.clone(), 1000, 8)
        .await
        .unwrap();
    let apps = Apps::new(store.clone(), store.clone(), clock.clone(), settings)
        .with_client(app.clone())
        .with_events(Arc::new(bus));
    World {
        store,
        app,
        apps,
        i18n: I18n::load().unwrap(),
        clock,
    }
}

async fn world() -> World {
    world_with(true, &["192.0.2.40:8080", "wiki.example.com"]).await
}

impl World {
    fn tx(&self) -> Texts<'_> {
        Texts {
            i18n: &self.i18n,
            lang: Lang::En,
            site: "",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        }
    }

    async fn audit(&self) -> Vec<(String, String)> {
        let mut events = self.store.recent(1000).await.unwrap();
        events.reverse();
        events
            .into_iter()
            .map(|e| (e.action, e.outcome.slug().to_string()))
            .collect()
    }

    async fn events(&self) -> Vec<&'static str> {
        let page: EventPage = self.store.read(0, 1000).await.unwrap();
        page.events.iter().map(|e| e.kind.slug()).collect()
    }

    async fn install_http(&self, grants: Grants) -> Installed {
        self.app.manifest(HTTP);
        self.apps
            .install(
                &operator(),
                InstallRequest {
                    endpoint: Some(format!("{ENDPOINT}/")),
                    grants,
                    ..InstallRequest::default()
                },
            )
            .await
            .unwrap()
    }
}

/// The blocks an app sent for a screen of its own, without the first one,
/// which says whose it is and is the core's (ADR 87).
fn unframed(mut blocks: Vec<Block>) -> Vec<Block> {
    let frame = blocks.remove(0);
    assert!(matches!(frame, Block::Places { .. }), "{frame:?}");
    blocks
}

fn refusal(error: AppError) -> AppRefusal {
    match error {
        AppError::Refused(refusal) => refusal,
        AppError::Unavailable(message) => panic!("unavailable: {message}"),
    }
}

fn link_request() -> InstallRequest {
    InstallRequest {
        manifest: Some(LINK.to_string()),
        ..InstallRequest::default()
    }
}

#[tokio::test]
async fn where_an_apps_index_is_read_from_is_for_operators() {
    let w = world().await;
    let request = IndexedInstall {
        manifest: Manifest::from_toml(LINK).unwrap(),
        origin: Origin {
            index: "home".into(),
            address: "https://index.lan.example.org/index.json?token=k3y".into(),
            digest: "ab".repeat(32),
        },
        endpoint: None,
        service: None,
        disabled: false,
    };
    w.apps.install_indexed(&operator(), request).await.unwrap();
    for (caller, told) in [
        (None, ""),
        (Some(viewer()), ""),
        (Some(operator()), "https://index.lan.example.org/index.json"),
    ] {
        let list = w.apps.list(caller.as_ref()).await.unwrap();
        let detail = w.apps.detail("wiki", caller.as_ref()).await.unwrap();
        for app in [&list[0], &detail.app] {
            assert_eq!(app.origin.as_ref().unwrap().address, told, "{caller:?}");
        }
    }
    // What is kept is the whole address, which is compared.
    let kept = w.apps.every().await.unwrap();
    let kept = &kept[0].origin.as_ref().unwrap().address;
    assert!(kept.ends_with("?token=k3y"));
}

#[tokio::test]
async fn an_operator_installs_a_link_app_audited_and_published() {
    let w = world().await;
    let installed = w.apps.install(&operator(), link_request()).await.unwrap();
    assert!(installed.secret.starts_with(SECRET_PREFIX));
    assert_eq!(installed.secret.len(), SECRET_PREFIX.len() + 64);
    assert!(installed.app.enabled());
    assert_eq!(
        installed.app.grants,
        Grants::default(),
        "nothing is granted unasked"
    );
    assert_eq!(installed.app.installed_by, "owner");
    assert_eq!(
        w.audit().await,
        [
            ("app.install".into(), "requested".into()),
            ("app.install".into(), "succeeded".into())
        ]
    );
    assert_eq!(w.events().await, ["action_ran", "app_installed"]);
    assert_eq!(w.apps.list(Some(&operator())).await.unwrap().len(), 1);
    let detail = w.apps.detail("wiki", Some(&operator())).await.unwrap();
    assert_eq!(detail.manifests.len(), 1);
    // The same id twice is a conflict, recorded.
    let again = refusal(
        w.apps
            .install(&operator(), link_request())
            .await
            .unwrap_err(),
    );
    assert_eq!(
        (again.kind, again.field.as_deref()),
        (AppRefusalKind::Conflict, Some("app.id"))
    );
    assert_eq!(w.audit().await.last().unwrap().1, "refused");
}

#[tokio::test]
async fn only_an_operator_installs_and_only_when_the_platform_is_on() {
    let w = world().await;
    let refused = refusal(w.apps.install(&viewer(), link_request()).await.unwrap_err());
    assert_eq!(refused.kind, AppRefusalKind::Forbidden);
    assert_eq!(w.audit().await, [("app.install".into(), "refused".into())]);
    let off = world_with(false, &[]).await;
    let refused = refusal(
        off.apps
            .install(&operator(), link_request())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.kind, AppRefusalKind::Off);
    assert!(off.apps.list(Some(&operator())).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_link_with_a_health_check_needs_its_host_allowed() {
    let w = world_with(true, &["192.0.2.40:8080"]).await;
    let refused = refusal(
        w.apps
            .install(&operator(), link_request())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.kind, AppRefusalKind::HostNotAllowed);
    assert_eq!(refused.field.as_deref(), Some("entry.url"));
}

#[tokio::test]
async fn an_http_app_is_installed_from_the_manifest_it_serves() {
    let w = world().await;
    let installed = w.install_http(Grants::default()).await;
    assert_eq!(
        installed.app.endpoint.as_deref(),
        Some(ENDPOINT),
        "normalised"
    );
    let fetched = w.app.seen("/.well-known/paapeos/manifest");
    assert_eq!(fetched.len(), 1);
    assert_eq!(
        fetched[0].secret, None,
        "the manifest is asked for without the secret"
    );
}

#[tokio::test]
async fn hostile_install_requests_are_refused_with_the_field() {
    let w = world().await;
    let install = |endpoint: &str, manifest: Option<&str>| InstallRequest {
        endpoint: Some(endpoint.to_string()),
        manifest: manifest.map(str::to_string),
        ..InstallRequest::default()
    };
    let cases = [
        (
            install("http://192.0.2.99:8080", None),
            AppRefusalKind::HostNotAllowed,
            "endpoint",
        ),
        (
            install("file:///etc/passwd", None),
            AppRefusalKind::Invalid,
            "endpoint",
        ),
        (
            install("http://192.0.2.40:8080/?x=1", None),
            AppRefusalKind::Invalid,
            "endpoint",
        ),
        (
            install(ENDPOINT, Some(LINK)),
            AppRefusalKind::Invalid,
            "endpoint",
        ),
    ];
    for (request, kind, field) in cases {
        let refused = refusal(w.apps.install(&operator(), request).await.unwrap_err());
        assert_eq!(
            (refused.kind, refused.field.as_deref()),
            (kind, Some(field))
        );
    }
    // An http manifest given as text is refused: it comes from the app.
    let text = InstallRequest {
        manifest: Some(HTTP.into()),
        ..InstallRequest::default()
    };
    let refused = refusal(w.apps.install(&operator(), text).await.unwrap_err());
    assert_eq!(refused.field.as_deref(), Some("manifest"));
    // A served manifest that breaks a rule names the field.
    let bad = serde_json::to_vec(&json!({"manifest_version": 1, "app": {}})).unwrap();
    w.app.answer("/.well-known/paapeos/manifest", Ok(bad));
    let refused = refusal(
        w.apps
            .install(&operator(), install(ENDPOINT, None))
            .await
            .unwrap_err(),
    );
    assert_eq!(
        (refused.kind, refused.field.as_deref()),
        (AppRefusalKind::Invalid, Some("manifest"))
    );
    // A served manifest for another kind of entry is refused.
    w.app.manifest(LINK);
    let refused = refusal(
        w.apps
            .install(&operator(), install(ENDPOINT, None))
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.field.as_deref(), Some("entry.kind"));
    // An app that does not answer.
    w.app.answer(
        "/.well-known/paapeos/manifest",
        Err(ProviderError::Unreachable("connection refused".into())),
    );
    let refused = refusal(
        w.apps
            .install(&operator(), install(ENDPOINT, None))
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.kind, AppRefusalKind::Unreachable);
    // A grant the manifest does not ask for.
    w.app.manifest(HTTP);
    let greedy = InstallRequest {
        endpoint: Some(ENDPOINT.into()),
        grants: Grants {
            reads: vec![Capability::Vault],
            ..Grants::default()
        },
        ..InstallRequest::default()
    };
    let refused = refusal(w.apps.install(&operator(), greedy).await.unwrap_err());
    assert_eq!(refused.field.as_deref(), Some("grants.reads[0]"));
    // A section this installation does not have.
    w.app
        .manifest(&HTTP.replace("section = \"finance\"", "section = \"games\""));
    let refused = refusal(
        w.apps
            .install(&operator(), install(ENDPOINT, None))
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.field.as_deref(), Some("app.section"));
    assert!(w.apps.list(Some(&operator())).await.unwrap().is_empty());
    assert!(w
        .audit()
        .await
        .iter()
        .all(|(_, outcome)| outcome == "refused"));
}

#[tokio::test]
async fn updates_move_forward_and_never_grant_more() {
    let w = world().await;
    w.install_http(Grants::all(&Manifest::from_toml(HTTP).unwrap()))
        .await;
    let same = refusal(
        w.apps
            .update(&operator(), "personal-finance", UpdateRequest::default())
            .await
            .unwrap_err(),
    );
    assert_eq!(same.kind, AppRefusalKind::Conflict);
    w.app
        .manifest(&HTTP.replace("version = \"1.2.0\"", "version = \"1.1.0\""));
    let older = refusal(
        w.apps
            .update(&operator(), "personal-finance", UpdateRequest::default())
            .await
            .unwrap_err(),
    );
    assert_eq!(older.field.as_deref(), Some("app.version"));
    w.app
        .manifest(&HTTP.replace("Personal finance\"", "Finance\""));
    let changed = refusal(
        w.apps
            .update(&operator(), "personal-finance", UpdateRequest::default())
            .await
            .unwrap_err(),
    );
    assert_eq!(changed.field.as_deref(), Some("app.version"));
    // 1.3.0 no longer asks to read machines: that grant is dropped.
    w.app.manifest(
        &HTTP
            .replace("version = \"1.2.0\"", "version = \"1.3.0\"")
            .replace("reads = [\"machines\"]", ""),
    );
    let updated = w
        .apps
        .update(&operator(), "personal-finance", UpdateRequest::default())
        .await
        .unwrap();
    assert_eq!(updated.manifest.app.version.to_string(), "1.3.0");
    assert!(updated.grants.reads.is_empty());
    assert!(updated.grants.may_run("mark_paid") && updated.grants.notify);
    assert_eq!(updated.revision, 2);
    // The same version with fewer grants changes only the grants.
    let fewer = UpdateRequest {
        grants: Some(Grants::default()),
        ..UpdateRequest::default()
    };
    let narrowed = w
        .apps
        .update(&operator(), "personal-finance", fewer)
        .await
        .unwrap();
    assert_eq!(narrowed.grants, Grants::default());
    assert_eq!(
        w.apps
            .detail("personal-finance", Some(&operator()))
            .await
            .unwrap()
            .manifests
            .len(),
        2
    );
    assert!(w.events().await.contains(&"app_updated"));
    let viewer_update = refusal(
        w.apps
            .update(&viewer(), "personal-finance", UpdateRequest::default())
            .await
            .unwrap_err(),
    );
    assert_eq!(viewer_update.kind, AppRefusalKind::Forbidden);
}

#[tokio::test]
async fn an_app_of_an_index_is_the_indexs_manifest_at_an_address_that_answers_as_it() {
    let w = world().await;
    let origin = |digest: &str| Origin {
        index: "home".into(),
        address: "https://example.org/index.json".into(),
        digest: digest.repeat(32),
    };
    let install = |manifest: &str, endpoint: Option<&str>| IndexedInstall {
        manifest: Manifest::from_toml(manifest).unwrap(),
        origin: origin("ab"),
        endpoint: endpoint.map(str::to_string),
        service: None,
        disabled: false,
    };
    // Something else answers there, or nothing does.
    w.app
        .manifest(&HTTP.replace("id = \"personal-finance\"", "id = \"other\""));
    for (request, field) in [
        (install(HTTP, Some(ENDPOINT)), Some("endpoint")),
        (install(HTTP, None), Some("endpoint")),
        (install(LINK, Some(ENDPOINT)), Some("endpoint")),
        (install(HTTP, Some("http://192.0.2.99")), Some("endpoint")),
    ] {
        let refused = w.apps.install_indexed(&operator(), request).await;
        assert_eq!(refusal(refused.unwrap_err()).field.as_deref(), field);
    }
    let seen = w.apps.install_indexed(&viewer(), install(LINK, None)).await;
    assert_eq!(
        refusal(seen.unwrap_err()).kind,
        AppRefusalKind::Forbidden,
        "only an operator installs"
    );
    assert!(w.apps.every().await.unwrap().is_empty());
    // It runs an older version: the manifest kept is the index's.
    w.app
        .manifest(&HTTP.replace("version = \"1.2.0\"", "version = \"1.1.0\""));
    let request = install(HTTP, Some(ENDPOINT));
    let installed = w.apps.install_indexed(&operator(), request).await.unwrap();
    assert_eq!(installed.app.manifest, Manifest::from_toml(HTTP).unwrap());
    assert_eq!(installed.app.grants, Grants::default());
    assert_eq!(installed.app.origin, Some(origin("ab")));

    // Only that index, at that address, updates it.
    let next = HTTP.replace("version = \"1.2.0\"", "version = \"1.3.0\"");
    let next = Manifest::from_toml(&next).unwrap();
    let elsewhere = Origin {
        address: "https://other.example.org/index.json".into(),
        ..origin("cd")
    };
    let id = "personal-finance";
    let refused = w
        .apps
        .update_indexed(&operator(), id, next.clone(), elsewhere)
        .await;
    assert_eq!(refusal(refused.unwrap_err()).kind, AppRefusalKind::Conflict);
    let updated = w
        .apps
        .update_indexed(&operator(), id, next, origin("cd"))
        .await
        .unwrap();
    assert_eq!(updated.origin, Some(origin("cd")));
    assert_eq!(updated.revision, 2);
}

#[tokio::test]
async fn enable_disable_and_remove_are_audited_and_published() {
    let w = world().await;
    w.apps.install(&operator(), link_request()).await.unwrap();
    let again = refusal(
        w.apps
            .set_enabled(&operator(), "wiki", true)
            .await
            .unwrap_err(),
    );
    assert_eq!(again.kind, AppRefusalKind::Conflict);
    let disabled = w
        .apps
        .set_enabled(&operator(), "wiki", false)
        .await
        .unwrap();
    assert!(!disabled.enabled());
    w.apps.set_enabled(&operator(), "wiki", true).await.unwrap();
    w.apps.remove(&operator(), "wiki").await.unwrap();
    let gone = refusal(w.apps.remove(&operator(), "wiki").await.unwrap_err());
    assert_eq!(gone.kind, AppRefusalKind::NotFound);
    let hostile = refusal(
        w.apps
            .remove(&operator(), "../../etc/passwd")
            .await
            .unwrap_err(),
    );
    assert_eq!(hostile.kind, AppRefusalKind::NotFound);
    let actions: Vec<String> = w
        .audit()
        .await
        .into_iter()
        .map(|(a, o)| format!("{a} {o}"))
        .collect();
    assert!(actions.contains(&"app.disable succeeded".to_string()));
    assert!(actions.contains(&"app.enable succeeded".to_string()));
    assert!(actions.contains(&"app.remove succeeded".to_string()));
    let events = w.events().await;
    assert_eq!(
        events.iter().filter(|e| **e == "app_state_changed").count(),
        2
    );
    assert!(events.contains(&"app_removed"));
}

fn bills_screen() -> Value {
    json!({"module": "vault", "blocks": [
        {"type": "hero", "eyebrow": "Dec", "headline": "Two bills", "health": "degraded", "facts": []},
        {"type": "cards", "title": "c", "style": "panel", "cards": []},
        {"type": "table", "title": "Due", "note": null,
         "columns": [{"label": "Bill", "numeric": false}],
         "rows": [[{"type": "link", "text": "Power", "url": "javascript:alert(1)"}]]}
    ]})
}

/// The app is told who asks and may answer with that person's own things:
/// what it answered one person is never shown to another.
#[tokio::test]
async fn an_app_screen_is_kept_for_who_asked() {
    fn headline(screen: &Screen) -> &str {
        let Block::Hero { headline, .. } = &screen.blocks[1] else {
            panic!("a hero")
        };
        headline
    }
    let w = world().await;
    w.install_http(Grants::default()).await;
    let says = |text: &str| {
        w.app.json(
            "/paapeos/v1/screens/bills",
            json!({"blocks": [{"type": "hero", "eyebrow": "", "headline": text,
                               "health": "up", "facts": []}]}),
        );
    };
    let ana = Principal {
        name: "ana".into(),
        role: Role::Viewer,
    };
    let ana_as_operator = Principal {
        role: Role::Operator,
        ..ana.clone()
    };
    let rui = Principal {
        name: "rui".into(),
        role: Role::Viewer,
    };
    let bills = |who: Option<Principal>| {
        let apps = &w.apps;
        let tx = w.tx();
        async move {
            let tx = Texts {
                caller: who.as_ref(),
                ..tx
            };
            let screen = apps.screen("personal-finance", "bills", None, &tx).await;
            screen.unwrap()
        }
    };

    says("Ana's bills");
    assert_eq!(headline(&bills(Some(ana.clone())).await), "Ana's bills");
    says("Rui's bills");
    assert_eq!(headline(&bills(Some(rui.clone())).await), "Rui's bills");
    says("Everything");
    assert_eq!(headline(&bills(Some(ana_as_operator)).await), "Everything");
    says("Nobody's bills");
    assert_eq!(headline(&bills(None).await), "Nobody's bills");

    // Each is still reused for the widget's refresh_seconds.
    says("asked again");
    assert_eq!(headline(&bills(Some(ana)).await), "Ana's bills");
    assert_eq!(headline(&bills(Some(rui)).await), "Rui's bills");
    let asked: Vec<_> = w
        .app
        .seen("/paapeos/v1/screens/bills")
        .into_iter()
        .map(|seen| seen.actor)
        .collect();
    assert_eq!(
        asked,
        [
            Some("ana".into()),
            Some("rui".into()),
            Some("ana".into()),
            None
        ]
    );
}

#[tokio::test]
async fn an_app_screen_is_read_as_untrusted_data() {
    let w = world().await;
    let installed = w.install_http(Grants::default()).await;
    w.app.json("/paapeos/v1/screens/bills", bills_screen());
    let screen = w
        .apps
        .screen("personal-finance", "bills", None, &w.tx())
        .await
        .unwrap();
    assert_eq!(screen.module, Module::Apps, "the core sets the module");
    assert_eq!(screen.title, "Bills", "the manifest's title, without one");
    let blocks = unframed(screen.blocks);
    assert_eq!(blocks.len(), 2, "cards are not declared for this widget");
    let Block::Table { rows, .. } = &blocks[1] else {
        panic!("a table")
    };
    assert_eq!(rows[0][0], Cell::text("Power"));
    let call = &w.app.seen("/paapeos/v1/screens/bills")[0];
    assert_eq!(call.secret.as_deref(), Some(installed.secret.as_str()));
    // Reused for the widget's refresh_seconds.
    w.apps
        .screen("personal-finance", "bills", None, &w.tx())
        .await
        .unwrap();
    assert_eq!(w.app.seen("/paapeos/v1/screens/bills").len(), 1);
    let unknown = refusal(
        w.apps
            .screen("personal-finance", "secrets", None, &w.tx())
            .await
            .unwrap_err(),
    );
    assert_eq!(unknown.kind, AppRefusalKind::NotFound);
    // Garbage from the app is a failure of that widget only.
    w.app.answer(
        "/paapeos/v1/screens/budget",
        Ok(b"<html>pwned</html>".to_vec()),
    );
    let broken = refusal(
        w.apps
            .screen("personal-finance", "budget", None, &w.tx())
            .await
            .unwrap_err(),
    );
    assert_eq!(broken.kind, AppRefusalKind::Unreachable);
    w.apps
        .set_enabled(&operator(), "personal-finance", false)
        .await
        .unwrap();
    let disabled = refusal(
        w.apps
            .screen("personal-finance", "bills", None, &w.tx())
            .await
            .unwrap_err(),
    );
    assert_eq!(disabled.kind, AppRefusalKind::Disabled);
}

#[tokio::test]
async fn a_screen_can_give_its_own_title() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    w.app.json(
        "/paapeos/v1/screens/bills",
        json!({ "title": "  Add account  ", "blocks": [] }),
    );
    let screen = w
        .apps
        .screen("personal-finance", "bills", None, &w.tx())
        .await
        .unwrap();
    assert_eq!(screen.title, "Add account");
    // A detail of the same widget gives its own, and not the manifest's.
    lock(&w.apps.screens).clear();
    w.app.json(
        "/paapeos/v1/screens/bills",
        json!({ "title": "Add account", "blocks": [] }),
    );
    let detail = w
        .apps
        .place_screen(("personal-finance", "bills", Some("p-7")), &w.tx())
        .await
        .unwrap();
    assert_eq!(detail.title, "Add account");
    // Without a title of its own, the widget's manifest title stands.
    lock(&w.apps.screens).clear();
    w.app
        .json("/paapeos/v1/screens/bills", json!({ "blocks": [] }));
    let plain = w
        .apps
        .screen("personal-finance", "bills", None, &w.tx())
        .await
        .unwrap();
    assert_eq!(plain.title, "Bills");
}

#[tokio::test]
async fn a_host_taken_out_of_the_list_is_not_contacted_again() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    let narrowed = world_with(true, &[]).await;
    // The same records, read by a server whose list no longer has the host.
    let record = w
        .store
        .app(&AppId::new("personal-finance").unwrap())
        .await
        .unwrap()
        .unwrap();
    narrowed.store.put_app(record, None).await.unwrap();
    narrowed
        .app
        .json("/paapeos/v1/screens/bills", bills_screen());
    let refused = refusal(
        narrowed
            .apps
            .screen("personal-finance", "bills", None, &narrowed.tx())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.kind, AppRefusalKind::Unreachable);
    assert!(narrowed.app.seen("/").is_empty());
}

#[tokio::test]
async fn a_section_lists_its_apps_and_survives_a_failing_widget() {
    let w = world().await;
    let empty = w.apps.section_screen("finance", &w.tx()).await.unwrap();
    assert!(
        matches!(&empty.blocks[0], Block::Notice { text, .. } if text == "No app is installed in this section.")
    );
    w.install_http(Grants::default()).await;
    w.app.answer(
        "/paapeos/v1/screens/budget",
        Err(ProviderError::Timeout("slow".into())),
    );
    let screen = w.apps.section_screen("finance", &w.tx()).await.unwrap();
    assert_eq!(screen.title, "Finance");
    let Block::Cards { cards, .. } = &screen.blocks[0] else {
        panic!("cards")
    };
    assert_eq!(cards[0].title, "Personal finance");
    assert_eq!(cards[0].target, None, "it has no places");
    // A screen of its own that no bar holds is listed, whose it is under it.
    let Block::Cards { cards, .. } = &screen.blocks[1] else {
        panic!("cards")
    };
    assert_eq!((cards.len(), cards[0].title.as_str()), (1, "Bills"));
    assert_eq!(cards[0].subtitle.as_deref(), Some("Personal finance"));
    assert!(
        matches!(&cards[0].target, Some(Target::AppScreen { screen, .. }) if screen == "bills")
    );
    assert!(matches!(
        &screen.blocks[2],
        Block::Notice {
            tone: Tone::Failed,
            ..
        }
    ));
    let pt = Texts {
        lang: Lang::Pt,
        ..w.tx()
    };
    assert_eq!(
        w.apps.section_screen("finance", &pt).await.unwrap().title,
        "Finanças"
    );
    assert!(w.apps.section_screen("nowhere", &w.tx()).await.is_err());
    let media = w.apps.section_screen("media", &w.tx()).await.unwrap();
    assert_eq!(media.module, Module::Media);
}

fn params(value: Value) -> Map<String, Value> {
    serde_json::from_value::<ActionRequest>(json!({ "params": value }))
        .unwrap()
        .params
}

#[tokio::test]
async fn actions_need_a_grant_valid_params_and_are_audited_around_the_call() {
    let w = world().await;
    w.install_http(Grants {
        actions: vec![LocalId::new("archive").unwrap()],
        ..Grants::default()
    })
    .await;
    let run = |action: &'static str, value: Value| {
        let apps = &w.apps;
        async move {
            apps.run_action(
                &Asker::nobody(),
                &operator(),
                "personal-finance",
                action,
                params(value),
                "en",
            )
            .await
        }
    };
    let not_granted = refusal(
        run("mark_paid", json!({"bill": "power"}))
            .await
            .unwrap_err(),
    );
    assert_eq!(not_granted.kind, AppRefusalKind::NotGranted);
    let unknown = refusal(run("drop_tables", json!({})).await.unwrap_err());
    assert_eq!(unknown.kind, AppRefusalKind::NotFound);
    for (value, field) in [
        (json!({}), "params.month"),
        (json!({"month": "next"}), "params.month"),
        (json!({"month": "current", "admin": true}), "params.admin"),
        (json!({"month": 3}), "params.month"),
        (
            json!({"month": "current", "note": "x\u{0000}"}),
            "params.note",
        ),
    ] {
        let refused = refusal(run("archive", value).await.unwrap_err());
        assert_eq!(
            (refused.kind, refused.field.as_deref()),
            (AppRefusalKind::Invalid, Some(field))
        );
    }
    assert!(
        w.app.seen("/paapeos/v1/actions").is_empty(),
        "nothing refused reached the app"
    );
    w.app.json(
        "/paapeos/v1/actions/archive",
        json!({"outcome": "succeeded", "message": "Archived.\u{1b}[2J"}),
    );
    let done = run(
        "archive",
        json!({"month": "current", "note": "card number 1234"}),
    )
    .await
    .unwrap();
    assert_eq!(done.event.outcome, AuditOutcome::Succeeded);
    assert_eq!(done.event.action, "app.personal-finance.month.archive");
    assert_eq!(done.event.target, "current");
    assert_eq!(done.message.as_deref(), Some("Archived. [2J"));
    let call = &w.app.seen("/paapeos/v1/actions/archive")[0];
    assert_eq!(call.actor.as_deref(), Some("owner"));
    assert_eq!(
        call.body.as_ref().unwrap()["params"]["note"],
        "card number 1234"
    );
    let audit = w.audit().await;
    let tail: Vec<&str> = audit[audit.len() - 2..]
        .iter()
        .map(|(_, o)| o.as_str())
        .collect();
    assert_eq!(tail, ["requested", "succeeded"]);
    assert!(
        !format!("{:?}", w.store.recent(100).await.unwrap()).contains("1234"),
        "a param marked audited = false is not stored"
    );
    // An answer that is not an outcome is a failure, recorded as such.
    w.app.answer(
        "/paapeos/v1/actions/archive",
        Ok(b"{\"outcome\": \"maybe\"}".to_vec()),
    );
    let failed = run("archive", json!({"month": "previous"})).await.unwrap();
    assert!(matches!(failed.event.outcome, AuditOutcome::Failed(_)));
    w.app.answer(
        "/paapeos/v1/actions/archive",
        Err(ProviderError::Timeout("slow".into())),
    );
    let failed = run("archive", json!({"month": "previous"})).await.unwrap();
    assert!(matches!(failed.event.outcome, AuditOutcome::Failed(_)));
    let as_viewer = w
        .apps
        .run_action(
            &Asker::nobody(),
            &viewer(),
            "personal-finance",
            "archive",
            params(json!({"month": "current"})),
            "en",
        )
        .await;
    assert_eq!(
        refusal(as_viewer.unwrap_err()).kind,
        AppRefusalKind::Forbidden
    );
}

#[tokio::test]
async fn an_app_reads_back_only_what_it_was_granted() {
    let w = world().await;
    let installed = w
        .install_http(Grants {
            reads: vec![Capability::Machines],
            ..Grants::default()
        })
        .await;
    let id = w
        .apps
        .authorize_read(&installed.secret, Capability::Machines)
        .await
        .unwrap();
    assert_eq!(id.as_str(), "personal-finance");
    let other = refusal(
        w.apps
            .authorize_read(&installed.secret, Capability::Vault)
            .await
            .unwrap_err(),
    );
    assert_eq!(other.kind, AppRefusalKind::NotGranted);
    let stranger = refusal(
        w.apps
            .authorize_read("paapeos_app_guess", Capability::Machines)
            .await
            .unwrap_err(),
    );
    assert_eq!(stranger.kind, AppRefusalKind::Forbidden);
    w.apps
        .set_enabled(&operator(), "personal-finance", false)
        .await
        .unwrap();
    let disabled = refusal(
        w.apps
            .authorize_read(&installed.secret, Capability::Machines)
            .await
            .unwrap_err(),
    );
    assert_eq!(disabled.kind, AppRefusalKind::Disabled);
}

#[tokio::test]
async fn time_checks_health_and_reads_declared_events_once() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    lock(&w.app.statuses).insert(format!("{ENDPOINT}/paapeos/v1/health"), 200);
    w.app.json("/paapeos/v1/events", json!({"events": [
        {"id": "bill_due", "key": "power", "text": "Power is due.", "url": "https://finance.example.com/b", "resolved": false},
        {"id": "undeclared", "key": "x", "text": "dropped"},
        {"id": "bill_due", "key": "gas", "text": "Gas", "url": "javascript:alert(1)"},
        "garbage"
    ], "next": "c-2"}));
    let tick = w.apps.tick().await.unwrap();
    assert_eq!((tick.checked, tick.changed, tick.events), (1, 1, 2));
    let app = w
        .apps
        .detail("personal-finance", Some(&operator()))
        .await
        .unwrap()
        .app;
    assert_eq!(app.health, Some(Health::Up));
    assert_eq!(app.events_cursor.as_deref(), Some("c-2"));
    let page = w.store.read(0, 100).await.unwrap();
    let app_events: Vec<&EventKind> = page
        .events
        .iter()
        .map(|e| &e.kind)
        .filter(|k| matches!(k, EventKind::AppEvent { .. }))
        .collect();
    assert!(
        matches!(app_events[1], EventKind::AppEvent { url: None, .. }),
        "a script address is dropped"
    );
    // Not due yet: nothing is asked.
    let calls = w.app.seen("/paapeos/v1/events").len();
    assert_eq!(w.apps.tick().await.unwrap(), AppsTick::default());
    assert_eq!(w.app.seen("/paapeos/v1/events").len(), calls);
    // A minute later the app is down and the cursor is sent back.
    w.clock.advance(61);
    lock(&w.app.statuses).clear();
    let tick = w.apps.tick().await.unwrap();
    assert_eq!(tick.changed, 1);
    let asked = w.app.seen("/paapeos/v1/events");
    assert_eq!(asked.last().unwrap().path, "/paapeos/v1/events?after=c-2");
    assert!(
        w.events()
            .await
            .iter()
            .filter(|e| **e == "health_changed")
            .count()
            == 2
    );
}

#[tokio::test]
async fn search_keeps_only_declared_and_safe_results() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    w.app.json(
        "/paapeos/v1/search",
        json!({"results": [
            {"kind": "bill", "title": "Power", "url": "https://finance.example.com/p"},
            {"kind": "bill", "title": "Gas", "url": "javascript:x", "screen": "bills", "item": "gas-7"},
            {"kind": "password", "title": "nope"},
            {"kind": "account", "title": "Checking", "screen": "not_a_screen"}
        ]}),
    );
    let results = w.apps.search("po wer&x", &w.tx()).await.unwrap();
    assert_eq!(results.hits.len(), 3);
    assert_eq!(results.hits[1].url, None);
    assert_eq!(
        results.hits[1].screen.as_ref().map(LocalId::as_str),
        Some("bills")
    );
    assert_eq!(
        results.hits[1].target,
        Some(Target::AppScreen {
            app: "personal-finance".into(),
            screen: "bills".into(),
            item: Some("gas-7".into()),
        })
    );
    assert_eq!(results.hits[2].screen, None);
    assert_eq!(results.hits[2].target, None);
    assert_eq!(
        w.app.seen("/paapeos/v1/search")[0].path,
        "/paapeos/v1/search?q=po%20wer%26x&limit=10"
    );
    assert!(
        w.apps.search("x", &w.tx()).await.unwrap().hits.is_empty(),
        "shorter than min_query"
    );
    assert!(w.apps.search("", &w.tx()).await.is_err());
    assert!(w.apps.search(&"x".repeat(101), &w.tx()).await.is_err());
}

/// An audit log that cannot be written.
struct NoAudit;

#[async_trait]
impl AuditLog for NoAudit {
    async fn record(&self, _: AuditEvent) -> ProviderResult<()> {
        Err(ProviderError::Unreachable("disk full".into()))
    }
    async fn recent(&self, _: usize) -> ProviderResult<Vec<AuditEvent>> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn nothing_is_installed_when_the_request_cannot_be_audited() {
    let w = world().await;
    let apps = Apps::new(
        w.store.clone(),
        Arc::new(NoAudit),
        w.clock.clone(),
        w.apps.settings.clone(),
    );
    let error = apps.install(&operator(), link_request()).await.unwrap_err();
    assert!(matches!(error, AppError::Unavailable(_)));
    assert!(apps.list(Some(&operator())).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_operator_narrows_grants_without_the_app_or_the_installation() {
    let w = world().await;
    w.install_http(Grants::all(&Manifest::from_toml(HTTP).unwrap()))
        .await;
    // The app now serves an older version, and then nothing at all.
    w.app
        .manifest(&HTTP.replace("version = \"1.2.0\"", "version = \"1.0.0\""));
    w.app.answer(
        "/.well-known/paapeos/manifest",
        Err(ProviderError::Unreachable("connection refused".into())),
    );
    let fetched = w.app.seen("/.well-known/paapeos/manifest").len();
    let narrower = Grants {
        actions: vec![LocalId::new("archive").unwrap()],
        ..Grants::default()
    };
    let updated = w
        .apps
        .update(
            &operator(),
            "personal-finance",
            UpdateRequest {
                grants: Some(narrower.clone()),
                ..UpdateRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.grants, narrower);
    assert_eq!(updated.manifest.app.version.to_string(), "1.2.0");
    assert_eq!(
        w.app.seen("/.well-known/paapeos/manifest").len(),
        fetched,
        "a grants-only update does not ask the app"
    );
    // The same record on a server whose section and platform are gone.
    let changed = world_with(false, &[]).await;
    let record = w
        .store
        .app(&AppId::new("personal-finance").unwrap())
        .await
        .unwrap()
        .unwrap();
    changed.store.put_app(record, None).await.unwrap();
    let revoked = changed
        .apps
        .update(
            &operator(),
            "personal-finance",
            UpdateRequest {
                grants: Some(Grants::default()),
                ..UpdateRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(revoked.grants, Grants::default());
    // Grants beyond what the manifest asks are still refused.
    let greedy = Grants {
        reads: vec![Capability::Vault],
        ..Grants::default()
    };
    let refused = refusal(
        w.apps
            .update(
                &operator(),
                "personal-finance",
                UpdateRequest {
                    grants: Some(greedy),
                    ..UpdateRequest::default()
                },
            )
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.field.as_deref(), Some("grants.reads[0]"));
}

#[tokio::test]
async fn an_update_contacts_no_host_that_left_the_list() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    let narrowed = world_with(true, &[]).await;
    let record = w
        .store
        .app(&AppId::new("personal-finance").unwrap())
        .await
        .unwrap()
        .unwrap();
    narrowed.store.put_app(record, None).await.unwrap();
    narrowed
        .app
        .manifest(&HTTP.replace("version = \"1.2.0\"", "version = \"1.3.0\""));
    let refused = refusal(
        narrowed
            .apps
            .update(&operator(), "personal-finance", UpdateRequest::default())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused.kind, AppRefusalKind::HostNotAllowed);
    assert!(
        narrowed.app.seen("/").is_empty(),
        "nothing was asked of the host"
    );
    let kept = narrowed
        .apps
        .detail("personal-finance", Some(&operator()))
        .await
        .unwrap();
    assert_eq!(kept.app.manifest.app.version.to_string(), "1.2.0");
}

#[tokio::test]
async fn events_without_a_cursor_that_moves_are_not_published_again_and_again() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    lock(&w.app.statuses).insert(format!("{ENDPOINT}/paapeos/v1/health"), 200);
    let page = |next: Value| json!({"events": [{"id": "bill_due", "key": "power", "text": "Power is due."}], "next": next});
    let published = |w: &World| {
        let store = w.store.clone();
        async move {
            store
                .read(0, 1000)
                .await
                .unwrap()
                .events
                .iter()
                .filter(|e| matches!(e.kind, EventKind::AppEvent { .. }))
                .count()
        }
    };
    for next in [
        Value::Null,
        json!("c".repeat(CURSOR_MAX + 1)),
        json!("bad\ncursor"),
    ] {
        w.app.json("/paapeos/v1/events", page(next));
        for _ in 0..3 {
            w.apps.tick().await.unwrap();
            w.clock.advance(EVENTS_INTERVAL + 1);
        }
        assert_eq!(
            published(&w).await,
            0,
            "a page without a usable cursor is not published"
        );
    }
    // A long cursor within the limit is kept, and the same cursor again
    // with events is not published twice.
    w.app
        .json("/paapeos/v1/events", page(json!("c".repeat(CURSOR_MAX))));
    for _ in 0..3 {
        w.apps.tick().await.unwrap();
        w.clock.advance(EVENTS_INTERVAL + 1);
    }
    assert_eq!(published(&w).await, 1);
}

/// An audit log that takes `requested` records and refuses outcomes.
struct OutcomesFail(MemoryStore);

#[async_trait]
impl AuditLog for OutcomesFail {
    async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
        if event.outcome == AuditOutcome::Requested {
            self.0.record(event).await
        } else {
            Err(ProviderError::Unreachable("disk full".into()))
        }
    }
    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        self.0.recent(limit).await
    }
}

#[tokio::test]
async fn a_change_whose_outcome_cannot_be_recorded_is_undone() {
    let w = world().await;
    let apps = Apps::new(
        w.store.clone(),
        Arc::new(OutcomesFail(MemoryStore::default())),
        w.clock.clone(),
        w.apps.settings.clone(),
    );
    let error = apps.install(&operator(), link_request()).await.unwrap_err();
    assert!(
        matches!(&error, AppError::Unavailable(m) if m.contains("undone")),
        "{error:?}"
    );
    assert!(
        w.apps.list(Some(&operator())).await.unwrap().is_empty(),
        "nothing stays installed unaudited"
    );
    w.apps.install(&operator(), link_request()).await.unwrap();
    let error = apps
        .set_enabled(&operator(), "wiki", false)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, AppError::Unavailable(m) if m.contains("undone")),
        "{error:?}"
    );
    assert!(w
        .apps
        .detail("wiki", Some(&operator()))
        .await
        .unwrap()
        .app
        .enabled());
    let narrower = UpdateRequest {
        grants: Some(Grants {
            notify: false,
            ..Grants::default()
        }),
        ..UpdateRequest::default()
    };
    // The link app has no grants to change: refused, recorded as refused
    // (which this log cannot do), and nothing changed.
    assert!(apps.update(&operator(), "wiki", narrower).await.is_err());
    assert!(apps.remove(&operator(), "wiki").await.is_err());
    assert_eq!(
        w.apps.list(Some(&operator())).await.unwrap().len(),
        1,
        "the removal was undone"
    );
}

fn member() -> Principal {
    Principal {
        name: "kid".into(),
        role: Role::Member,
    }
}

/// A world whose `finance` section is shown to members (ADR 22).
async fn household() -> World {
    let mut w = world().await;
    let finance: SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\naudience = \"member\"\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    w.apps.settings.sections = SectionCatalog::new(vec![finance]).unwrap();
    w
}

/// The apps a section shows, without the rows of their own screens.
fn cards_of(screen: &Screen) -> Vec<String> {
    screen
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Cards { cards, style, .. } if *style != CardStyle::Row => {
                Some(cards.iter().map(|card| card.title.clone()))
            }
            _ => None,
        })
        .flatten()
        .collect()
}

#[tokio::test]
async fn an_app_for_operators_vanishes_from_sections_search_and_screens_for_a_member() {
    let w = household().await;
    // An http app for operators, with a search and a screen...
    w.app.manifest(&HTTP.replace(
        "section = \"finance\"",
        "section = \"finance\"\naudience = \"operator\"",
    ));
    w.apps
        .install(
            &operator(),
            InstallRequest {
                endpoint: Some(format!("{ENDPOINT}/")),
                ..InstallRequest::default()
            },
        )
        .await
        .unwrap();
    // ...and a link for the household, in the same section.
    let household = LINK
        .replace(
            "section = \"apps\"",
            "section = \"finance\"\naudience = \"member\"",
        )
        .replace("id = \"wiki\"", "id = \"chores\"")
        .replace("name = \"Wiki\"", "name = \"Chores\"");
    w.apps
        .install(
            &operator(),
            InstallRequest {
                manifest: Some(household),
                ..InstallRequest::default()
            },
        )
        .await
        .unwrap();
    w.app.json(
        "/paapeos/v1/search",
        json!({"results": [{"kind": "bill", "title": "Power", "url": "https://finance.example.com/p"}]}),
    );
    let (kid, guest, owner) = (member(), viewer(), operator());
    let as_ = |who| Texts {
        caller: Some(who),
        asker: &paapeos_core::people::NOBODY,
        ..w.tx()
    };

    // The member sees the section and the household's app, nothing else.
    let screen = w.apps.section_screen("finance", &as_(&kid)).await.unwrap();
    assert_eq!(cards_of(&screen), vec!["Chores".to_string()]);
    let searches = w.app.seen("/paapeos/v1/search").len();
    let found = w.apps.search("power", &as_(&kid)).await.unwrap();
    assert!(found.hits.is_empty() && found.failed.is_empty());
    assert_eq!(
        w.app.seen("/paapeos/v1/search").len(),
        searches,
        "an app a member may not see is not even asked"
    );
    let hidden = refusal(
        w.apps
            .screen("personal-finance", "budget", None, &as_(&kid))
            .await
            .unwrap_err(),
    );
    assert_eq!(hidden.kind, AppRefusalKind::NotFound);
    // A built-in module's section is for viewers.
    let media = refusal(
        w.apps
            .section_screen("media", &as_(&kid))
            .await
            .unwrap_err(),
    );
    assert_eq!(media.kind, AppRefusalKind::NotFound);

    // A viewer is not an operator either.
    let screen = w
        .apps
        .section_screen("finance", &as_(&guest))
        .await
        .unwrap();
    assert_eq!(cards_of(&screen), vec!["Chores".to_string()]);
    assert!(w
        .apps
        .search("power", &as_(&guest))
        .await
        .unwrap()
        .hits
        .is_empty());

    // The operator sees both, and the search answers.
    let screen = w
        .apps
        .section_screen("finance", &as_(&owner))
        .await
        .unwrap();
    assert_eq!(cards_of(&screen).len(), 2);
    assert_eq!(
        w.apps
            .search("power", &as_(&owner))
            .await
            .unwrap()
            .hits
            .len(),
        1
    );
}

/// The apps of `w` as `who` has them under `rules`.
fn ruled(w: &World, rules: &str, who: &Principal) -> Apps {
    let policy: paapeos_core::access::AccessPolicy = toml::from_str(rules).unwrap();
    let subject = Subject::person(who);
    w.apps.viewed(&Visible::new(&policy, &subject))
}

#[tokio::test]
async fn an_app_hidden_by_a_rule_is_in_no_list_search_or_action() {
    let w = world().await;
    let manifest = Manifest::from_toml(HTTP).unwrap();
    let action = manifest.actions[0].id.as_str().to_string();
    let grants = Grants {
        actions: vec![manifest.actions[0].id.clone()],
        ..Grants::default()
    };
    w.install_http(grants).await;
    w.app.json(
        "/paapeos/v1/search",
        json!({"results": [{"kind": "bill", "title": "Power", "url": "https://finance.example.com/p"}]}),
    );
    let id = "personal-finance";
    let (owner, guest) = (operator(), viewer());
    let as_ = |who| Texts {
        caller: Some(who),
        asker: &paapeos_core::people::NOBODY,
        ..w.tx()
    };
    let calls = w.app.seen("/").len();

    // For somebody else: also an operator does not see it.
    let hidden = ruled(
        &w,
        "[apps.personal-finance.people]\nana = \"operate\"\n",
        &owner,
    );
    assert!(hidden.list(Some(&owner)).await.unwrap().is_empty());
    assert!(hidden.operable().await.unwrap().is_empty());
    assert!(hidden
        .search("power", &as_(&owner))
        .await
        .unwrap()
        .hits
        .is_empty());
    let section = hidden
        .section_screen("finance", &as_(&owner))
        .await
        .unwrap();
    assert!(cards_of(&section).is_empty());
    for error in [
        hidden.detail(id, Some(&owner)).await.unwrap_err(),
        hidden
            .screen(id, "budget", None, &as_(&owner))
            .await
            .unwrap_err(),
        hidden
            .run_action(&Asker::nobody(), &owner, id, &action, Map::new(), "en")
            .await
            .unwrap_err(),
    ] {
        let refusal = refusal(error);
        assert_eq!(refusal.kind, AppRefusalKind::NotFound);
        assert_eq!(refusal.message, format!("no app \"{id}\" is installed"));
    }
    assert_eq!(w.app.seen("/").len(), calls, "it was not even asked");

    // Known by name: listed without its address, and nothing it holds.
    let known = ruled(
        &w,
        "[apps.personal-finance]\nhousehold = \"discover\"\n",
        &guest,
    );
    let list = known.list(Some(&guest)).await.unwrap();
    assert_eq!((list.len(), &list[0].endpoint), (1, &None));
    assert!(known.detail(id, Some(&guest)).await.is_err());
    assert!(known
        .search("power", &as_(&guest))
        .await
        .unwrap()
        .hits
        .is_empty());
    let section = known.section_screen("finance", &as_(&guest)).await.unwrap();
    assert_eq!(cards_of(&section).len(), 1);
    assert_eq!(w.app.seen("/").len(), calls);

    // Read without operate: an operator reads it and does not act on it.
    let read = ruled(
        &w,
        "[apps.personal-finance]\nhousehold = \"read\"\n",
        &owner,
    );
    assert_eq!(
        read.search("power", &as_(&owner)).await.unwrap().hits.len(),
        1
    );
    assert!(read.operable().await.unwrap().is_empty());
    let refused = read
        .run_action(&Asker::nobody(), &owner, id, &action, Map::new(), "en")
        .await
        .unwrap_err();
    assert_eq!(refusal(refused).kind, AppRefusalKind::Forbidden);
}

/// `operate` on an app is its actions, for whom the rule names and for that
/// app: changing the app itself stays the operators'.
#[tokio::test]
async fn a_rule_says_who_runs_the_actions_of_an_app() {
    let w = world().await;
    w.install_http(Grants {
        actions: vec![LocalId::new("archive").unwrap()],
        ..Grants::default()
    })
    .await;
    w.app.json(
        "/paapeos/v1/actions/archive",
        json!({ "outcome": "succeeded" }),
    );
    let link = InstallRequest {
        manifest: Some(LINK.into()),
        ..InstallRequest::default()
    };
    w.apps.install(&operator(), link).await.unwrap();
    let id = "personal-finance";
    let rules = "[apps.personal-finance.people]\n\
         bo = \"operate\"\nvi = \"operate\"\ncy = \"read\"\nop = \"read\"\nzoe = \"none\"\n";
    let calls = || w.app.seen("/paapeos/v1/actions/archive").len();
    let (forbidden, absent) = (AppRefusalKind::Forbidden, AppRefusalKind::NotFound);
    for (name, role, refused) in [
        ("bo", Role::Member, None),
        ("vi", Role::Viewer, None),
        ("cy", Role::Member, Some(forbidden)),
        ("op", Role::Operator, Some(forbidden)),
        ("zoe", Role::Member, Some(forbidden)),
        ("zoe", Role::Operator, Some(absent)),
        ("di", Role::Member, Some(forbidden)),
    ] {
        let who = Principal {
            name: name.into(),
            role,
        };
        let apps = ruled(&w, rules, &who);
        let before = calls();
        let ran = apps
            .run_action(
                &Asker::nobody(),
                &who,
                id,
                "archive",
                params(json!({"month": "current"})),
                "en",
            )
            .await;
        assert_eq!(
            ran.err().map(|e| refusal(e).kind),
            refused,
            "{name} {role:?}"
        );
        assert_eq!(calls() - before, usize::from(refused.is_none()), "{name}");
        if role.may_act() {
            continue;
        }
        // Not one the operator never granted the app, nor another app's,
        // nor the app itself.
        let other = apps
            .run_action(
                &Asker::nobody(),
                &who,
                "wiki",
                "archive",
                params(json!({"month": "current"})),
                "en",
            )
            .await;
        assert_eq!(refusal(other.unwrap_err()).kind, forbidden, "{name}");
        let ungranted = apps
            .run_action(
                &Asker::nobody(),
                &who,
                id,
                "mark_paid",
                params(json!({"bill": "power"})),
                "en",
            )
            .await;
        assert!(ungranted.is_err(), "{name}");
        assert!(apps.set_enabled(&who, id, false).await.is_err(), "{name}");
        assert!(apps.remove(&who, id).await.is_err(), "{name}");
    }
}

#[tokio::test]
async fn a_rule_replaces_the_audience_of_an_app() {
    let w = world().await;
    let manifest = LINK.replace(
        "section = \"apps\"",
        "section = \"apps\"\naudience = \"operator\"",
    );
    let request = InstallRequest {
        manifest: Some(manifest),
        ..InstallRequest::default()
    };
    w.apps.install(&operator(), request).await.unwrap();
    let kid = member();
    assert!(w.apps.list(Some(&kid)).await.unwrap().is_empty());
    assert!(w.apps.list(Some(&viewer())).await.unwrap().is_empty());
    let granted = ruled(&w, "[apps.wiki.people]\nkid = \"open\"\n", &kid);
    assert_eq!(granted.list(Some(&kid)).await.unwrap().len(), 1);
    assert!(granted.detail("wiki", Some(&kid)).await.is_ok());
}

/// Whoever sets the rules finds the app a rule hides from them, and may give
/// it back.
#[tokio::test]
async fn an_app_hidden_from_who_sets_the_rules_is_still_one_to_rule() {
    let w = world().await;
    let request = InstallRequest {
        manifest: Some(LINK.into()),
        ..InstallRequest::default()
    };
    w.apps.install(&operator(), request).await.unwrap();
    let rules = "[apps.wiki.people]\nana = \"operate\"\n";
    let hidden = ruled(&w, rules, &operator());
    assert!(hidden.list(Some(&operator())).await.unwrap().is_empty());
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_millis(200),
    )
    .with_apps(Arc::new(hidden));
    let current = paapeos_core::settings::Version {
        version: 0,
        at: 0,
        by: String::new(),
        keys: Vec::new(),
        overlay: Default::default(),
    };
    let none = toml::Table::new();
    let things = service.things(&none, &none, &current).await.unwrap();
    assert!(things.iter().any(|thing| thing.key() == "access.apps.wiki"));
}

/// A program that may act does not change an app hidden from it, and cannot
/// tell it from one that is not installed; an operator in person changes it.
#[tokio::test]
async fn an_app_hidden_from_a_program_answers_as_one_that_is_not_installed() {
    use paapeos_core::people::Asker;
    let w = world().await;
    w.apps.install(&operator(), link_request()).await.unwrap();
    let rules = "[apps.wiki]\npeople = { ana = \"operate\" }\n";
    let service = crate::Service::new(Default::default(), Vec::new(), Duration::from_secs(1))
        .with_access(toml::from_str(rules).unwrap())
        .with_apps(Arc::new(w.apps.clone()));
    let service = Arc::new(service);
    let who = operator();
    let subject = Subject::program(&who, ActorKind::Agent, Some("owner"));
    let view = service.viewed(&service.visible_to(&subject));
    let changed_by = |kind| {
        let asker = Asker::program(who.clone(), kind, None);
        view.apps_changed_by(&asker).unwrap()
    };
    let seen = changed_by(ActorKind::Agent);
    let update = || UpdateRequest {
        grants: Some(Grants::default()),
        ..UpdateRequest::default()
    };
    let mut answers = Vec::new();
    for id in ["wiki", "absent"] {
        let refused = [
            seen.update(&who, id, update()).await.unwrap_err(),
            seen.update(&who, id, UpdateRequest::default())
                .await
                .unwrap_err(),
            seen.remove(&who, id).await.unwrap_err(),
            seen.set_enabled(&who, id, false).await.unwrap_err(),
            seen.set_enabled(&who, id, true).await.unwrap_err(),
        ]
        .map(refusal);
        assert!(refused
            .iter()
            .all(|one| one.kind == AppRefusalKind::NotFound));
        answers.push(format!("{refused:?}").replace(id, "ID"));
    }
    assert_eq!(answers[0], answers[1]);
    for kind in [ActorKind::Client, ActorKind::Person] {
        let enabled = kind == ActorKind::Person;
        let app = changed_by(kind).set_enabled(&who, "wiki", enabled).await;
        assert_eq!(app.unwrap().enabled(), enabled);
    }
}

// -------------------------------------------------------------- the person

fn ana(role: Role) -> Principal {
    Principal {
        name: "ana".into(),
        role,
    }
}

/// A program a person approved from a device (`ana/phone`), granted `reads`
/// of theirs: nothing ticked leaves no grant.
fn device(name: &str, role: Role, reads: &[Own]) -> Asker {
    let grant = (!reads.is_empty()).then(|| OwnGrant {
        person: holder(name).into(),
        reads: reads.to_vec(),
    });
    let principal = Principal {
        name: name.into(),
        role,
    };
    Asker::program(principal, ActorKind::Client, grant)
}

impl World {
    fn tx_for<'a>(&'a self, asker: &'a Asker) -> Texts<'a> {
        Texts {
            caller: asker.principal(),
            asker,
            ..self.tx()
        }
    }

    /// The keys the app was told on the calls to `prefix`, in order.
    fn told(&self, prefix: &str) -> Vec<Option<String>> {
        self.app
            .seen(prefix)
            .into_iter()
            .map(|seen| seen.person)
            .collect()
    }

    async fn searched_as(&self, asker: &Asker) -> Option<String> {
        self.apps
            .search("power", &self.tx_for(asker))
            .await
            .unwrap();
        self.told("/paapeos/v1/search").pop().unwrap()
    }
}

#[tokio::test]
async fn an_app_is_told_the_same_person_on_every_device_of_theirs() {
    let w = world().await;
    w.install_http(Grants {
        actions: vec![LocalId::new("archive").unwrap()],
        ..Grants::default()
    })
    .await;
    w.app.json("/paapeos/v1/screens/bills", bills_screen());
    w.app.json("/paapeos/v1/search", json!({ "results": [] }));
    w.app.json(
        "/paapeos/v1/actions/archive",
        json!({ "outcome": "succeeded" }),
    );
    // A browser's session and a token of the server's file are both the
    // person; the phone is a program that was granted their apps.
    let person = Asker::person(ana(Role::Operator));
    let phone = device("ana/phone", Role::Operator, &[Own::Apps]);

    for asker in [&person, &phone] {
        w.apps
            .screen("personal-finance", "bills", None, &w.tx_for(asker))
            .await
            .unwrap();
    }
    assert_eq!(
        w.told("/paapeos/v1/screens/bills").len(),
        1,
        "two devices of one person cause one call"
    );
    let key = w.told("/paapeos/v1/screens/bills")[0].clone().unwrap();
    assert_eq!(key.len(), 32, "{key}");
    assert!(key.bytes().all(|b| b.is_ascii_hexdigit()), "{key}");
    for asker in [&person, &phone] {
        assert_eq!(w.searched_as(asker).await.as_deref(), Some(key.as_str()));
        w.apps
            .run_action(
                asker,
                asker.principal().unwrap(),
                "personal-finance",
                "archive",
                params(json!({ "month": "current" })),
                "en",
            )
            .await
            .unwrap();
    }
    assert_eq!(
        w.told("/paapeos/v1/actions/archive"),
        [Some(key.clone()), Some(key.clone())]
    );
    assert_eq!(
        w.app.seen("/paapeos/v1/actions")[1].actor.as_deref(),
        Some("ana/phone"),
        "the name stays what it was"
    );
    // The key is in no audit record.
    let audit = w.store.recent(1000).await.unwrap();
    assert!(!format!("{audit:?}").contains(&key));

    // Added again under the same name, they are somebody else to the app.
    let again = person.clone().with_generation(3);
    assert_ne!(w.searched_as(&again).await.unwrap(), key);
    // And nobody signed in is nobody.
    assert_eq!(w.searched_as(&Asker::nobody()).await, None);
}

#[tokio::test]
async fn two_apps_know_one_person_by_two_keys() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    w.app.json("/paapeos/v1/search", json!({ "results": [] }));
    w.app
        .manifest(&HTTP.replace("id = \"personal-finance\"", "id = \"goals\""));
    w.apps
        .install(
            &operator(),
            InstallRequest {
                endpoint: Some(format!("{ENDPOINT}/")),
                ..InstallRequest::default()
            },
        )
        .await
        .unwrap();
    let person = Asker::person(ana(Role::Viewer));
    w.apps.search("power", &w.tx_for(&person)).await.unwrap();
    let told = w.told("/paapeos/v1/search");
    assert_eq!(told.len(), 2);
    assert!(told[0].is_some() && told[1].is_some());
    assert_ne!(told[0], told[1]);
}

#[tokio::test]
async fn a_program_without_the_grant_is_no_person_and_shares_no_answer() {
    fn headline(screen: &Screen) -> &str {
        let Block::Hero { headline, .. } = &screen.blocks[1] else {
            panic!("a hero")
        };
        headline
    }
    let w = world().await;
    w.install_http(Grants::default()).await;
    let phone = device("ana/phone", Role::Viewer, &[]);
    let laptop = device("ana/laptop", Role::Viewer, &[Own::Study]);
    let person = Asker::person(ana(Role::Viewer));
    for (says, asker) in [
        ("phone's", &phone),
        ("laptop's", &laptop),
        ("Ana's", &person),
    ] {
        w.app.json(
            "/paapeos/v1/screens/bills",
            json!({"blocks": [{"type": "hero", "eyebrow": "", "headline": says,
                               "health": "up", "facts": []}]}),
        );
        let screen = w
            .apps
            .screen("personal-finance", "bills", None, &w.tx_for(asker))
            .await
            .unwrap();
        assert_eq!(headline(&screen), says);
    }
    for (kept, asker) in [("phone's", &phone), ("laptop's", &laptop)] {
        let screen = w
            .apps
            .screen("personal-finance", "bills", None, &w.tx_for(asker))
            .await
            .unwrap();
        assert_eq!(headline(&screen), kept);
    }
    let told = w.told("/paapeos/v1/screens/bills");
    assert_eq!(told.len(), 3);
    assert_eq!(told[..2], [None, None]);
    assert!(told[2].is_some());
}

#[tokio::test]
async fn a_device_approved_without_apps_is_told_to_be_approved_again() {
    let w = world().await;
    w.install_http(Grants::default()).await;
    w.app
        .json("/paapeos/v1/screens/budget", json!({ "blocks": [] }));
    let notice = w.tx().t("apps.approve_again");
    let told = |screen: &Screen| {
        let said = screen
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Notice { text, .. } if *text == notice));
        let linked = screen.blocks.iter().any(|block| {
            matches!(block, Block::Table { rows, .. }
                if matches!(rows.first().map(Vec::as_slice),
                    Some([Cell::Link { url, .. }]) if url == "/device"))
        });
        assert_eq!(said, linked, "the notice and its link go together");
        said
    };
    // A credential issued before the change: its record has no `apps`.
    let old: OwnGrant =
        serde_json::from_value(json!({ "person": "ana", "reads": ["messages"] })).unwrap();
    let old = Asker {
        grant: Some(old),
        ..device("ana/phone", Role::Viewer, &[])
    };
    for asker in [&old, &device("ana/phone", Role::Viewer, &[])] {
        let screen = w
            .apps
            .section_screen("finance", &w.tx_for(asker))
            .await
            .unwrap();
        assert!(told(&screen), "{screen:?}");
        assert_eq!(cards_of(&screen).len(), 1, "the section still opens");
    }
    // Not a person, a granted device, or a credential issued to a program
    // that is no device.
    for asker in [
        Asker::person(ana(Role::Viewer)),
        device("ana/phone", Role::Viewer, &[Own::Apps]),
        device("wall-panel", Role::Viewer, &[]),
    ] {
        let screen = w
            .apps
            .section_screen("finance", &w.tx_for(&asker))
            .await
            .unwrap();
        assert!(!told(&screen), "{:?}", asker.principal());
    }
    // A section with no app served over HTTP has nothing to say it of.
    let empty = w
        .apps
        .section_screen("media", &w.tx_for(&old))
        .await
        .unwrap();
    assert!(!told(&empty));
}
