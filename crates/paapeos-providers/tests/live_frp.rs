//! The routes of a real frp client, connected to a real server, both started
//! by `.github/live/reach/frp.sh` in the workflow `live.yml`. Without the
//! product the test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::exposure::reach::{PublishedRoutes, Route, RouteKind};
use paapeos_core::ports::ProviderError;
use std::time::Duration;

#[tokio::test]
async fn frp() {
    let Some(product) = live::product("frp") else {
        return;
    };
    let entry = |token_file: &str| {
        live::providers(&format!(
            "[[services]]\nid = \"tunnel\"\nadapter = \"frp\"\nurl = '{}'\ntoken_file = '{token_file}'\n\
             [services.options]\nusername = \"paapeos\"\nmachine = \"192.0.2.11\"\n",
            product.url
        ))
    };
    let providers = entry(&product.token_file());
    assert!(providers.enforcers.is_empty());
    let source: &dyn PublishedRoutes = providers.routes[0].port.as_ref();
    // Each proxy starts in its own time.
    let routes = live::eventually("both proxies", Duration::from_secs(30), || async {
        let published = source.published().await.expect("the routes");
        (published.routes.len() == 2).then_some(published.routes)
    })
    .await;
    let named = |name: &str| -> &Route {
        let of = |r: &&Route| r.name == name;
        routes
            .iter()
            .find(of)
            .unwrap_or_else(|| panic!("{routes:?}"))
    };
    assert!(routes.iter().all(|r| r.kind == RouteKind::Tunnel));

    let wiki = named("wiki");
    assert_eq!(wiki.hosts, ["wiki.example.org"]);
    assert_eq!(wiki.backends, ["192.0.2.21:80"]);
    // The port the server opens, and the client's own machine for what the
    // client calls 127.0.0.1.
    let own = named("own");
    assert_eq!(own.addresses, ["192.0.2.10:6000"]);
    assert_eq!(own.backends, ["192.0.2.11:7400"]);

    // Without the password, nothing is read.
    let wrong = std::env::temp_dir().join(format!("paapeos-live-frp-{}", std::process::id()));
    std::fs::write(&wrong, "not-it\n").unwrap();
    let providers = entry(&wrong.display().to_string());
    let refused = providers.routes[0].port.published().await;
    std::fs::remove_file(&wrong).unwrap();
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}
