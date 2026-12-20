//! Process-local, media-scoped authorizations for native stream decoders.
//! The underlying device or browser session must remain live. A media
//! token is not part of ordinary auth and only opens its one stream.

use crate::auth::{equal, hash_token, new_token};
use paapeos_core::media_catalog::MediaContent;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use tokio::sync::{Mutex, Semaphore};

pub(crate) const COOKIE: &str = "paapeos_media";
pub(crate) const LIFETIME: u64 = 4 * 60 * 60;
const MAX_TICKETS: usize = 128;

#[derive(Clone)]
pub(crate) struct Ticket {
    digest: String,
    pub(crate) session: String,
    pub(crate) expires: u64,
    pub(crate) content: MediaContent,
    pub(crate) service: Weak<paapeos_app::Service>,
    pub(crate) reads: Arc<Semaphore>,
    pub(crate) active: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct Tickets(Mutex<HashMap<String, Ticket>>);

impl Tickets {
    pub(crate) async fn issue(
        &self,
        session: String,
        content: MediaContent,
        service: &Arc<paapeos_app::Service>,
        now: u64,
    ) -> Result<(String, String), &'static str> {
        let id = new_token().map_err(|_| "cannot create playback id")?;
        let secret = new_token().map_err(|_| "cannot create playback credential")?;
        let mut tickets = self.0.lock().await;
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

    pub(crate) async fn get(&self, id: &str, secret: &str, now: u64) -> Option<Ticket> {
        let mut tickets = self.0.lock().await;
        tickets.retain(|_, ticket| ticket.expires > now);
        let ticket = tickets.get(id)?;
        equal(ticket.digest.as_bytes(), hash_token(secret).as_bytes()).then(|| ticket.clone())
    }
}
