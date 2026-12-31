//! The event bus and the notification centre (ADR 15).
//!
//! [`Bus`] is the in-process bus: it implements the core's
//! [`EventSink`] port. Publishing appends the event to the durable
//! [`EventLog`] first, then moves a watch to the new sequence number. A
//! subscriber ([`Subscription`]) keeps its own cursor and reads the log in
//! pages whenever the watch moves, so:
//!
//! - **Bounded.** The bus holds no queue per subscriber: the log is the
//!   queue. A subscriber holds one page at most.
//! - **Back-pressure.** At most [`Bus::new`]'s `capacity` publishes are in
//!   flight; a publisher past that waits for a free place instead of
//!   piling work up in memory.
//! - **Nothing lost.** A slow subscriber, or one that starts again from
//!   its cursor, reads everything the log still keeps; what the retention
//!   dropped first is counted in [`EventPage::missed`]. The audit log is
//!   separate: every use case writes its audit record before it publishes,
//!   and a publish that fails never undoes or hides an audited action.
//!
//! [`Notifier`] is the notification centre's subscriber: it delivers each
//! event to the people subscribed to its topic, and moves its cursor in the
//! same store transaction. Whom an event may be told to is for
//! [`Readers`] to say.

use paapeos_core::access::{AccessPolicy, Subject};
use paapeos_core::apps::{AppId, NotifyMode};
use paapeos_core::async_trait;
use paapeos_core::events::{Event, EventKind, EventPage, Notification, Topic, SUBSCRIPTIONS_MAX};
use paapeos_core::model::time;
use paapeos_core::ports::{
    AppStore, Clock, EventLog, EventSink, NotificationStore, ProviderError, ProviderResult,
    StateStore,
};
use paapeos_core::roster::Roster;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::{watch, Semaphore};

/// The most events one page of the log holds.
pub const PAGE_MAX: usize = 200;
/// How many notifications each person keeps; older ones are dropped.
pub const NOTIFICATIONS_KEPT: usize = 500;

/// The in-process event bus over the durable log.
pub struct Bus {
    log: Arc<dyn EventLog>,
    clock: Arc<dyn Clock>,
    retention: u64,
    places: Semaphore,
    latest: watch::Sender<u64>,
    failed: AtomicU64,
    /// Streams held open by each holder, to bound them.
    streams: Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
}

/// The most streams of events a bus lets clients hold at once.
pub const STREAMS_MAX: usize = 64;
/// The most streams one holder keeps at once, so no one takes them all.
pub const STREAMS_PER_HOLDER: usize = 8;

/// Why no stream place was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamsFull {
    /// Every place of the bus is taken.
    Bus,
    /// The holder has their share.
    Holder,
}

/// A place for one stream of events, held until it is dropped.
pub struct StreamPlace {
    holder: String,
    streams: Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
}

impl Drop for StreamPlace {
    fn drop(&mut self) {
        let mut streams = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(held) = streams.get_mut(&self.holder) {
            *held = held.saturating_sub(1);
            if *held == 0 {
                streams.remove(&self.holder);
            }
        }
    }
}

impl Bus {
    /// A bus over `log`, keeping `retention` events, with at most
    /// `capacity` publishes in flight. The watch starts at the log's last
    /// event.
    ///
    /// # Errors
    ///
    /// When the log cannot be read.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_app::events::Bus;
    /// use paapeos_core::events::EventKind;
    /// use paapeos_core::ports::{EventSink, SystemClock};
    /// use paapeos_store::MemoryStore;
    /// use std::sync::Arc;
    ///
    /// let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    /// runtime.block_on(async {
    ///     let bus = Bus::new(Arc::new(MemoryStore::default()), Arc::new(SystemClock), 100, 8).await?;
    ///     let mut subscription = bus.subscribe(0);
    ///     bus.publish(EventKind::TaskFinished { task: 1, state: "succeeded".into() }).await?;
    ///     let page = subscription.next(10).await.expect("the bus is open")?;
    ///     assert_eq!(page.events[0].seq, 1);
    ///     Ok::<(), paapeos_core::ports::ProviderError>(())
    /// })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub async fn new(
        log: Arc<dyn EventLog>,
        clock: Arc<dyn Clock>,
        retention: u64,
        capacity: usize,
    ) -> ProviderResult<Bus> {
        let last = log.last().await?;
        Ok(Bus {
            log,
            clock,
            retention,
            places: Semaphore::new(capacity.max(1)),
            latest: watch::channel(last).0,
            failed: AtomicU64::new(0),
            streams: Arc::default(),
        })
    }

    /// A subscription that reads every event after `after`. A cursor past
    /// the last event (a log that started again empty, or a state file
    /// restored from an older copy) starts at the last event instead, as a
    /// page read does, so the subscriber is not left waiting in silence.
    #[must_use]
    pub fn subscribe(&self, after: u64) -> Subscription {
        Subscription {
            log: self.log.clone(),
            cursor: after.min(self.last()),
            latest: self.latest.subscribe(),
        }
    }

    /// At most `limit` (and at most [`PAGE_MAX`]) events after `after`.
    ///
    /// # Errors
    ///
    /// When the log cannot be read.
    pub async fn read(&self, after: u64, limit: usize) -> ProviderResult<EventPage> {
        self.log.read(after, limit.clamp(1, PAGE_MAX)).await
    }

    /// The sequence number of the last event published.
    #[must_use]
    pub fn last(&self) -> u64 {
        *self.latest.borrow()
    }

    /// A watch on the last event published, to wait for the next one.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.latest.subscribe()
    }

    /// A place for one stream of events held by `holder` (a caller's
    /// name): at most [`STREAMS_MAX`] in all and [`STREAMS_PER_HOLDER`] per
    /// holder.
    ///
    /// # Errors
    ///
    /// [`StreamsFull`] when no place is left.
    pub fn stream_place(&self, holder: &str) -> Result<StreamPlace, StreamsFull> {
        let mut streams = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if streams.values().sum::<usize>() >= STREAMS_MAX {
            return Err(StreamsFull::Bus);
        }
        let held = streams.entry(holder.to_string()).or_insert(0);
        if *held >= STREAMS_PER_HOLDER {
            return Err(StreamsFull::Holder);
        }
        *held += 1;
        Ok(StreamPlace {
            holder: holder.to_string(),
            streams: self.streams.clone(),
        })
    }

    /// How many publishes failed because the log could not be written.
    #[must_use]
    pub fn failures(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }
}

#[async_trait]
impl EventSink for Bus {
    async fn publish(&self, kind: EventKind) -> ProviderResult<Event> {
        let _place = self
            .places
            .acquire()
            .await
            .map_err(|_| ProviderError::Unreachable("the event bus is closed".into()))?;
        let event = match self
            .log
            .append(kind, self.clock.now_unix(), self.retention)
            .await
        {
            Ok(event) => event,
            Err(error) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
                return Err(error);
            }
        };
        self.latest.send_if_modified(|latest| {
            let newer = event.seq > *latest;
            if newer {
                *latest = event.seq;
            }
            newer
        });
        Ok(event)
    }
}

/// One subscriber's view of the bus: its cursor in the log.
pub struct Subscription {
    log: Arc<dyn EventLog>,
    cursor: u64,
    latest: watch::Receiver<u64>,
}

impl Subscription {
    /// The sequence number of the last event read.
    #[must_use]
    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    /// Waits until there are events after the cursor, then returns the next
    /// page of at most `limit` and moves the cursor past it. `None` once the
    /// bus is gone.
    ///
    /// # Errors
    ///
    /// When the log cannot be read; the cursor does not move.
    pub async fn next(&mut self, limit: usize) -> Option<ProviderResult<EventPage>> {
        loop {
            if *self.latest.borrow_and_update() > self.cursor {
                let page = match self.log.read(self.cursor, limit.clamp(1, PAGE_MAX)).await {
                    Ok(page) => page,
                    Err(error) => return Some(Err(error)),
                };
                let moved = page.next != self.cursor;
                self.cursor = page.next;
                if !page.events.is_empty() || page.missed > 0 {
                    return Some(Ok(page));
                }
                if moved {
                    continue;
                }
            }
            if self.latest.changed().await.is_err() {
                return None;
            }
        }
    }
}

/// Why a person's subscriptions were refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubscriptionError {
    /// More than [`SUBSCRIPTIONS_MAX`] topics, or one twice.
    Invalid(String),
    /// A topic whose events they could not read.
    NotTheirs(Topic),
    /// The store could not be used.
    Unavailable(String),
}

impl std::fmt::Display for SubscriptionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SubscriptionError::Invalid(message) | SubscriptionError::Unavailable(message) => {
                f.write_str(message)
            }
            SubscriptionError::NotTheirs(topic) => {
                write!(f, "you may not read what \"{topic}\" tells of")
            }
        }
    }
}

impl std::error::Error for SubscriptionError {}

/// Whether an app's event may notify anyone now: the app is enabled,
/// granted `notify`, and declares the event `notify = "opt_in"`. The
/// notification centre and the communications layer both ask this.
///
/// # Errors
///
/// When the app store cannot be read.
pub async fn app_may_notify(apps: &dyn AppStore, app: &AppId, event: &str) -> ProviderResult<bool> {
    Ok(apps.app(app).await?.is_some_and(|record| {
        record.app.enabled()
            && record.app.grants.notify
            && record
                .app
                .manifest
                .event(event)
                .is_some_and(|declared| declared.notify == NotifyMode::OptIn)
    }))
}

/// The notification centre: what each person subscribed to, their
/// notifications, and the subscriber that delivers them.
pub struct Notifier {
    bus: Arc<Bus>,
    store: Arc<dyn NotificationStore>,
    apps: Option<Arc<dyn AppStore>>,
    readers: Arc<Readers>,
    /// What each centre was told of each thing that stops.
    memory: Option<Arc<dyn StateStore>>,
}

impl Notifier {
    /// A centre over `store`, fed by `bus`. An app's events are delivered
    /// only while `apps` holds it enabled, granted `notify`, with the event
    /// declared `notify = "opt_in"`.
    #[must_use]
    pub fn new(
        bus: Arc<Bus>,
        store: Arc<dyn NotificationStore>,
        apps: Option<Arc<dyn AppStore>>,
    ) -> Notifier {
        Notifier {
            readers: Arc::new(Readers::new(None, apps.clone())),
            bus,
            store,
            apps,
            memory: None,
        }
    }

    /// Remembers in `state` what each centre was told of each thing, so that
    /// one failure told by its health, its check and an alert is one notice.
    /// Without it each of them is.
    #[must_use]
    pub fn with_memory(mut self, state: Arc<dyn StateStore>) -> Notifier {
        self.memory = Some(state);
        self
    }

    /// Who the people are, to know what a subscriber may be told: the rules
    /// of `[access]` then follow each one's role and grants (ADR 49).
    /// Without it, of what has a rule somebody is told only what the rule
    /// grants their name.
    #[must_use]
    pub fn with_roster(mut self, roster: Arc<RwLock<Roster>>) -> Notifier {
        self.readers = Arc::new(Readers::new(Some(roster), self.apps.clone()));
        self
    }

    /// The rules of `[access]` from now on, for the event log, its streams,
    /// the notifications and the relay that shares these
    /// [`readers`](Self::readers).
    pub fn set_access(&self, policy: AccessPolicy) {
        self.readers.set_access(policy);
    }

    /// Whom an event may be told to.
    #[must_use]
    pub fn readers(&self) -> &Arc<Readers> {
        &self.readers
    }

    /// A page of the event log as `subject` may read it: at most `limit`
    /// events after `after`, without those they may not be told of. It may
    /// be empty and still move [`EventPage::next`].
    ///
    /// # Errors
    ///
    /// When the log or the app store cannot be read.
    pub async fn read(
        &self,
        subject: &Subject<'_>,
        after: u64,
        limit: usize,
    ) -> ProviderResult<EventPage> {
        let mut page = self.bus.read(after, limit).await?;
        page.events = self.readers.shown(subject, page.events).await?;
        Ok(page)
    }

    /// The bus it reads.
    #[must_use]
    pub fn bus(&self) -> &Arc<Bus> {
        &self.bus
    }

    /// Writes an admission notice directly to the person's centre,
    /// independently of subscriptions or communications routing.
    ///
    /// # Errors
    ///
    /// When the private notification cannot be saved.
    pub async fn device_admitted(
        &self,
        person: &str,
        generation: u64,
        notice: EventKind,
        now: u64,
    ) -> ProviderResult<u64> {
        let owner = paapeos_core::roster::state_key(person, generation);
        self.store
            .notify_one(&owner, notice, now, NOTIFICATIONS_KEPT)
            .await
    }

    /// Writes `notice` directly into the notification centre `owner`, a
    /// person's [`state_key`](paapeos_core::roster::state_key), whatever they
    /// subscribed to; answers with its id there.
    ///
    /// # Errors
    ///
    /// When the notification cannot be saved.
    pub(crate) async fn tell_one(
        &self,
        owner: &str,
        notice: EventKind,
        now: u64,
    ) -> ProviderResult<u64> {
        self.store
            .notify_one(owner, notice, now, NOTIFICATIONS_KEPT)
            .await
    }

    /// The notification centres of who said yes to what `app` tells them
    /// alone ([`Topic::Mine`]).
    pub(crate) async fn chose_mine(&self, app: &AppId) -> ProviderResult<Vec<String>> {
        let wanted = Topic::Mine(app.clone());
        let mut centres = self.store.subscribers().await?;
        centres.retain(|(_, topics)| topics.contains(&wanted));
        Ok(centres.into_iter().map(|(centre, _)| centre).collect())
    }

    /// Takes back every yes to what `app` tells one person: another app of
    /// the same id is not the one they said it to.
    pub(crate) async fn forget_mine(&self, app: &AppId) -> ProviderResult<()> {
        let gone = Topic::Mine(app.clone());
        for (centre, mut topics) in self.store.subscribers().await? {
            if topics.contains(&gone) {
                topics.retain(|topic| *topic != gone);
                self.store.set_subscriptions(&centre, topics).await?;
            }
        }
        Ok(())
    }

    /// Writes `notice` directly into the centre of every operator of the
    /// roster, whatever they subscribed to. Operators known only to an
    /// identity provider are in no roster and are not told.
    ///
    /// # Errors
    ///
    /// When a notification cannot be saved.
    pub async fn tell_operators(&self, notice: EventKind, now: u64) -> ProviderResult<()> {
        for owner in self.readers.operators() {
            self.store
                .notify_one(&owner, notice.clone(), now, NOTIFICATIONS_KEPT)
                .await?;
        }
        Ok(())
    }

    /// Whether an app's event may become a notification now.
    async fn may_notify(&self, app: &AppId, event: &str) -> ProviderResult<bool> {
        match &self.apps {
            Some(apps) => app_may_notify(apps.as_ref(), app, event).await,
            None => Ok(false),
        }
    }

    /// Who receives `event`: everyone subscribed to its topic who may be
    /// told of it, when its topic may notify at all.
    async fn recipients(&self, event: &Event) -> ProviderResult<Vec<String>> {
        if let EventKind::AppEvent { app, event: id, .. } = &event.kind {
            if !self.may_notify(app, id.as_str()).await? {
                return Ok(Vec::new());
            }
        }
        let Some(topic) = event.kind.topic() else {
            return Ok(Vec::new());
        };
        let mut users = Vec::new();
        for (user, topics) in self.store.subscribers().await? {
            if !topics.contains(&topic) || self.readers.knows_already(&user, &event.kind) {
                continue;
            }
            let reader = self.readers.subscriber(&user);
            // Who no longer reads the lab keeps the topic and gets nothing.
            if !reader.follows(&topic) || !self.readers.tells(&reader, &event.kind).await? {
                continue;
            }
            let at = time::unix(&event.at).unwrap_or(0);
            if let Some(memory) = &self.memory {
                if !spoken::is_news(memory.as_ref(), &user, &event.kind, at).await? {
                    continue;
                }
            }
            users.push(user);
        }
        Ok(users)
    }

    /// Delivers every event after the store's cursor, page by page, and
    /// returns how many events were handled.
    ///
    /// # Errors
    ///
    /// When the log or the store cannot be used; what was delivered stays
    /// delivered, and the next call goes on from there.
    pub async fn catch_up(&self) -> ProviderResult<usize> {
        let mut handled = 0;
        loop {
            let after = self.store.delivered().await?;
            let page = self.bus.read(after, PAGE_MAX).await?;
            if page.events.is_empty() {
                return Ok(handled);
            }
            for event in &page.events {
                let users = self.recipients(event).await?;
                self.store
                    .deliver(event, &users, NOTIFICATIONS_KEPT)
                    .await?;
                handled += 1;
            }
        }
    }

    /// Delivers events as they come, until the bus is gone. Errors are
    /// retried after `retry`; nothing is skipped.
    pub async fn run(self: Arc<Notifier>, retry: std::time::Duration) {
        let mut latest = self.bus.watch();
        loop {
            latest.borrow_and_update();
            if self.catch_up().await.is_err() {
                tokio::time::sleep(retry).await;
                continue;
            }
            if latest.changed().await.is_err() {
                return;
            }
        }
    }

    /// The topics `user` subscribed to.
    ///
    /// # Errors
    ///
    /// [`SubscriptionError::Unavailable`] when the store cannot be read.
    pub async fn subscriptions(&self, user: &str) -> Result<Vec<Topic>, SubscriptionError> {
        self.store
            .subscriptions(user)
            .await
            .map_err(|error| SubscriptionError::Unavailable(error.to_string()))
    }

    /// Replaces the topics `user` subscribed to, whatever they may read:
    /// [`Service::subscribe`](crate::Service::subscribe) asks that first. An
    /// app's topic only delivers what the app was granted.
    ///
    /// # Errors
    ///
    /// [`SubscriptionError::Invalid`] for more than [`SUBSCRIPTIONS_MAX`]
    /// topics or a repeated one; [`SubscriptionError::Unavailable`] when
    /// the store cannot be written.
    pub(crate) async fn subscribe(
        &self,
        user: &str,
        topics: Vec<Topic>,
    ) -> Result<(), SubscriptionError> {
        if topics.len() > SUBSCRIPTIONS_MAX {
            return Err(SubscriptionError::Invalid(format!(
                "at most {SUBSCRIPTIONS_MAX} topics"
            )));
        }
        if let Some(unknown) = topics.iter().find(|t| matches!(t, Topic::Unknown(_))) {
            return Err(SubscriptionError::Invalid(format!(
                "\"{unknown}\" is not a topic: health, actions, apps, tasks, attention, media, app:<app id> or mine:<app id>"
            )));
        }
        if let Some(repeated) = topics
            .iter()
            .enumerate()
            .find(|(index, topic)| topics[..*index].contains(topic))
        {
            return Err(SubscriptionError::Invalid(format!(
                "\"{}\" is listed twice",
                repeated.1
            )));
        }
        self.store
            .set_subscriptions(user, topics)
            .await
            .map_err(|error| SubscriptionError::Unavailable(error.to_string()))
    }

    /// The newest `limit` notifications of `user` and how many are unread,
    /// as `subject`, who reads them, may be told now: one delivered before a
    /// rule hid its service is no longer among them. `waiting` are the access
    /// requests that still wait at `now`: the others are over and do not
    /// count as new, and two notices of the same request are one.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn list_for(
        &self,
        subject: &Subject<'_>,
        user: &str,
        unread_only: bool,
        limit: usize,
        waiting: &[String],
        now: u64,
    ) -> ProviderResult<(Vec<Notification>, u64)> {
        let all = self
            .store
            .notifications(user, false, NOTIFICATIONS_KEPT)
            .await?;
        let reader = self.readers.caller(subject);
        let mut list = self
            .readers
            .keep(&reader, all, |one| &one.event.kind)
            .await?;
        crate::device_notices::settle(&mut list, waiting, now);
        let unread = list.iter().filter(|one| !one.read).count() as u64;
        if unread_only {
            list.retain(|one| !one.read);
        }
        list.truncate(limit.clamp(1, NOTIFICATIONS_KEPT));
        Ok((list, unread))
    }

    /// The newest `limit` notifications of `user` and how many are unread,
    /// whatever the rules say. A front end asks
    /// [`list_for`](Self::list_for).
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn list(
        &self,
        user: &str,
        unread_only: bool,
        limit: usize,
    ) -> ProviderResult<(Vec<Notification>, u64)> {
        let list = self
            .store
            .notifications(user, unread_only, limit.clamp(1, NOTIFICATIONS_KEPT))
            .await?;
        Ok((list, self.store.unread(user).await?))
    }

    /// Marks one notification of `user` read, or all of them; how many
    /// changed.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    pub async fn mark_read(&self, user: &str, id: Option<u64>) -> ProviderResult<u64> {
        self.store.mark_read(user, id).await
    }

    /// Removes the notifications of `user` of one `group`
    /// ([`EventKind::group`]), or all of them; how many were removed. Every
    /// one of the group goes, also those a list shows as one.
    ///
    /// # Errors
    ///
    /// When the store cannot be read or written.
    pub async fn clear(&self, user: &str, group: Option<&str>) -> ProviderResult<u64> {
        let all = self
            .store
            .notifications(user, false, NOTIFICATIONS_KEPT)
            .await?;
        let ids: Vec<u64> = all
            .iter()
            .filter(|one| group.is_none_or(|group| one.event.kind.group() == group))
            .map(|one| one.id)
            .collect();
        self.store.clear(user, &ids).await
    }
}

pub(crate) mod confirm;
mod pool;
mod readers;
pub(crate) mod spoken;
#[cfg(test)]
mod tests;

pub use pool::{publishing_pool, PublishingAuditLog, PublishingPoolStore};
pub(crate) use readers::owner_name;
pub use readers::Readers;
