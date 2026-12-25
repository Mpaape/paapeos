//! A reach applied to a real Traefik outside a cluster, started by
//! `.github/live/reach/traefik.sh` in the workflow `live.yml`: who gets in
//! is asked from inside the house's network and from outside it. Without
//! the product the test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::exposure::enforce::{ReachEnforcer, Refusal, Target};
use paapeos_core::exposure::reach::{PublishedRoutes, Reach, Route, SignInBy};
use paapeos_core::exposure::{House, Network};
use paapeos_core::forward_auth::AskedAt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// The status `host` answers with to `client`, a container beside the proxy.
fn asked(client: &str, host: &str) -> u16 {
    let proxy = match client {
        "inside" => "192.0.2.10",
        _ => "203.0.113.10",
    };
    let output = Command::new("docker")
        .args(["exec", client, "wget", "-S", "-T", "5", "-O", "/dev/null"])
        .args(["--header", &format!("Host: {host}")])
        .arg(format!("http://{proxy}/"))
        .output()
        .expect("docker");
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
        url: Some(format!("http://{host}")),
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

#[tokio::test]
async fn traefik() {
    let Some(product) = live::product("traefik") else {
        return;
    };
    let dir = product.var("DYNAMIC_DIR");
    let providers = live::providers(&format!(
        "[[services]]\nid = \"proxy\"\nadapter = \"traefik\"\nurl = '{}'\n\
         [services.options]\naddresses = [\"192.0.2.10\", \"203.0.113.10\"]\nsees_clients = true\ndynamic_dir = '{dir}'\n",
        product.url
    ));
    let source: &dyn PublishedRoutes = providers.routes[0].port.as_ref();
    let enforcer: &dyn ReachEnforcer = providers.enforcers[0].port.as_ref();
    let limit = Duration::from_secs(20);
    let (wiki, photos) = ("wiki.home.example.org", "photos.home.example.org");
    let owner = || std::fs::read_to_string(Path::new(&dir).join("owner.toml")).expect("a file");
    let (first_file, first) = (owner(), source.published().await.expect("the routes"));

    // What it publishes.
    let names: Vec<&str> = first.routes.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "admin@file",
            "diary@file",
            "half@file",
            "paths@file",
            "photos@file",
            "tasks@file",
            "websecure-photos@file",
            "wiki@file"
        ]
    );
    // Whom each asks: the lines of the settings page are told for this
    // server, another server is not.
    let own = AskedAt::new(&["http://paapeos.internal:18090/forward-auth".into()], None);
    let asks = |name: &str| {
        let route = first
            .routes
            .iter()
            .find(|r| r.name == name)
            .expect("a route");
        own.judge(route)
    };
    assert_eq!(asks("diary@file"), Some(SignInBy::ThisServer));
    assert_eq!(asks("tasks@file"), Some(SignInBy::Other));
    assert_eq!(asks("photos@file"), Some(SignInBy::Other));
    assert_eq!(asks("wiki@file"), None);
    let before = routes_of(source, wiki).await;
    assert_eq!(before[0].backends, ["192.0.2.21:80"]);
    assert_eq!(before[0].sign_in, Some(false));
    let guarded = routes_of(source, photos).await;
    assert!(guarded.iter().all(|r| r.sign_in == Some(true)));
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 200));

    // The house alone gets in as soon as `apply` returns, and there is one
    // route, not the owner's beside it.
    let house = enforcer
        .plan(&target("wiki", wiki, Reach::House, before.clone()))
        .await
        .expect("a plan");
    assert_eq!((house.changes.len(), &house.refusal), (1, &None));
    enforcer.apply(&house).await.expect("applied");
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 403));
    let applied = routes_of(source, wiki).await;
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert_eq!(applied[0].name, "paapeos-reach-wiki@file");
    assert_eq!(applied[0].allow_list[0].to_string(), "192.0.2.0/24");
    assert_eq!(applied[0].backends, before[0].backends);
    let again = target("wiki", wiki, Reach::House, applied.clone());
    let again = enforcer.plan(&again).await.expect("a plan");
    assert!(again.changes.is_empty(), "{again:?}");

    // The VPN too, then as it was before that.
    let vpn = target("wiki", wiki, Reach::Vpn, applied);
    let vpn = enforcer.plan(&vpn).await.expect("a plan");
    enforcer.apply(&vpn).await.expect("applied");
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 200));
    enforcer.undo(&vpn).await.expect("undone");
    live::eventually("the house alone", limit, || async {
        (asked("stranger", wiki) == 403).then_some(())
    })
    .await;

    // A router of two entry points, with a sign-in: Traefik takes both
    // copies, and the list comes before the sign-in.
    let both = target("photos", photos, Reach::House, guarded.clone());
    let both = enforcer.plan(&both).await.expect("a plan");
    enforcer.apply(&both).await.expect("applied");
    assert_eq!(
        (asked("inside", photos), asked("stranger", photos)),
        (401, 403)
    );
    let copies = routes_of(source, photos).await;
    assert_eq!(copies.len(), 2, "{copies:?}");
    assert!(copies
        .iter()
        .all(|r| r.sign_in == Some(true) && !r.allow_list.is_empty()));

    // What it cannot stand in front of.
    let api = routes_of(source, "proxy.home.example.org").await;
    let api = target("proxy", "proxy.home.example.org", Reach::House, api);
    let api = enforcer.plan(&api).await.expect("a plan");
    assert!(matches!(
        api.refusal,
        Some(Refusal::ProxyNotSupported { .. })
    ));

    // Undone: everything as the test found it.
    enforcer.undo(&both).await.expect("undone");
    enforcer.undo(&house).await.expect("undone");
    live::eventually("the first state", limit, || async {
        (source.published().await.expect("the routes") == first).then_some(())
    })
    .await;
    assert_eq!((asked("inside", wiki), asked("stranger", wiki)), (200, 200));
    assert_eq!(asked("stranger", photos), 401);
    assert_eq!(owner(), first_file);
    let left = std::fs::read_dir(&dir).expect("the directory").count();
    assert_eq!(left, 2, "only the files the script wrote");
}
