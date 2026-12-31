use super::*;
use crate::on_purpose::PurposeError;
use crate::screens::Texts;
use crate::{Providers, Service};
use async_trait::async_trait;
use paapeos_core::api::AttentionKind;
use paapeos_core::model::{Health, Module, Principal, Role};
use paapeos_core::ports::{
    AlertProvider, AppProber, CheckProvider, ProviderError, ProviderResult, Sourced,
};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_store::MemoryStore;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A source of alerts that answers what it is told to.
struct Source(Mutex<ProviderResult<Vec<Alert>>>);

#[async_trait]
impl AlertProvider for Source {
    async fn alerts(&self) -> ProviderResult<Vec<Alert>> {
        self.0.lock().unwrap().clone()
    }
}

fn source(alerts: Vec<Alert>) -> Arc<Source> {
    Arc::new(Source(Mutex::new(Ok(alerts))))
}

fn service(source: &Arc<Source>) -> Service {
    let providers = Providers {
        alerts: vec![Sourced::new("alerts", source.clone())],
        ..Providers::default()
    };
    Service::new(providers, Vec::new(), Duration::from_millis(500))
}

/// An alert as its source keeps it: the words are those of when it began.
fn failing_check(began: u64) -> Alert {
    Alert {
        name: "EndpointFailing".into(),
        severity: "critical".into(),
        summary: "wiki is failing the health check for 3 min".into(),
        since: time::rfc3339(began),
        labels: [("name".to_string(), "wiki".to_string())].into(),
        ..Alert::default()
    }
}

/// The first of the two real cases: the text said three minutes, and the
/// alert was of six hours before.
#[tokio::test]
async fn an_alert_of_six_hours_is_never_told_as_one_of_three_minutes() {
    let service = service(&source(vec![failing_check(
        time::now_unix() - 6 * 3600 - 60,
    )]));
    let i18n = I18n::load().unwrap();
    for lang in Lang::ALL {
        let tx = Texts {
            i18n: &i18n,
            lang,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        for module in [Module::Monitoring, Module::Overview] {
            let screen = service.screen(module, &tx).await;
            let said = serde_json::to_string(&screen.blocks).unwrap();
            assert!(!said.contains("3 min"), "{module:?} {lang:?}: {said}");
            assert!(said.contains("6 h"), "{module:?} {lang:?}: {said}");
            assert!(said.contains("wiki"), "{module:?} {lang:?}: {said}");
        }
    }
    let overview = service.overview().await;
    assert!(!overview.attention[0].detail.contains("3 min"));
}

#[test]
fn a_duration_is_taken_out_of_the_words_and_a_limit_is_not() {
    for (text, plain) in [
        (
            "wiki is failing the health check for 3 min",
            "wiki is failing the health check",
        ),
        ("Target down for more than 10 minutes.", "Target down."),
        ("beta não responde há 5 minutos", "beta não responde"),
        ("beta no responde desde hace 2 horas", "beta no responde"),
        ("restarted 5 times in the last 1h30m", "restarted 5 times"),
        ("No backup (15m0s)", "No backup"),
        ("Last seen 3 hours ago on alfa", "Last seen on alfa"),
        // True whenever it is read.
        ("Latency is above 2s", "Latency is above 2s"),
        (
            "/srv has 15% free, 16 sectors",
            "/srv has 15% free, 16 sectors",
        ),
        // A duration that is what it says: nothing is left to tell.
        ("The backup took 45 min", ""),
    ] {
        assert_eq!(without_durations(text), plain, "{text}");
    }
}

fn labels(all: &[(&str, &str)]) -> BTreeMap<String, String> {
    let all = all.iter();
    all.map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

fn info(id: &str, name: &str) -> ServiceInfo {
    ServiceInfo {
        id: id.into(),
        name: name.into(),
        adapter: "web".into(),
        capabilities: Vec::new(),
        modules: Vec::new(),
        url: Some(format!("https://{id}.example.org")),
        place: None,
        runs_on: None,
        health_url: None,
        url_is_page: true,
    }
}

fn check(name: &str, healthy: bool) -> Check {
    Check {
        group: "apps".into(),
        name: name.into(),
        healthy,
        response_ms: None,
        checked_at: None,
        every_seconds: None,
    }
}

#[test]
fn an_alert_is_about_what_its_labels_name() {
    let services = [info("films", "Films")];
    let checks = [check("Films", false), check("wiki", false)];
    let known = Known {
        services: &services,
        checks: &checks,
        ..Known::default()
    };
    let of = |all: &[(&str, &str)]| known.of(&labels(all)).map(|thing| thing.id);
    let is = |id: &str| Some(id.to_string());
    assert_eq!(
        of(&[("name", "films"), ("group", "apps")]),
        is("service:films")
    );
    assert_eq!(
        of(&[("name", "wiki"), ("group", "apps")]),
        is("check:apps/wiki")
    );
    assert_eq!(
        of(&[("instance", "https://films.example.org/x")]),
        is("service:films")
    );
    assert_eq!(
        of(&[("instance", "nas:9100"), ("device", "/dev/sdb")]),
        is("stored:nas · sdb")
    );
    assert_eq!(
        of(&[("namespace", "web"), ("deployment", "site")]),
        is("work:web/site")
    );
    assert_eq!(
        of(&[("instance", "192.0.2.11:9100")]),
        is("machine:192.0.2.11")
    );
    assert_eq!(
        of(&[("instance", "alfa:9100"), ("name", "timer.service")]),
        is("part:alfa · timer.service")
    );
    assert_eq!(of(&[("severity", "critical")]), None);

    // Of a machine, only that it stopped is the failure others tell too.
    let told = |name: &str| {
        let alert = Alert {
            name: name.into(),
            labels: labels(&[("instance", "alfa:9100")]),
            ..Alert::default()
        };
        tell(alert, &known, "own")
    };
    assert_eq!(told("NodeDown").stopped, is("machine:alfa"));
    let failed = told("SystemdUnitFailed");
    assert_eq!((failed.stopped, failed.alert.id.as_str()), (None, "own"));
}

/// A checker that says what it is told to.
struct Checks(Vec<Check>);

#[async_trait]
impl CheckProvider for Checks {
    async fn checks(&self) -> ProviderResult<Vec<Check>> {
        Ok(self.0.clone())
    }
}

#[test]
fn check_app_and_alert_aliases_name_the_same_service() {
    let services = [info("hermes", "Hermes")];
    let known = Known {
        services: &services,
        ..Known::default()
    };
    for name in [
        "Hermes (API)",
        "Hermes (web)",
        "api.hermes",
        "hermes-app",
        "hermes",
    ] {
        assert_eq!(known.app(name, None).id, "service:hermes", "{name}");
        assert_eq!(known.check("apps", name).id, "service:hermes", "{name}");
    }
}

struct Down;

#[async_trait]
impl AppProber for Down {
    async fn probe(&self, _url: &str) -> Health {
        Health::Down
    }
}

#[tokio::test]
async fn a_service_with_a_failing_check_and_an_app_that_does_not_answer_is_one_card() {
    let providers = Providers {
        checks: vec![Sourced::new(
            "checks",
            Arc::new(Checks(vec![check("Plex", false)])),
        )],
        prober: Some(Arc::new(Down)),
        ..Providers::default()
    };
    let declared = vec![paapeos_core::config::AppEntry {
        place: None,
        name: "Plex".into(),
        url: "https://plex.example.org".into(),
        category: "media".into(),
    }];
    let service = Service::new(providers, declared, Duration::from_millis(500))
        .with_services(vec![info("plex", "Plex")]);
    let overview = service.overview().await;
    let plex: Vec<_> = overview
        .attention
        .iter()
        .filter(|item| item.title.eq_ignore_ascii_case("Plex"))
        .collect();
    assert_eq!(plex.len(), 1, "{:?}", overview.attention);
    assert_eq!(plex[0].severity, Health::Down);
    assert_eq!(overview.attention.len(), 1);
}

#[tokio::test]
async fn one_failure_told_by_two_sources_is_one_item() {
    let began = time::now_unix() - 7200;
    let providers = Providers {
        alerts: vec![Sourced::new("alerts", source(vec![failing_check(began)]))],
        checks: vec![Sourced::new(
            "checks",
            Arc::new(Checks(vec![check("wiki", false)])),
        )],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500));
    let overview = service.overview().await;
    let [item] = overview.attention.as_slice() else {
        panic!("{:?}", overview.attention)
    };
    assert_eq!(item.kind, AttentionKind::Check);
    assert_eq!(item.id, "check:apps/wiki");
    assert_eq!(item.since, Some(time::rfc3339(began)));
    assert_eq!(item.told_by, ["EndpointFailing"]);
    assert_eq!(item.detail, "wiki is failing the health check");
}

#[tokio::test]
async fn a_source_that_does_not_answer_makes_its_alerts_unknown_and_an_end_leaves_everywhere() {
    let source = source(vec![failing_check(time::now_unix() - 600)]);
    let service = service(&source);
    assert_eq!(service.overview().await.attention.len(), 1);
    assert_eq!(service.monitoring().await.alerts.ready().unwrap().len(), 1);

    *source.0.lock().unwrap() = Err(ProviderError::Unreachable("alerts: away".into()));
    service.caches.overview.clear();
    let monitoring = service.monitoring().await;
    assert!(monitoring.alerts.ready().is_none(), "it does not fire");
    assert_eq!(monitoring.not_known[0].source, "alerts");
    let overview = service.overview().await;
    let of = |kind| overview.attention.iter().find(|item| item.kind == kind);
    let lost = of(AttentionKind::Alert).expect("nor is it over");
    assert_eq!(lost.severity, Health::Unknown);
    assert!(lost.known_until.is_some());
    assert!(of(AttentionKind::Provider).is_some());

    // Over: neither screen has it, by one reading.
    *source.0.lock().unwrap() = Ok(Vec::new());
    service.caches.overview.clear();
    let monitoring = service.monitoring().await;
    assert!(monitoring.not_known.is_empty());
    assert_eq!(monitoring.alerts.ready().unwrap().len(), 0);
    let overview = service.overview().await;
    assert!(overview.attention.is_empty());
    assert_eq!(overview.read, monitoring.read, "one reading");
}

#[tokio::test]
async fn what_was_stopped_on_purpose_does_not_alarm_until_it_is_taken_back() {
    let store = Arc::new(MemoryStore::default());
    let source = source(vec![failing_check(time::now_unix() - 600)]);
    let service = service(&source)
        .with_state(store.clone())
        .with_audit(store.clone());
    let ops = Principal {
        name: "ops".into(),
        role: Role::Operator,
    };
    let id = service.overview().await.attention[0].id.clone();
    let mark = service.stop_on_purpose(&ops, &id, Some(8)).await.unwrap();
    assert_eq!((mark.title.as_str(), mark.by.as_str()), ("wiki", "ops"));
    assert!(mark.until.is_some());
    let overview = service.overview().await;
    assert!(overview.attention.is_empty());
    assert_eq!(overview.health, Health::Up);
    assert_eq!(overview.on_purpose, [mark]);
    let monitoring = service.monitoring().await;
    assert!(monitoring.alerts.ready().unwrap().is_empty());

    // A server that starts again remembers it.
    let again = self::service(&source).with_state(store.clone());
    assert!(again.overview().await.attention.is_empty());

    service.resume_attention(&ops, &id).await.unwrap();
    assert_eq!(service.overview().await.attention.len(), 1);
    let unknown = service.stop_on_purpose(&ops, "nothing", None).await;
    assert_eq!(unknown, Err(PurposeError::NotFound));
}

/// Two pages opened together after hours: neither is given what was so then.
#[tokio::test]
async fn what_is_far_too_old_is_waited_for_and_what_is_late_says_its_age() {
    let ago = |seconds| Instant::now() - Duration::from_secs(seconds);
    let cache = crate::Cached::new(Duration::from_secs(10));
    cache.store(ago(600), 1);
    let slow = cache.get(|| async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        2
    });
    let read = tokio::join!(slow, cache.get(|| async { 3 }));
    assert_eq!(read, (2, 2));

    let service = service(&source(Vec::new()));
    let looked = service.load_overview().await;
    service.caches.overview.store(ago(40), looked);
    let _loading = service.caches.overview.loading.lock().await;
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let screen = service.screen(Module::Overview, &tx).await;
    let said = serde_json::to_string(&screen.blocks).unwrap();
    assert!(said.contains("lab · Read 1 min ago"), "{said}");
}
