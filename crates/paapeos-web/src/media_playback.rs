//! Process-local, media-scoped authorizations for native stream decoders.
//! The underlying device session must remain live. A media
//! token is not part of ordinary auth and only opens its one stream.

use crate::auth::{equal, hash_token, new_token};
use paapeos_core::media_catalog::MediaContent;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use tokio::sync::Semaphore;

pub(crate) const COOKIE: &str = "paapeos_media";
pub(crate) const LIFETIME: u64 = 4 * 60 * 60;
const MAX_TICKETS: usize = 128;

#[derive(Clone)]
pub(crate) struct Ticket {
    digest: String,
    pub(crate) session: String,
    pub(crate) expires: u64,
    pub(crate) content: MediaContent,
    /// The whole service it was given by: gone once settings are applied.
    pub(crate) service: Weak<paapeos_app::Service>,
    pub(crate) reads: Arc<Semaphore>,
    pub(crate) active: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct Tickets(Mutex<HashMap<String, Ticket>>);

impl Tickets {
    fn all(&self) -> MutexGuard<'_, HashMap<String, Ticket>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends what any service but `service` gave, streams already running
    /// included: they hold the state they started with, so they would not
    /// notice that settings, and with them the rules of access, changed.
    pub(crate) fn keep_only(&self, service: &Arc<paapeos_app::Service>) {
        self.all().retain(|_, ticket| {
            let keep = std::ptr::eq(ticket.service.as_ptr(), Arc::as_ptr(service));
            if !keep {
                ticket.active.store(false, Ordering::Relaxed);
            }
            keep
        });
    }

    pub(crate) fn issue(
        &self,
        session: String,
        content: MediaContent,
        service: &Arc<paapeos_app::Service>,
        now: u64,
    ) -> Result<(String, String), &'static str> {
        let id = new_token().map_err(|_| "cannot create playback id")?;
        let secret = new_token().map_err(|_| "cannot create playback credential")?;
        let mut tickets = self.all();
        tickets.retain(|_, ticket| {
            let keep = ticket.expires > now && ticket.session != session;
            if !keep {
                ticket.active.store(false, Ordering::Relaxed);
            }
            keep
        });
        if tickets.len() >= MAX_TICKETS {
            return Err("too many playback sessions");
        }
        tickets.insert(
            id.clone(),
            Ticket {
                digest: hash_token(&secret),
                session,
                content,
                service: Arc::downgrade(service),
                expires: now.saturating_add(LIFETIME),
                reads: Arc::new(Semaphore::new(4)),
                active: Arc::new(AtomicBool::new(true)),
            },
        );
        Ok((id, format!("{COOKIE}={secret}")))
    }

    pub(crate) fn get(&self, id: &str, secret: &str, now: u64) -> Option<Ticket> {
        let mut tickets = self.all();
        tickets.retain(|_, ticket| ticket.expires > now);
        let ticket = tickets.get(id)?;
        equal(ticket.digest.as_bytes(), hash_token(secret).as_bytes()).then(|| ticket.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::media_catalog::MediaReader;
    use paapeos_core::ports::{ProviderError, ProviderResult};

    struct Unread;
    #[paapeos_core::async_trait]
    impl MediaReader for Unread {
        async fn read(&self, _offset: u64, _length: usize) -> ProviderResult<Vec<u8>> {
            Err(ProviderError::Invalid("unexpected reader call".into()))
        }
    }

    fn service() -> Arc<paapeos_app::Service> {
        Arc::new(paapeos_app::Service::new(
            paapeos_app::Providers::default(),
            Vec::new(),
            std::time::Duration::from_secs(1),
        ))
    }

    #[test]
    fn a_running_stream_ends_when_another_service_takes_over() {
        let tickets = Tickets::default();
        // The old service is still held, as a running stream holds it.
        let (old, new) = (service(), service());
        let content = MediaContent {
            size: 1,
            content_type: "video/mp4".into(),
            reader: Arc::new(Unread),
        };
        let mut given = Vec::new();
        for (device, service) in [("before", &old), ("after", &new)] {
            let (id, cookie) = tickets
                .issue(device.into(), content.clone(), service, 100)
                .unwrap();
            let secret = cookie.split_once('=').unwrap().1.to_owned();
            let running = tickets.get(&id, &secret, 101).unwrap();
            given.push((id, secret, running));
        }
        tickets.keep_only(&new);
        for ((id, secret, running), kept) in given.iter().zip([false, true]) {
            assert_eq!(running.active.load(Ordering::Relaxed), kept);
            assert_eq!(tickets.get(id, secret, 102).is_some(), kept);
        }
    }

    #[test]
    fn a_playback_cookie_cannot_be_reused_on_another_ticket_and_expires() {
        let tickets = Tickets::default();
        let service = service();
        let content = MediaContent {
            size: 1,
            content_type: "video/mp4".into(),
            reader: Arc::new(Unread),
        };
        let (first_id, first_cookie) = tickets
            .issue("device-one".into(), content.clone(), &service, 100)
            .unwrap();
        let (second_id, second_cookie) = tickets
            .issue("device-two".into(), content, &service, 100)
            .unwrap();
        let secret = |cookie: &str| cookie.split_once('=').unwrap().1.to_owned();
        assert!(tickets
            .get(&first_id, &secret(&first_cookie), 101)
            .is_some());
        assert!(tickets
            .get(&second_id, &secret(&second_cookie), 101)
            .is_some());
        assert!(tickets
            .get(&first_id, &secret(&second_cookie), 101)
            .is_none());
        assert!(tickets
            .get(&second_id, &secret(&first_cookie), 101)
            .is_none());
        assert!(tickets
            .get(&first_id, &secret(&first_cookie), 100 + LIFETIME)
            .is_none());
    }
}
