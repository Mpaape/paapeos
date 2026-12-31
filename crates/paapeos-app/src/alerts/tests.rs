use crate::screens::Texts;
use crate::{Providers, Service};
use async_trait::async_trait;
use paapeos_core::model::{time, Alert, Module};
use paapeos_core::ports::{AlertProvider, ProviderResult, Sourced};
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
