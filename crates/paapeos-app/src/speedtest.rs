//! The built-in speed test's coordination and persisted history.
//!
//! One run at a time per server, owned by the background worker in
//! `paaped`. The worker wakes every few seconds and immediately when an
//! operator asks for a run; a run that is due is executed with the HTTP
//! executor of `Providers::speedtest_executor`, its result is added to a
//! bounded history in the state store, and the next run is scheduled one
//! interval later. Missed cycles are not replayed: after downtime the next
//! pass runs once, never once per missed interval.

use crate::{BuiltinSpeedTest, Service};
use paapeos_core::model::time::now_unix;
use paapeos_core::model::{SpeedTestResult, SpeedTestStatus};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::Notify;

/// The state store key holding the kept history and the last run time.
const HISTORY_KEY: &str = "networking.speedtest.history";

/// Shared coordination between the request path (the action that queues a
/// run) and the single background worker of paaped.
#[derive(Default)]
pub struct SpeedTestHandle {
    gate: tokio::sync::Mutex<()>,
    running: AtomicBool,
    requested: AtomicBool,
    last_finished: AtomicU64,
    wake: Notify,
}

impl SpeedTestHandle {
    /// A new handle, shared by every Service built from the same runtime.
    #[must_use]
    pub fn new() -> SpeedTestHandle {
        SpeedTestHandle::default()
    }

    /// Whether a run is in progress right now.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Queues a run, waking the worker. Returns false when a run has already
    /// been requested or a worker holds the run gate.
    #[must_use]
    pub fn request(&self) -> bool {
        let Ok(_gate) = self.gate.try_lock() else {
            return false;
        };
        if self.requested.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.wake.notify_one();
        true
    }

    /// Waits until a run is requested or the worker's own tick wakes it.
    pub async fn notified(&self) {
        self.wake.notified().await;
    }

    fn take_request(&self) -> bool {
        self.requested.swap(false, Ordering::SeqCst)
    }

    fn last_run(&self, persisted: Option<u64>) -> Option<u64> {
        let latest = self.last_finished.load(Ordering::SeqCst);
        persisted.max((latest > 0).then_some(latest))
    }
}

/// Resets the running flag even if the future is cancelled.
struct Running<'a>(&'a SpeedTestHandle);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SpeedTestHistory {
    #[serde(default)]
    last_run_unix: Option<u64>,
    #[serde(default)]
    results: Vec<SpeedTestResult>,
}

impl Service {
    async fn read_speedtest_history(&self) -> Result<SpeedTestHistory, String> {
        let Some(store) = &self.state_store else {
            return Err("the speed test needs a state store".into());
        };
        match store.get(HISTORY_KEY).await {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes)
                .map_err(|_| "could not decode the speed test history".into()),
            Ok(None) => Ok(SpeedTestHistory::default()),
            Err(_) => Err("could not read the speed test history".into()),
        }
    }

    /// The built-in speed test's schedule, state and kept results.
    pub async fn builtin_speedtest(&self) -> BuiltinSpeedTest {
        let settings = &self.networking.speedtest;
        let history = self.read_speedtest_history().await;
        let history_error = history.as_ref().err().cloned();
        let history = history.unwrap_or_default();
        let now = now_unix();
        let last_run_unix = self.speedtest_handle.last_run(history.last_run_unix);
        let next_run_unix = if settings.enabled && history_error.is_none() {
            match last_run_unix {
                Some(last) => {
                    let next = last.saturating_add(settings.interval_minutes.saturating_mul(60));
                    Some(if next <= now { now } else { next })
                }
                None => Some(now),
            }
        } else {
            None
        };
        let keep = usize::try_from(settings.retention.max(1)).unwrap_or(usize::MAX);
        let mut results = history.results;
        results.truncate(keep);
        BuiltinSpeedTest {
            status: SpeedTestStatus {
                enabled: settings.enabled,
                running: self.speedtest_handle.is_running(),
                interval_minutes: settings.interval_minutes,
                retention: settings.retention,
                last_run_unix,
                next_run_unix,
                history_error: if settings.enabled {
                    history_error
                } else {
                    None
                },
            },
            results,
        }
    }

    /// One pass of the built-in speed test worker: runs one test when it is
    /// enabled, not already running, and either requested now or due by its
    /// schedule. Returns the stored result when it ran.
    ///
    /// # Errors
    ///
    /// A sentence when the state store cannot be read or written.
    pub async fn speedtest_tick(&self) -> Result<Option<SpeedTestResult>, String> {
        let settings = &self.networking.speedtest;
        if !settings.enabled {
            self.speedtest_handle.take_request();
            return Ok(None);
        }
        let Ok(_gate) = self.speedtest_handle.gate.try_lock() else {
            return Ok(None);
        };
        let mut history = self.read_speedtest_history().await?;
        let requested = self.speedtest_handle.take_request();
        let now = now_unix();
        let interval = settings.interval_minutes.saturating_mul(60);
        let due = requested
            || self
                .speedtest_handle
                .last_run(history.last_run_unix)
                .is_none_or(|last| now >= last.saturating_add(interval));
        if !due {
            return Ok(None);
        }
        let Some(executor) = &self.providers.speedtest_executor else {
            return Err("the built-in speed test has no executor configured".to_string());
        };
        self.speedtest_handle.running.store(true, Ordering::SeqCst);
        let _running = Running(&self.speedtest_handle);
        let result = executor.run().await;
        history.results.insert(0, result.clone());
        let keep = usize::try_from(settings.retention.max(1)).unwrap_or(usize::MAX);
        history.results.truncate(keep);
        let finished = now_unix();
        self.speedtest_handle
            .last_finished
            .store(finished, Ordering::SeqCst);
        history.last_run_unix = Some(finished);
        if let Some(store) = &self.state_store {
            let bytes = serde_json::to_vec(&history)
                .map_err(|error| format!("could not encode the speed test history: {error}"))?;
            store
                .put(HISTORY_KEY, bytes)
                .await
                .map_err(|error| format!("could not save the speed test result: {error}"))?;
        }
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::async_trait;
    use paapeos_core::config::{Networking as NetworkingConfig, SpeedTestSettings};
    use paapeos_core::ports::{Providers, SpeedTestExecutor};
    use paapeos_store::MemoryStore;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use std::time::Duration;

    struct Fake {
        runs: AtomicUsize,
    }

    #[async_trait]
    impl SpeedTestExecutor for Fake {
        async fn run(&self) -> SpeedTestResult {
            self.runs.fetch_add(1, Ordering::SeqCst);
            SpeedTestResult {
                at: Some("2026-02-03T04:05:06Z".to_string()),
                download_bits_per_second: Some(500_000_000),
                upload_bits_per_second: Some(100_000_000),
                ping_ms: Some(10.0),
                jitter_ms: None,
                server: None,
                isp: None,
                status: Some("completed".to_string()),
                bytes_downloaded: Some(1_000_000),
                bytes_uploaded: Some(250_000),
                error: None,
            }
        }
    }

    fn service(fake: Arc<Fake>, store: Arc<MemoryStore>, enabled: bool) -> Service {
        let providers = Providers {
            speedtest_executor: Some(fake),
            ..Providers::default()
        };
        let networking = NetworkingConfig {
            speedtest: SpeedTestSettings {
                enabled,
                interval_minutes: 60,
                download_url: Some("http://192.0.2.1/down".to_string()),
                upload_url: Some("http://192.0.2.1/up".to_string()),
                retention: 1,
                ..SpeedTestSettings::default()
            },
            ..NetworkingConfig::default()
        };
        Service::new(providers, Vec::new(), Duration::from_secs(5))
            .with_networking(networking)
            .with_state(store)
    }

    #[tokio::test]
    async fn the_tick_runs_when_due_and_when_requested_and_keeps_a_bounded_history() {
        let store = Arc::new(MemoryStore::default());
        let fake = Arc::new(Fake {
            runs: AtomicUsize::new(0),
        });
        let service = service(fake.clone(), store.clone(), true);
        let first = service.speedtest_tick().await.unwrap();
        assert!(first.is_some());
        assert_eq!(fake.runs.load(Ordering::SeqCst), 1);
        assert!(!service.speedtest_handle.is_running());
        // Not due yet: no second run.
        assert!(service.speedtest_tick().await.unwrap().is_none());
        assert_eq!(fake.runs.load(Ordering::SeqCst), 1);
        // An operator request runs once more, even before the interval.
        assert!(service.speedtest_handle.request());
        assert!(!service.speedtest_handle.request());
        assert!(service.speedtest_tick().await.unwrap().is_some());
        assert_eq!(fake.runs.load(Ordering::SeqCst), 2);
        // Retention is 1: only the newest result is kept.
        let data = service.builtin_speedtest().await;
        assert_eq!(data.results.len(), 1);
        assert!(data.status.enabled);
        assert!(data.status.last_run_unix.is_some());
        assert!(data.status.next_run_unix.is_some());
        assert!(!data.status.running);
    }

    #[tokio::test]
    async fn a_disabled_speed_test_never_runs() {
        let store = Arc::new(MemoryStore::default());
        let fake = Arc::new(Fake {
            runs: AtomicUsize::new(0),
        });
        let service = service(fake.clone(), store, false);
        assert!(service.speedtest_tick().await.unwrap().is_none());
        let data = service.builtin_speedtest().await;
        assert!(!data.status.enabled);
        assert!(data.status.next_run_unix.is_none());
        assert_eq!(fake.runs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn damaged_history_stops_the_scheduled_test_instead_of_repeating_it() {
        use paapeos_core::ports::StateStore;
        let store = Arc::new(MemoryStore::default());
        store
            .put(HISTORY_KEY, b"not a history".to_vec())
            .await
            .unwrap();
        let fake = Arc::new(Fake {
            runs: AtomicUsize::new(0),
        });
        let service = service(fake.clone(), store, true);
        assert!(service.speedtest_tick().await.is_err());
        assert_eq!(fake.runs.load(Ordering::SeqCst), 0);
        let data = service.builtin_speedtest().await;
        assert!(data.status.history_error.is_some());
        assert!(data.status.next_run_unix.is_none());
    }

    #[tokio::test]
    async fn only_an_operator_may_queue_an_audited_speed_test_once() {
        use crate::actions::catalog::NETWORKING_SPEEDTEST;
        use paapeos_core::api::actions::{CallRequest, ErrorKind};
        use paapeos_core::model::{AuditOutcome, Principal, Role};
        use paapeos_core::people::Asker;
        use paapeos_core::ports::AuditLog;

        let store = Arc::new(MemoryStore::default());
        let fake = Arc::new(Fake {
            runs: AtomicUsize::new(0),
        });
        let service = service(fake.clone(), store.clone(), true).with_audit(store.clone());
        let call = |role: Role| {
            Asker::person(Principal {
                name: role.slug().into(),
                role,
            })
        };
        let request = || CallRequest {
            arguments: Default::default(),
            dry_run: false,
        };
        for role in [Role::Member, Role::Viewer, Role::Machine] {
            let refused = service
                .call(&call(role), NETWORKING_SPEEDTEST, request(), None, "en")
                .await
                .unwrap_err();
            assert_eq!(refused.body.kind, ErrorKind::Forbidden);
        }
        let operator = call(Role::Operator);
        assert!(service
            .catalog()
            .await
            .iter()
            .any(|spec| spec.id == NETWORKING_SPEEDTEST));
        service
            .call(&operator, NETWORKING_SPEEDTEST, request(), None, "en")
            .await
            .unwrap();
        let duplicate = service
            .call(&operator, NETWORKING_SPEEDTEST, request(), None, "en")
            .await
            .unwrap_err();
        assert_eq!(duplicate.body.kind, ErrorKind::Conflict);
        assert_eq!(fake.runs.load(Ordering::SeqCst), 0);
        assert!(service.speedtest_tick().await.unwrap().is_some());
        assert!(service.speedtest_tick().await.unwrap().is_none());
        assert_eq!(fake.runs.load(Ordering::SeqCst), 1);
        let audit = store.recent(10).await.unwrap();
        assert!(audit
            .iter()
            .any(|event| event.action == "networking.speedtest"
                && event.actor == "operator"
                && event.outcome == AuditOutcome::Succeeded));
        assert!(audit
            .iter()
            .any(|event| event.action == "networking.speedtest"
                && event.actor == "operator"
                && event.outcome == AuditOutcome::Requested));
    }
}
