//! The adapters for a house's checks, films and machines against the real
//! products, started by the scripts of `.github/live/lab` in the workflow
//! `live.yml`. Without them each test says it was skipped and passes, and
//! proves nothing.

mod live;

use paapeos_core::ports::ProviderError;
use std::time::Duration;

#[tokio::test]
async fn uptime_kuma() {
    let Some(product) = live::product("uptime-kuma") else {
        return;
    };
    let entry = |options: &str, token_file: &str| {
        live::providers(&format!(
            "[[services]]\nid = \"kuma\"\nadapter = \"uptime-kuma\"\nurl = '{}'\ntoken_file = '{token_file}'\n{options}",
            product.url
        ))
    };
    let providers = entry("", &product.token_file());

    let checks = providers.checks[0].checks().await.expect("the checks");
    let seen: Vec<(&str, bool)> = checks
        .iter()
        .map(|check| (check.name.as_str(), check.healthy))
        .collect();
    // "Not decided" still has retries left: no verdict.
    assert_eq!(
        seen,
        [("Nobody home", false), ("Web \"main\", {eu}", true)],
        "{checks:?}"
    );
    assert_eq!(checks[0].response_ms, None, "{checks:?}");
    assert!(checks[1].response_ms.is_some(), "{checks:?}");
    let kept = serde_json::to_string(&checks).unwrap();
    for private in [product.var("MONITORED").as_str(), "127.0.0.1", "ana"] {
        assert!(!kept.contains(private), "an address was kept");
    }

    // Once there is a key, the login no longer opens the page.
    let login = entry(
        "[services.options]\nusername = \"admin\"\n",
        &product.var("LOGIN_FILE"),
    );
    let refused = login.checks[0].checks().await;
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn jellyfin() {
    let Some(product) = live::product("jellyfin") else {
        return;
    };
    let entry = |token_file: &str| {
        live::providers(&format!(
            "[[services]]\nid = \"films\"\nadapter = \"jellyfin\"\nurl = '{}'\ntoken_file = '{token_file}'\n",
            product.url
        ))
    };
    let providers = entry(&product.token_file());
    let media = &providers.media[0];

    // An API key counts without naming a user; a series is one, whatever its
    // episodes.
    let libraries = media.libraries().await.expect("the libraries");
    let seen: Vec<(&str, &str, Option<u64>)> = libraries
        .iter()
        .map(|l| (l.title.as_str(), l.kind.as_str(), l.items))
        .collect();
    assert_eq!(
        seen,
        [
            ("Films", "movies", Some(1)),
            ("Music", "music", Some(0)),
            ("Other", "mixed", Some(1)),
            ("Shows", "tvshows", Some(1)),
        ]
    );

    // The third device is signed in and plays nothing.
    let mut playing = media.playing().await.expect("the sessions");
    playing.sort_by(|a, b| a.title.cmp(&b.title));
    let seen: Vec<_> = playing
        .iter()
        .map(|p| (p.title.as_str(), p.player.as_deref(), p.state.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            ("Paper Boat", Some("Tablet"), Some("playing")),
            ("Paper Boats · Pilot", Some("Living room"), Some("paused")),
        ]
    );
    assert!(playing.iter().all(|p| p.user.as_deref() == Some("ana")));

    let wrong = std::env::temp_dir().join(format!("paapeos-jellyfin-{}", std::process::id()));
    std::fs::write(&wrong, "0123456789abcdef0123456789abcdef").unwrap();
    let refused = entry(&wrong.display().to_string()).media[0]
        .libraries()
        .await;
    std::fs::remove_file(wrong).unwrap();
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn node_list() {
    let Some(product) = live::product("node-list") else {
        return;
    };
    let silent = product.var("SILENT");
    let answering = product.url.trim_start_matches("http://");
    let providers = live::providers(&format!(
        "[[services]]\nid = \"nodes\"\nadapter = \"node-list\"\n[services.options]\n\
         nodes = [\"alpha={}\", \"beta=http://{silent}\", \"gamma=tcp://{}\", \"omega=tcp://localhost:{}\"]\n",
        product.url,
        product.var("CLOSED"),
        answering.rsplit(':').next().unwrap()
    ));
    let nodes = &providers.machines[0];
    let bytes = |name: &str| -> u64 { product.var(name).parse().expect("a number") };

    let machines = nodes.machines().await.expect("the machines");
    let up: Vec<(&str, bool)> = machines.iter().map(|m| (m.name.as_str(), m.up)).collect();
    assert_eq!(
        up,
        [
            ("alpha", true),
            ("beta", false),
            ("gamma", false),
            ("omega", true)
        ]
    );
    let alpha = &machines[0];
    assert_eq!(alpha.instance, answering);
    assert_eq!(alpha.memory_total_bytes, Some(bytes("MEMORY_BYTES")));
    let used = alpha.memory_percent.expect("the memory in use");
    assert!(used > 0.0 && used < 100.0, "{used}");
    assert_eq!(alpha.root_size_bytes, Some(bytes("ROOT_BYTES")));
    let free = alpha.root_avail_bytes.expect("the space left");
    assert!(free > 0 && free < bytes("ROOT_BYTES"), "{free}");
    assert_eq!(alpha.cpu_percent, None, "one reading says nothing");
    assert_eq!(machines[1].memory_total_bytes, None);

    let cpu = live::eventually("the processor", Duration::from_secs(30), || async {
        nodes.machines().await.expect("the machines")[0].cpu_percent
    })
    .await;
    assert!((0.0..=100.0).contains(&cpu), "{cpu}");

    let filesystems = nodes.filesystems().await.expect("the filesystems");
    println!("{filesystems:?}");
    assert!(filesystems.iter().all(|f| f.machine == "alpha"));
    let root: Vec<_> = filesystems.iter().filter(|f| f.mountpoint == "/").collect();
    assert_eq!(root.len(), 1, "{filesystems:?}");
    assert_eq!(root[0].size_bytes, bytes("ROOT_BYTES"));
    assert!(nodes.pools().await.expect("the pools").is_empty());
}
