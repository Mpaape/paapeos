//! The adapters of the network and of a container engine against the real
//! products, started by the scripts of `.github/live/network` in the
//! workflow `live.yml`. Without them each test says it was skipped and
//! passes, and proves nothing.

mod live;

use paapeos_core::model::{WorkloadKind, WorkloadRef, WorkloadVerb};
use paapeos_core::network::{DnsFilter, ListKind, LocalRecord, NameRule, Protection};
use paapeos_core::ports::ProviderError;
use paapeos_core::workload::{LogLimits, Phase};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn docker() {
    let Some(product) = live::product("docker") else {
        return;
    };
    let providers = live::providers(&format!(
        "[[services]]\nid = \"box\"\nadapter = \"docker\"\nurl = '{}'\n",
        product.url
    ));
    assert!(providers.control.is_empty(), "it only reads");
    let cluster = &providers.cluster[0].provider;
    let diagnostics = &providers.diagnostics[0].provider;
    let named = |scope: &str, name: &str| WorkloadRef {
        source: "box".to_string(),
        scope: scope.to_string(),
        name: name.to_string(),
    };
    let (web, database) = (named("_", "web"), named("shop", "shop-db-1"));

    // The engine is the node.
    let nodes = cluster.nodes().await.expect("the node");
    assert_eq!(nodes.len(), 1, "{nodes:?}");
    assert_eq!((nodes[0].name.as_str(), nodes[0].ready), ("engine", true));
    assert!(!nodes[0].version.is_empty(), "{nodes:?}");
    eprintln!("Docker Engine {}", nodes[0].version);

    // Its containers, by project and name.
    let workloads = cluster.workloads().await.expect("the containers");
    let seen: Vec<_> = workloads
        .iter()
        .map(|w| (w.scope.as_str(), w.name.as_str(), w.ready, w.desired))
        .collect();
    assert_eq!(seen, [("_", "web", 1, 1), ("shop", "shop-db-1", 0, 1)]);
    for workload in &workloads {
        assert_eq!(workload.kind, WorkloadKind::Unit);
        assert_eq!(workload.verbs, [WorkloadVerb::Diagnose, WorkloadVerb::Logs]);
    }
    let relations = cluster.relations().await.expect("the relations");
    for name in ["web", "shop-db-1"] {
        assert!(
            relations
                .iter()
                .any(|r| r.from.name == "engine" && r.to.name == name),
            "{relations:?}"
        );
    }

    // Why one is not running.
    let failed = diagnostics.diagnose(&database).await.expect("a diagnosis");
    let instance = &failed.instances[0];
    assert_eq!((instance.phase, instance.ready), (Phase::Failed, false));
    assert_eq!(instance.detail.as_deref(), Some("exit 3"));
    let end = instance.last_termination.as_ref().expect("its end");
    assert_eq!(end.exit_code, Some(3));
    assert!(end.finished_at.is_some() && instance.started_at.is_some());
    assert!(
        failed
            .events
            .iter()
            .any(|e| e.warning && e.message == "die (exit 3)"),
        "{:?}",
        failed.events
    );

    // And one that is, whose health check runs every second: the checks are
    // not events of the container.
    let healthy = diagnostics.diagnose(&web).await.expect("a diagnosis");
    let instance = &healthy.instances[0];
    assert_eq!((instance.phase, instance.ready), (Phase::Running, true));
    assert_eq!((&instance.reason, &instance.detail), (&None, &None));
    assert!(instance.last_termination.is_none(), "{instance:?}");
    let mut reasons: Vec<&str> = healthy.events.iter().map(|e| e.reason.as_str()).collect();
    reasons.sort_unstable();
    assert_eq!(reasons, ["create", "health_status", "start"]);

    // What they wrote, on both outputs, and no more than was asked for.
    let mut limits = LogLimits::default();
    for (workload, wrote) in [
        (&web, ["a warning", "listening"]),
        (&database, ["opening the data", "the data is damaged"]),
    ] {
        let logs = diagnostics.logs(workload, limits).await.expect("the logs");
        assert_eq!((logs.len(), logs[0].truncated), (1, false));
        // The two outputs are two streams: their order is not a promise.
        let mut lines = logs[0].lines.clone();
        lines.sort();
        assert_eq!(lines, wrote);
    }
    limits.lines = 1;
    let logs = diagnostics.logs(&web, limits).await.expect("the last line");
    assert_eq!(logs[0].lines.len(), 1, "{logs:?}");

    // One that is not there, and one of another project.
    for absent in [named("_", "nowhere"), named("_", "shop-db-1")] {
        let refused = diagnostics.diagnose(&absent).await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{refused:?}"
        );
    }
}

/// The filter `product` is, signing in with the password in `password_file`.
fn filter(name: &str, product: &live::Product, password_file: &str) -> Arc<dyn DnsFilter> {
    let options = match name {
        "adguard-home" => "options = { username = \"ana\" }\n",
        _ => "",
    };
    live::providers(&format!(
        "[[services]]\nid = \"dns\"\nadapter = \"{name}\"\nurl = '{}'\ntoken_file = '{password_file}'\n{options}",
        product.url
    ))
    .filters[0]
        .port
        .clone()
}

/// What the product's DNS server answers for `name`, asked as a device does.
fn answer(product: &live::Product, name: &str) -> String {
    let output = Command::new("dig")
        .args(["@127.0.0.1", "-p", &product.var("DNS_PORT")])
        .args(["+short", "+time=2", "+tries=1", name, "A"])
        .output()
        .expect("dig");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// What every DNS filter does, tried against the product called `name`.
async fn try_filter(name: &str) {
    let Some(product) = live::product(name) else {
        return;
    };
    let product = &product;
    let limit = Duration::from_secs(20);
    let dns = filter(name, product, &product.token_file());
    let answers = |name: &'static str, wanted: &'static str| {
        live::eventually("the answer", limit, move || async move {
            (answer(product, name) == wanted).then_some(())
        })
    };

    let status = dns.status().await.expect("the status");
    assert_eq!(
        (status.protection, status.resumes_in_seconds),
        (Protection::On, None)
    );

    // A local record: added, answered, removed.
    let record = LocalRecord {
        name: "nas.home.example".to_string(),
        answer: "192.0.2.10".to_string(),
    };
    assert_eq!(dns.records().await.expect("the records"), []);
    dns.add_record(&record).await.expect("added");
    assert_eq!(
        dns.records().await.expect("the records"),
        std::slice::from_ref(&record)
    );
    answers("nas.home.example", "192.0.2.10").await;
    dns.remove_record(&record).await.expect("removed");
    assert_eq!(dns.records().await.expect("the records"), []);
    let gone = dns.remove_record(&record).await;
    assert!(matches!(gone, Err(ProviderError::NotFound(_))), "{gone:?}");

    // A name blocked, counted, moved to the other list and taken off both.
    // The owner's own rule, in another form, is not listed and stays.
    let rule = |list| NameRule {
        name: "ads.example".to_string(),
        list,
    };
    answers("other.tracker.example", "0.0.0.0").await;
    assert_eq!(dns.rules().await.expect("the rules"), []);
    dns.set_rule("ads.example", Some(ListKind::Block))
        .await
        .expect("blocked");
    assert_eq!(
        dns.rules().await.expect("the rules"),
        [rule(ListKind::Block)]
    );
    answers("ads.example", "0.0.0.0").await;
    live::eventually("the counts", limit, || async {
        let status = dns.status().await.expect("the status");
        let top = dns.top_blocked(5).await.expect("the names");
        assert!(status.blocked <= status.queries, "{status:?}");
        (status.blocked >= 2 && top.iter().any(|t| t.name == "ads.example" && t.count >= 1))
            .then_some(())
    })
    .await;
    live::eventually("the query", limit, || async {
        let queries = dns.queries(50).await.expect("the queries");
        queries
            .iter()
            .any(|q| q.name == "ads.example" && q.blocked && q.at.is_some())
            .then_some(())
    })
    .await;
    dns.set_rule("ads.example", Some(ListKind::Allow))
        .await
        .expect("allowed");
    assert_eq!(
        dns.rules().await.expect("the rules"),
        [rule(ListKind::Allow)]
    );
    dns.set_rule("ads.example", None).await.expect("taken off");
    assert_eq!(dns.rules().await.expect("the rules"), []);
    answers("another.tracker.example", "0.0.0.0").await;

    // Paused for a while, and back before its time.
    dns.pause(Duration::from_secs(300)).await.expect("paused");
    let status = dns.status().await.expect("the status");
    assert_eq!(status.protection, Protection::Paused);
    let left = status.resumes_in_seconds.expect("when it comes back");
    assert!((200..=300).contains(&left), "{left}");
    dns.resume().await.expect("resumed");
    let status = dns.status().await.expect("the status");
    assert_eq!(
        (status.protection, status.resumes_in_seconds),
        (Protection::On, None)
    );

    // It serves no DHCP here.
    let leases = dns.leases().await;
    assert!(
        matches!(leases, Err(ProviderError::Unsupported(_))),
        "{leases:?}"
    );

    // Twenty calls in a row, and what the detail of a filter asks at once.
    for call in 1..=20 {
        dns.status()
            .await
            .unwrap_or_else(|error| panic!("call {call}: {error}"));
    }
    for _ in 0..3 {
        let (status, top, records, rules, leases) = tokio::join!(
            dns.status(),
            dns.top_blocked(5),
            dns.records(),
            dns.rules(),
            dns.leases()
        );
        assert!(status.is_ok(), "{status:?}");
        assert!(top.is_ok(), "{top:?}");
        assert!(records.is_ok(), "{records:?}");
        assert!(rules.is_ok(), "{rules:?}");
        assert!(
            matches!(leases, Err(ProviderError::Unsupported(_))),
            "{leases:?}"
        );
    }

    let wrong = std::env::temp_dir().join(format!("paapeos-live-{name}-{}", std::process::id()));
    std::fs::write(&wrong, "not-the-password").expect("a file");
    let refused = filter(name, product, wrong.to_str().expect("a UTF-8 path"))
        .status()
        .await;
    std::fs::remove_file(wrong).ok();
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn adguard_home() {
    try_filter("adguard-home").await;
}

#[tokio::test]
async fn pihole() {
    try_filter("pihole").await;
}
