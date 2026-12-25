//! When a certificate is renewed, how long a failure waits, and what is
//! written down about it.

use super::*;
use crate::security::SecurityPart;
use crate::{ActionLimit, Providers};
use async_trait::async_trait;
use paapeos_core::exposure::certs::Issued;
use paapeos_core::ports::{AuditLog, ProviderError, ProviderResult, StateStore};
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const NOW: u64 = 1_767_225_600;
const HOUR: u64 = 3_600;

/// An authority of the test: due until it gives a certificate.
#[derive(Default)]
struct Authority {
    fails: AtomicBool,
    renewed: AtomicBool,
    tries: AtomicUsize,
}

#[async_trait]
impl CertificateRenewer for Authority {
    async fn due(&self, _: u64) -> ProviderResult<bool> {
        Ok(!self.renewed.load(Ordering::SeqCst))
    }

    async fn renew(&self, now: u64, force: bool) -> ProviderResult<Renewal> {
        if !force && !self.due(now).await? {
            return Ok(Renewal::NotDue);
        }
        self.tries.fetch_add(1, Ordering::SeqCst);
        if self.fails.load(Ordering::SeqCst) {
            return Err(ProviderError::Invalid(
                "the authority refused:\nno record".into(),
            ));
        }
        self.renewed.store(true, Ordering::SeqCst);
        Ok(Renewal::Renewed {
            issued: Issued {
                name: "house".into(),
                scope: None,
                hosts: vec![],
                issuer: "House".into(),
                not_after: None,
                renew_at: None,
                ready: Some(true),
            },
            left: vec!["a record was left".into()],
        })
    }
}

/// A server over `store`: another one over the same store is a restart.
fn server(authority: &Arc<Authority>, store: &Arc<MemoryStore>) -> Service {
    let providers = Providers {
        renewers: vec![Source::new(
            "house",
            "House",
            authority.clone() as Arc<dyn CertificateRenewer>,
        )],
        ..Providers::default()
    };
    let part = SecurityPart {
        store: Some(store.clone()),
        ..SecurityPart::default()
    };
    Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_audit(store.clone())
        .with_action_limit(ActionLimit {
            burst: 100,
            window: Duration::from_secs(60),
        })
        .with_security(part)
}

fn person(role: Role) -> Principal {
    Principal {
        name: "ana".into(),
        role,
    }
}

/// Who did what came of it, oldest first.
async fn audited(store: &MemoryStore) -> Vec<(String, AuditOutcome)> {
    let mut events = store.recent(50).await.unwrap();
    events.reverse();
    assert!(events
        .iter()
        .all(|e| e.action == RENEW_ACTION && e.target == "house"));
    events.into_iter().map(|e| (e.actor, e.outcome)).collect()
}

#[test]
fn the_wait_doubles_up_to_a_day() {
    let hours: Vec<u64> = [0, 1, 2, 3, 4, 5, 6, u32::MAX]
        .map(|failures| wait(failures) / HOUR)
        .to_vec();
    assert_eq!(hours, [1, 1, 2, 4, 8, 16, 24, 24]);
}

#[tokio::test]
async fn one_that_is_due_is_renewed_once_and_audited() {
    let (authority, store) = (
        Arc::new(Authority::default()),
        Arc::new(MemoryStore::default()),
    );
    let service = server(&authority, &store);
    assert_eq!(service.renew_tick(NOW).await, Ok(1));
    assert_eq!(service.renew_tick(NOW + 60).await, Ok(0));
    assert_eq!(service.renew_tick(NOW + 90 * 86_400).await, Ok(0));
    assert_eq!(authority.tries.load(Ordering::SeqCst), 1);
    assert_eq!(
        audited(&store).await,
        [
            ("paapeos".to_string(), AuditOutcome::Requested),
            ("paapeos".to_string(), AuditOutcome::Succeeded),
        ]
    );
    let status = &service.renewals().await[0];
    assert_eq!((status.failures, status.running), (0, false));
    assert_eq!(status.error.as_deref(), Some("a record was left"));
}

#[tokio::test]
async fn a_failure_waits_longer_each_time_through_a_restart_too() {
    let (authority, store) = (
        Arc::new(Authority::default()),
        Arc::new(MemoryStore::default()),
    );
    authority.fails.store(true, Ordering::SeqCst);
    let tries = || authority.tries.load(Ordering::SeqCst);
    let mut at = NOW;
    for (failures, hours) in [(1, 1), (2, 2), (3, 4)] {
        // Each pass over a server that has just started.
        assert_eq!(server(&authority, &store).renew_tick(at).await, Ok(0));
        assert_eq!(tries(), failures);
        let before = server(&authority, &store);
        assert_eq!(before.renew_tick(at + hours * HOUR - 1).await, Ok(0));
        assert_eq!(tries(), failures, "not before its wait is over");
        let status = &before.renewals().await[0];
        assert_eq!(status.failures as usize, failures);
        assert_eq!(status.next_try, Some(at + hours * HOUR));
        assert_eq!(
            status.error.as_deref(),
            Some("the authority refused: no record")
        );
        at += hours * HOUR;
    }
    authority.fails.store(false, Ordering::SeqCst);
    assert_eq!(server(&authority, &store).renew_tick(at).await, Ok(1));
    let last = audited(&store).await;
    assert_eq!(last.len(), 8);
    assert_eq!(last[7].1, AuditOutcome::Succeeded);
    assert_eq!(server(&authority, &store).renewals().await[0].failures, 0);
}

#[tokio::test]
async fn without_a_place_to_write_the_try_down_there_is_none() {
    let (authority, store) = (
        Arc::new(Authority::default()),
        Arc::new(MemoryStore::default()),
    );
    let mut service = server(&authority, &store);
    service.security.store = None;
    assert!(service.renew_tick(NOW).await.is_err());
    let mut service = server(&authority, &store);
    service.audit_log = None;
    assert!(service.renew_tick(NOW).await.is_err());
    let key = format!("{KEY}house");
    store.put(&key, b"not a record".to_vec()).await.unwrap();
    let service = server(&authority, &store);
    assert!(service.renew_tick(NOW).await.is_err());
    let status = &service.renewals().await[0];
    assert!(status.failures > 0 && status.error.is_some(), "{status:?}");
    assert_eq!(authority.tries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_operator_renews_now_without_waiting_and_nobody_else_does() {
    use crate::actions::catalog::CERTIFICATES_RENEW;
    use paapeos_core::api::actions::{CallRequest, ErrorKind};
    use paapeos_core::people::Asker;

    let (authority, store) = (
        Arc::new(Authority::default()),
        Arc::new(MemoryStore::default()),
    );
    let service = server(&authority, &store);
    let call = |role: Role, id: &'static str| {
        let service = &service;
        async move {
            let arguments = serde_json::json!({ "service": id });
            let request = CallRequest {
                arguments: arguments.as_object().unwrap().clone(),
                dry_run: false,
            };
            let asker = Asker::person(person(role));
            let called = service
                .call(&asker, CERTIFICATES_RENEW, request, None, "en")
                .await;
            called.map(|_| ()).map_err(|error| error.body.kind)
        }
    };
    for role in [Role::Member, Role::Viewer, Role::Machine] {
        assert_eq!(call(role, "house").await, Err(ErrorKind::Forbidden));
    }
    assert_eq!(call(Role::Operator, "nas").await, Err(ErrorKind::Invalid));
    assert!(service
        .catalog()
        .await
        .iter()
        .any(|spec| spec.id == CERTIFICATES_RENEW));

    // A device let in today asks for none (ADR 86).
    let since = paapeos_core::model::time::now_unix();
    let today = crate::audit::AuditContext::new(paapeos_core::model::AuditVia::Web, None)
        .with_first_day(Some(crate::sessions::FirstDay { since }));
    let asked = crate::audit::within(today, call(Role::Operator, "house")).await;
    assert_eq!(asked, Err(ErrorKind::Forbidden));

    // One is in place and its last try was a moment ago.
    assert_eq!(service.renew_tick(NOW).await, Ok(1));
    assert_eq!(call(Role::Operator, "house").await, Ok(()));
    assert!(service.renewals().await[0].running);
    assert_eq!(call(Role::Operator, "house").await, Err(ErrorKind::Invalid));
    assert_eq!(service.renew_tick(NOW + 1).await, Ok(1));
    assert!(!service.renewals().await[0].running);
    assert_eq!(service.renew_tick(NOW + 2).await, Ok(0));
    assert_eq!(authority.tries.load(Ordering::SeqCst), 2);
    let events = store.recent(1).await.unwrap();
    assert_eq!(events[0].actor, "ana", "the result is of who asked");
    assert_eq!(events[0].outcome, AuditOutcome::Succeeded);
}

#[tokio::test]
async fn the_screen_says_how_it_goes_and_offers_it_to_an_operator() {
    use crate::screens::{security::certificate_blocks, Texts};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::presentation::ui::{Block, Cell};

    let (authority, store) = (
        Arc::new(Authority::default()),
        Arc::new(MemoryStore::default()),
    );
    authority.fails.store(true, Ordering::SeqCst);
    let service = server(&authority, &store);
    service.renew_tick(NOW).await.unwrap();
    let certificates = service.security().await.certificates.clone();
    let i18n = I18n::load().unwrap();
    for (role, commands) in [(Role::Operator, 1), (Role::Viewer, 0)] {
        let caller = person(role);
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: Some(&caller),
            asker: &paapeos_core::people::NOBODY,
        };
        let blocks = certificate_blocks(&tx, &certificates, NOW);
        let rows = blocks
            .iter()
            .find_map(|block| match block {
                Block::Table { title, rows, .. } if *title == tx.t("security.renewals") => {
                    Some(rows)
                }
                _ => None,
            })
            .expect("the table");
        let cells = &rows[0];
        assert!(cells.contains(&Cell::text("the authority refused: no record")));
        let offered = cells.iter().filter(|c| matches!(c, Cell::Command { .. }));
        assert_eq!(offered.count(), commands);
    }
}

/// Due, and an operator asks for it while it says so.
struct AskedMeanwhile {
    handle: Arc<RenewalHandle>,
    forced: Mutex<Vec<bool>>,
    /// Lets the operator's request in, and waits until it is there.
    service: std::sync::OnceLock<std::sync::Weak<Service>>,
}

#[async_trait]
impl CertificateRenewer for AskedMeanwhile {
    async fn due(&self, _: u64) -> ProviderResult<bool> {
        let service = self.service.get().and_then(std::sync::Weak::upgrade);
        let service = service.expect("the server");
        service
            .ask_renewal(&person(Role::Operator), "house")
            .await
            .expect("nothing is going on yet");
        assert!(self.handle.is_running("house"));
        Ok(true)
    }

    async fn renew(&self, now: u64, force: bool) -> ProviderResult<Renewal> {
        held(&self.forced).push(force);
        Authority::default().renew(now, force).await
    }
}

#[tokio::test]
async fn a_renewal_asked_for_as_one_begins_is_of_whoever_asked() {
    let store = Arc::new(MemoryStore::default());
    let mut service = server(&Arc::default(), &store);
    let renewer = Arc::new(AskedMeanwhile {
        handle: service.security.renewals.clone(),
        forced: Mutex::default(),
        service: std::sync::OnceLock::new(),
    });
    service.providers.renewers = vec![Source::new(
        "house",
        "House",
        renewer.clone() as Arc<dyn CertificateRenewer>,
    )];
    let service = Arc::new(service);
    renewer.service.set(Arc::downgrade(&service)).unwrap();
    assert_eq!(service.renew_tick(NOW).await, Ok(1));
    assert_eq!(*held(&renewer.forced), [true]);
    assert_eq!(
        audited(&store).await,
        [
            ("ana".to_string(), AuditOutcome::Requested),
            ("ana".to_string(), AuditOutcome::Succeeded),
        ]
    );
    assert!(!renewer.handle.is_running("house"));
}
