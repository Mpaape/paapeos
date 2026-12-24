//! A reach applied to a real Caddy, started by `.github/live/reach/caddy.sh`
//! in the workflow `live.yml`: who gets in is asked from inside the house's
//! network and from outside it. Without the product the test says it was
//! skipped and passes, and proves nothing.

mod live;

use paapeos_core::exposure::enforce::{Plan, ReachEnforcer, Refusal, Target};
use paapeos_core::exposure::reach::{PublishedRoutes, Reach, Route, SignInBy};
use paapeos_core::exposure::{House, Network};
use paapeos_core::forward_auth::AskedAt;
use serde_json::{json, Value};
use std::process::{Command, Output};

fn docker(args: &[&str]) -> Output {
    Command::new("docker").args(args).output().expect("docker")
}

/// The one site served over HTTPS, with a certificate of Caddy's own
/// authority: the clients know its name at the proxy's address.
const SECURE: &str = "secure.home.example.org";

fn scheme(host: &str) -> &'static str {
    if host == SECURE {
        "https"
    } else {
        "http"
    }
}

/// The status `host` answers with to `client`, a container beside the proxy.
fn asked(client: &str, host: &str) -> u16 {
    let proxy = match client {
        "inside" => "http://192.0.2.10/",
        _ => "http://203.0.113.10/",
    };
    let header = format!("Host: {host}");
    let url = format!("https://{host}/");
    let mut args = vec!["exec", client, "wget", "-S", "-T", "5", "-O", "/dev/null"];
    if host == SECURE {
        args.extend(["--no-check-certificate", url.as_str()]);
    } else {
        args.extend(["--header", header.as_str(), proxy]);
    }
    let output = docker(&args);
    let said = String::from_utf8_lossy(&output.stderr).to_string();
    said.split_once("HTTP/1.1 ")
        .and_then(|(_, rest)| rest.get(..3)?.parse().ok())
        .unwrap_or_else(|| panic!("no status in {said}"))
}

async fn routes_of(source: &dyn PublishedRoutes, host: &str) -> Vec<Route> {
    let mut routes = source.published().await.expect("the routes").routes;
    routes.retain(|route| route.hosts.iter().any(|h| h == host));
    routes
}

fn target(service: &str, host: &str, reach: Reach, routes: Vec<Route>) -> Target {
    let network = |text: &str| Network::parse(text).expect("a network");
    Target {
        service: service.into(),
        url: Some(format!("{}://{host}", scheme(host))),
        reach,
        house: House {
            domains: Vec::new(),
            networks: vec![network("192.0.2.0/24")],
        },
        vpn: vec![network("203.0.113.0/24")],
        routes,
        namespaces: Vec::new(),
    }
}

/// The text of the running configuration, and its `Etag`.
async fn config(url: &str) -> (String, String) {
    let answer = reqwest::get(format!("{url}/config/"))
        .await
        .expect("Caddy answers");
    let etag = answer.headers()["etag"].to_str().expect("text").to_string();
    (answer.text().await.expect("its configuration"), etag)
}

#[tokio::test]
async fn caddy() {
    let Some(product) = live::product("caddy") else {
        return;
    };
    let url = product.url.clone();
    let providers = live::providers(&format!(
        "[[services]]\nid = \"proxy\"\nadapter = \"caddy\"\nurl = '{url}'\n\
         [services.options]\naddresses = [\"192.0.2.10\", \"203.0.113.10\"]\nsees_clients = true\n"
    ));
    let source: &dyn PublishedRoutes = providers.routes[0].port.as_ref();
    let enforcer: &dyn ReachEnforcer = providers.enforcers[0].port.as_ref();
    let plan = |service: &'static str, host: &'static str, reach: Reach| async move {
        let routes = routes_of(source, host).await;
        let target = target(service, host, reach, routes);
        enforcer.plan(&target).await.expect("a plan")
    };
    let applied = |plan: Plan| async move {
        assert_eq!((plan.changes.len(), &plan.refusal), (1, &None));
        assert!(plan.until_reload);
        enforcer.apply(&plan).await.expect("applied");
        plan
    };
    let (wiki, photos) = ("wiki.home.example.org", "photos.home.example.org");
    let (notes, tasks) = ("notes.lab.example.org", "tasks.home.example.org");
    let (first, _) = config(&url).await;

    // What it publishes.
    let published = source.published().await.expect("the routes").routes;
    let mut names: Vec<&str> = published.iter().map(|r| r.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            // The servers are numbered by the addresses they listen on:
            // `:443` first.
            "srv0/secure.home.example.org",
            "srv1/diary.home.example.org",
            "srv1/files.home.example.org",
            "srv1/half.home.example.org",
            "srv1/notes.lab.example.org",
            "srv1/photos.home.example.org",
            "srv1/private.home.example.org",
            "srv1/tasks.home.example.org",
            "srv1/wiki.home.example.org",
            "srv2/:8081",
            "srv3/:8082",
        ]
    );
    let sign_in = |host: &str| {
        let of = |r: &&Route| r.hosts.iter().any(|h| h == host);
        published.iter().find(of).expect("a route").sign_in
    };
    // Whom each asks: the lines of the settings page are told for this
    // server, another server is not.
    let own = AskedAt::new(&["http://paapeos.internal:18090/forward-auth".into()], None);
    let asks = |host: &str| {
        let of = |r: &&Route| r.hosts.iter().any(|h| h == host);
        own.judge(published.iter().find(of).expect("a route"))
    };
    assert_eq!(asks("diary.home.example.org"), Some(SignInBy::ThisServer));
    assert_eq!(asks(tasks), Some(SignInBy::Other));
    assert_eq!(asks(photos), Some(SignInBy::Other));
    assert_eq!(asks(wiki), None);
    assert_eq!(sign_in(wiki), Some(false));
    assert_eq!((sign_in(photos), sign_in(tasks)), (Some(true), Some(true)));
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 200));
    assert_eq!(sign_in(SECURE), Some(false));
    assert_eq!(
        (asked("inside", SECURE), asked("stranger", SECURE)),
        (200, 200)
    );

    // The house alone gets in as soon as `apply` returns.
    let house = applied(plan("wiki", wiki, Reach::House).await).await;
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 403));
    let seen = routes_of(source, wiki).await;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].allow_list[0].to_string(), "192.0.2.0/24");
    let again = plan("wiki", wiki, Reach::House).await;
    assert!(again.changes.is_empty(), "{again:?}");

    // The VPN too, then as it was before that.
    let vpn = applied(plan("wiki", wiki, Reach::Vpn).await).await;
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 200));
    enforcer.undo(&vpn).await.expect("undone");
    assert_eq!(asked("stranger", wiki), 403);

    // A site with a sign-in, whose list comes before it, and one inside
    // the site of a wildcard.
    let signed = applied(plan("photos", photos, Reach::House).await).await;
    assert_eq!(asked("inside", photos), 401);
    assert_eq!(asked("stranger", photos), 403);
    let inner = applied(plan("notes", notes, Reach::House).await).await;
    assert_eq!(asked("inside", notes), 200);
    assert_eq!(asked("stranger", notes), 403);

    // The same over HTTPS.
    let secure = applied(plan("secure", SECURE, Reach::House).await).await;
    assert_eq!(
        (asked("inside", SECURE), asked("stranger", SECURE)),
        (200, 403)
    );

    // Two services under one name are not told apart.
    let half = plan("half", "half.home.example.org", Reach::House).await;
    assert!(matches!(half.refusal, Some(Refusal::Shared { .. })));

    // Undone: the configuration the test found, to the letter.
    for plan in [&secure, &inner, &signed, &house] {
        enforcer.undo(plan).await.expect("undone");
    }
    assert_eq!(config(&url).await.0, first);
    assert_eq!(asked("stranger", wiki), 200);
    assert_eq!(asked("stranger", SECURE), 200);

    // The same through the sign-in in front of the API, which is Caddy's own
    // and is loaded again by the change it carries.
    let signed = live::providers(&format!(
        "[[services]]\nid = \"signed\"\nadapter = \"caddy\"\nurl = '{}'\ntoken_file = '{}'\n\
         [services.options]\nusername = \"paapeos\"\n",
        product.var("SIGNED_URL"),
        product.token_file()
    ));
    let signed: &dyn ReachEnforcer = signed.enforcers[0].port.as_ref();
    let house = plan("wiki", wiki, Reach::House).await;
    signed.apply(&house).await.expect("applied");
    assert_eq!(asked("stranger", wiki), 403);
    signed.undo(&house).await.expect("undone");
    assert_eq!(config(&url).await.0, first);

    // An Etag from before another change writes nothing, and a plan from
    // before it neither.
    let http = reqwest::Client::new();
    let (_, stale) = config(&url).await;
    let late = plan("wiki", wiki, Reach::House).await;
    let routes = format!("{url}/config/apps/http/servers/srv1/routes/0");
    let other = json!({
        "match": [{ "host": ["new.home.example.org"] }],
        "handle": [{ "handler": "static_response", "status_code": 204 }],
        "terminal": true,
    });
    let put = |body: Value, etag: Option<String>| {
        let mut request = http.put(&routes).header("connection", "close").json(&body);
        if let Some(etag) = etag {
            request = request.header("if-match", etag);
        }
        async move { request.send().await.expect("Caddy answers").status() }
    };
    assert_eq!(put(other.clone(), None).await, 200);
    let (between, _) = config(&url).await;
    assert_eq!(put(other, Some(stale)).await, 412);
    let refused = enforcer.apply(&late).await.expect_err("the route moved");
    assert!(refused.to_string().contains("changed"), "{refused}");
    enforcer
        .undo(&late)
        .await
        .expect("there is nothing to undo");
    assert_eq!(config(&url).await.0, between);

    // A reload from the Caddyfile drops the change, the comparison sees
    // that, and undoing it is no error.
    let lost = applied(plan("wiki", wiki, Reach::House).await).await;
    let reload = docker(&[
        "exec",
        "caddy",
        "caddy",
        "reload",
        "--config",
        "/etc/caddy/Caddyfile",
    ]);
    assert!(reload.status.success(), "{reload:?}");
    assert_eq!(config(&url).await.0, first);
    assert_eq!(asked("stranger", wiki), 200);
    assert!(routes_of(source, wiki).await[0].allow_list.is_empty());
    enforcer
        .undo(&lost)
        .await
        .expect("there is nothing to undo");
    assert_eq!(config(&url).await.0, first);
}
