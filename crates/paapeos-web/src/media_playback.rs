//! Process-local, media-scoped authorizations for native stream decoders.
//! The underlying device session must remain live. A media
//! token is not part of ordinary auth and only opens its one stream.

use crate::auth::{hash_token, new_token, Auth, Caller};
use paapeos_app::Service;
use paapeos_core::access::Rule;
use paapeos_core::config::{Config, ServiceEntry};
use paapeos_core::credentials::ActorKind;
use paapeos_core::media_catalog::MediaContent;
use paapeos_core::session::same_secret;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use tokio::sync::Semaphore;

pub(crate) const COOKIE: &str = "paapeos_media";
pub(crate) const LIFETIME: u64 = 4 * 60 * 60;
const MAX_TICKETS: usize = 128;

/// Who a ticket was given to, and all that let them play from its source: as
/// long as it is told the same of newer settings, those do not concern the
/// ticket (ADR 49).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Given {
    /// The entry of the source, as configured: another address, option or
    /// file of its secret is another source.
    entry: ServiceEntry,
    /// The generations of the person, of who they are and of their access.
    person: (u64, u64),
    /// Every rule that names the source or the person.
    rules: BTreeMap<String, Rule>,
}

impl Given {
    /// What lets `caller` play from `source` by `service`, the whole one or
    /// what they see of it; `None` when nothing does, or when it cannot be
    /// told: a caller who is, or acts for, nobody of the roster.
    pub(crate) fn of(
        service: &Service,
        config: &Config,
        auth: &Auth,
        caller: &Caller,
        source: &str,
    ) -> Option<Given> {
        let id = service.media_service(&caller.asker(), source)?;
        let name = match caller.kind? {
            ActorKind::Person => &caller.principal.as_ref()?.name,
            _ => caller.owner.as_ref()?,
        };
        let roster = auth.roster();
        Some(Given {
            entry: config.services.iter().find(|entry| entry.id == id)?.clone(),
            person: (roster.generation(name)?, roster.access_generation(name)?),
            rules: service.rules_naming(id, name),
        })
    }
}

/// Who plays, from which source, and what let them.
#[derive(Clone)]
pub(crate) struct Playing {
    pub(crate) caller: Caller,
    pub(crate) source: String,
    pub(crate) given: Given,
}

impl Playing {
    /// Whether what `service` and `config` say now lets them play just as
    /// it did.
    fn goes_on(&self, service: &Arc<Service>, config: &Config, auth: &Auth) -> bool {
        let Some(subject) = self.caller.subject() else {
            return false;
        };
        let visible = service.visible_to(&subject);
        let view = (!visible.is_whole()).then(|| service.viewed(&visible));
        let seen = view.as_ref().unwrap_or(service);
        let now = Given::of(seen, config, auth, &self.caller, &self.source);
        now.as_ref() == Some(&self.given)
    }
}

#[derive(Clone)]
pub(crate) struct Ticket {
    digest: String,
    pub(crate) session: String,
    pub(crate) expires: u64,
    pub(crate) content: MediaContent,
    /// The whole service that answers for it: the one it was given by, then
    /// each that took over without concerning it.
    service: Weak<Service>,
    /// `None` when it cannot be told whether other settings concern it: they
    /// end it.
    playing: Option<Playing>,
    pub(crate) reads: Arc<Semaphore>,
    pub(crate) active: Arc<AtomicBool>,
}

#[derive(Default)]
struct All {
    tickets: HashMap<String, Ticket>,
    /// The whole service that serves now, once one took over from another.
    serving: Option<Weak<Service>>,
}

impl All {
    /// Whether `ticket` is answered for by the service that serves now, and
    /// not by one that was replaced while it gave it.
    fn is_current(&self, ticket: &Ticket) -> bool {
        self.serving
            .as_ref()
            .is_none_or(|serving| serving.ptr_eq(&ticket.service))
    }
}

#[derive(Default)]
pub(crate) struct Tickets(Mutex<All>);

impl Tickets {
    fn all(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `service` takes over, with `config` and the roster of `auth`: hands
    /// it the tickets that these let their holder play just as before, and
    /// ends every other one, streams already running included. Those hold
    /// the state they started with, so they would not notice that settings,
    /// and with them the rules of access, changed.
    ///
    /// The film of a ticket handed over is read as before: the entry of its
    /// source is the same, and with it all its adapter is made from.
    pub(crate) fn hand_over(&self, service: &Arc<Service>, config: &Config, auth: &Auth) {
        let mut all = self.all();
        let mut tickets = std::mem::take(&mut all.tickets);
        tickets.retain(|_, ticket| {
            let keep = all.is_current(ticket)
                && ticket
                    .playing
                    .as_ref()
                    .is_some_and(|playing| playing.goes_on(service, config, auth));
            if keep {
                ticket.service = Arc::downgrade(service);
            } else {
                ticket.active.store(false, Ordering::Relaxed);
            }
            keep
        });
        all.tickets = tickets;
        all.serving = Some(Arc::downgrade(service));
    }

    pub(crate) fn issue(
        &self,
        session: String,
        content: MediaContent,
        service: &Arc<Service>,
        playing: Option<Playing>,
        now: u64,
    ) -> Result<(String, String), &'static str> {
        let id = new_token().map_err(|_| "cannot create playback id")?;
        let secret = new_token().map_err(|_| "cannot create playback credential")?;
        let tickets = &mut self.all().tickets;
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
                playing,
                expires: now.saturating_add(LIFETIME),
                reads: Arc::new(Semaphore::new(4)),
                active: Arc::new(AtomicBool::new(true)),
            },
        );
        Ok((id, format!("{COOKIE}={secret}")))
    }

    pub(crate) fn get(&self, id: &str, secret: &str, now: u64) -> Option<Ticket> {
        let mut all = self.all();
        all.tickets.retain(|_, ticket| ticket.expires > now);
        let ticket = all.tickets.get(id).filter(|one| all.is_current(one))?;
        same_secret(ticket.digest.as_bytes(), hash_token(secret).as_bytes()).then(|| ticket.clone())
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

    fn service() -> Arc<Service> {
        Arc::new(Service::new(
            paapeos_app::Providers::default(),
            Vec::new(),
            std::time::Duration::from_secs(1),
        ))
    }

    #[test]
    fn what_cannot_be_told_ends_when_another_service_takes_over() {
        let tickets = Tickets::default();
        // The old service is still held, as a running stream holds it.
        let (old, new) = (service(), service());
        let content = MediaContent {
            size: 1,
            content_type: "video/mp4".into(),
            reader: Arc::new(Unread),
        };
        let give = |device: &str, service| {
            let (id, cookie) = tickets
                .issue(device.into(), content.clone(), service, None, 100)
                .unwrap();
            (id, cookie.split_once('=').unwrap().1.to_owned())
        };
        let (id, secret) = give("before", &old);
        let running = tickets.get(&id, &secret, 101).unwrap();
        tickets.hand_over(&new, &Config::default(), &Auth::default());
        assert!(!running.active.load(Ordering::Relaxed));
        assert!(tickets.get(&id, &secret, 102).is_none());
        // One the old service gives late, from a request it was still
        // answering, opens nothing.
        let (id, secret) = give("late", &old);
        assert!(tickets.get(&id, &secret, 102).is_none());
        let (id, secret) = give("after", &new);
        assert!(tickets.get(&id, &secret, 102).is_some());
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
            .issue("device-one".into(), content.clone(), &service, None, 100)
            .unwrap();
        let (second_id, second_cookie) = tickets
            .issue("device-two".into(), content, &service, None, 100)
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
