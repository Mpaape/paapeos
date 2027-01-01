//! The installed apps, the event log and the notifications (ADR 13,
//! ADR 15), kept the same way by every store over [`Tables`].
//!
//! | Table | Key | Value |
//! |---|---|---|
//! | `apps` | app id | the app and its secret as JSON |
//! | `meta` | `person_salt` | the value apps know people by is made with (ADR 14) |
//! | `app_manifests` | app id, a zero byte, revision | the manifest revision as JSON |
//! | `events` | sequence number | the event as JSON |
//! | `event_meta` | `next`, `first` | the next sequence number, the oldest kept |
//! | `notify_subscriptions` | person | their topics as JSON |
//! | `notifications` | person's length (2 bytes), person, sequence number | the notification as JSON |
//! | `notify_meta` | `delivered` | the last event delivered |
//!
//! A person's name is prefixed with its length in notification keys, so
//! no name is a prefix of another's range.

use crate::pool::{decode, encode, everything, number, number_key, read, Table, Tables, TablesMut};
use paapeos_core::apps::{AppId, AppRecord, ManifestRevision};
use paapeos_core::events::{Event, EventKind, EventPage, Notification, Topic};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use std::ops::Bound;

const NEXT_EVENT: &[u8] = b"next";
const FIRST_EVENT: &[u8] = b"first";
const DELIVERED: &[u8] = b"delivered";
/// In [`Table::Meta`]: the value the keys apps know people by are made with.
const PERSON_SALT: &[u8] = b"person_salt";
/// The most events one read returns.
pub(crate) const READ_MAX: usize = 1000;

// -------------------------------------------------------------------- apps

fn manifest_prefix(id: &AppId) -> Vec<u8> {
    let mut key = id.as_str().as_bytes().to_vec();
    key.push(0);
    key
}

fn manifest_key(id: &AppId, revision: u64) -> Vec<u8> {
    let mut key = manifest_prefix(id);
    key.extend_from_slice(&number_key(revision));
    key
}

/// The end of the range of keys that start with `prefix`.
fn prefix_end(prefix: &[u8]) -> Vec<u8> {
    let mut end = prefix.to_vec();
    end.push(0xff);
    end
}

pub(crate) fn apps(tables: &impl Tables) -> ProviderResult<Vec<AppRecord>> {
    everything(tables, Table::Apps)?
        .iter()
        .map(|(_, value)| decode(value, "an app"))
        .collect()
}

pub(crate) fn app(tables: &impl Tables, id: &AppId) -> ProviderResult<Option<AppRecord>> {
    read(tables, Table::Apps, id.as_str().as_bytes(), "an app")
}

pub(crate) fn put_app(
    tables: &mut impl TablesMut,
    record: &AppRecord,
    expected: Option<u64>,
) -> ProviderResult<bool> {
    let id = record.app.id();
    let found = app(tables, id)?.map(|stored| stored.app.revision);
    if found != expected {
        return Ok(false);
    }
    tables.put(Table::Apps, id.as_str().as_bytes(), &encode(record)?)?;
    let revision = ManifestRevision {
        revision: record.app.revision,
        version: record.app.manifest.app.version.clone(),
        at: record.app.updated_at,
        manifest: record.app.manifest.clone(),
    };
    let key = manifest_key(id, record.app.revision);
    if tables.get(Table::AppManifests, &key)?.is_none() {
        // A change of state or of health keeps the revision's manifest; a
        // new manifest comes with a new revision.
        let changed = match manifests(tables, id)?.last() {
            Some(last) => last.manifest != record.app.manifest,
            None => true,
        };
        if changed {
            tables.put(Table::AppManifests, &key, &encode(&revision)?)?;
        }
    }
    Ok(true)
}

pub(crate) fn remove_app(
    tables: &mut impl TablesMut,
    id: &AppId,
    expected: u64,
) -> ProviderResult<bool> {
    match app(tables, id)? {
        Some(stored) if stored.app.revision == expected => {}
        _ => return Ok(false),
    }
    tables.remove(Table::Apps, id.as_str().as_bytes())?;
    let prefix = manifest_prefix(id);
    let end = prefix_end(&prefix);
    let keys: Vec<Vec<u8>> = tables
        .scan(
            Table::AppManifests,
            Bound::Included(&prefix),
            Bound::Excluded(&end),
            false,
            usize::MAX,
        )?
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    for key in keys {
        tables.remove(Table::AppManifests, &key)?;
    }
    Ok(true)
}

pub(crate) fn manifests(tables: &impl Tables, id: &AppId) -> ProviderResult<Vec<ManifestRevision>> {
    let prefix = manifest_prefix(id);
    let end = prefix_end(&prefix);
    tables
        .scan(
            Table::AppManifests,
            Bound::Included(&prefix),
            Bound::Excluded(&end),
            false,
            usize::MAX,
        )?
        .iter()
        .map(|(_, value)| decode(value, "a manifest revision"))
        .collect()
}

pub(crate) fn person_salt(tables: &mut impl TablesMut, new: [u8; 32]) -> ProviderResult<[u8; 32]> {
    match tables.get(Table::Meta, PERSON_SALT)? {
        Some(kept) => kept.try_into().map_err(|_| {
            ProviderError::Invalid("the value people's keys are made with is damaged".into())
        }),
        None => {
            tables.put(Table::Meta, PERSON_SALT, &new)?;
            Ok(new)
        }
    }
}

// ------------------------------------------------------------------ events

fn first_event(tables: &impl Tables) -> ProviderResult<Option<u64>> {
    tables
        .scan(Table::Events, Bound::Unbounded, Bound::Unbounded, false, 1)?
        .first()
        .map(|(key, _)| number(key, "an event key"))
        .transpose()
}

fn next_event(tables: &impl Tables) -> ProviderResult<u64> {
    match tables.get(Table::EventMeta, NEXT_EVENT)? {
        Some(bytes) => number(&bytes, "the event counter"),
        None => Ok(1),
    }
}

pub(crate) fn append(
    tables: &mut impl TablesMut,
    kind: EventKind,
    unix: u64,
    retention: u64,
) -> ProviderResult<Event> {
    let seq = next_event(tables)?;
    let after = seq
        .checked_add(1)
        .ok_or_else(|| ProviderError::Invalid("state store: the event counter is full".into()))?;
    let event = Event {
        seq,
        at: time::rfc3339(unix),
        kind,
    };
    tables.put(Table::Events, &number_key(seq), &encode(&event)?)?;
    tables.put(Table::EventMeta, NEXT_EVENT, &number_key(after))?;
    // The oldest kept number is remembered, so an append costs the same
    // however long the log is: no scan, only the removals it owes.
    let mut first = match tables.get(Table::EventMeta, FIRST_EVENT)? {
        Some(bytes) => number(&bytes, "the oldest event")?,
        None => first_event(tables)?.unwrap_or(seq),
    };
    let retention = retention.max(1);
    while seq - first >= retention {
        tables.remove(Table::Events, &number_key(first))?;
        first += 1;
    }
    tables.put(Table::EventMeta, FIRST_EVENT, &number_key(first))?;
    Ok(event)
}

pub(crate) fn read_events(
    tables: &impl Tables,
    after: u64,
    limit: usize,
) -> ProviderResult<EventPage> {
    let limit = limit.min(READ_MAX);
    let first = first_event(tables)?;
    let last = next_event(tables)?.saturating_sub(1);
    let missed = match first {
        Some(first) if first > after.saturating_add(1) => first - after - 1,
        // Everything was dropped, and more happened after the cursor.
        None if last > after => last - after,
        _ => 0,
    };
    let from = number_key(after.saturating_add(1));
    let events: Vec<Event> = tables
        .scan(
            Table::Events,
            Bound::Included(&from),
            Bound::Unbounded,
            false,
            limit,
        )?
        .iter()
        .map(|(_, value)| decode(value, "an event"))
        .collect::<ProviderResult<_>>()?;
    let next = match events.last() {
        Some(event) => event.seq,
        None if missed > 0 => last,
        // A cursor past the end (a store that started again empty) comes
        // back to the end.
        None => after.min(last),
    };
    Ok(EventPage {
        events,
        next,
        missed,
    })
}

pub(crate) fn last_event(tables: &impl Tables) -> ProviderResult<u64> {
    Ok(next_event(tables)?.saturating_sub(1))
}

// ----------------------------------------------------------- notifications

fn user_prefix(user: &str) -> ProviderResult<Vec<u8>> {
    let length = u16::try_from(user.len())
        .map_err(|_| ProviderError::Invalid("state store: a name is too long".into()))?;
    let mut key = length.to_be_bytes().to_vec();
    key.extend_from_slice(user.as_bytes());
    Ok(key)
}

fn notification_key(user: &str, seq: u64) -> ProviderResult<Vec<u8>> {
    let mut key = user_prefix(user)?;
    key.extend_from_slice(&number_key(seq));
    Ok(key)
}

fn user_range(user: &str) -> ProviderResult<(Vec<u8>, Vec<u8>)> {
    let start = user_prefix(user)?;
    let mut end = start.clone();
    end.extend_from_slice(&[0xff; 9]);
    Ok((start, end))
}

pub(crate) fn subscriptions(tables: &impl Tables, user: &str) -> ProviderResult<Vec<Topic>> {
    Ok(read(
        tables,
        Table::Subscriptions,
        user.as_bytes(),
        "subscriptions",
    )?
    .unwrap_or_default())
}

pub(crate) fn set_subscriptions(
    tables: &mut impl TablesMut,
    user: &str,
    topics: &[Topic],
) -> ProviderResult<()> {
    if topics.is_empty() {
        tables.remove(Table::Subscriptions, user.as_bytes())
    } else {
        tables.put(Table::Subscriptions, user.as_bytes(), &encode(&topics)?)
    }
}

pub(crate) fn subscribers(tables: &impl Tables) -> ProviderResult<Vec<(String, Vec<Topic>)>> {
    everything(tables, Table::Subscriptions)?
        .iter()
        .map(|(key, value)| {
            let user = String::from_utf8(key.clone())
                .map_err(|_| ProviderError::Invalid("state store: a name is damaged".into()))?;
            Ok((user, decode(value, "subscriptions")?))
        })
        .collect()
}

fn user_notifications(
    tables: &impl Tables,
    user: &str,
    limit: usize,
) -> ProviderResult<Vec<(Vec<u8>, Notification)>> {
    let (start, end) = user_range(user)?;
    tables
        .scan(
            Table::Notifications,
            Bound::Included(&start),
            Bound::Excluded(&end),
            true,
            limit,
        )?
        .into_iter()
        .map(|(key, value)| Ok((key, decode(&value, "a notification")?)))
        .collect()
}

pub(crate) fn delivered(tables: &impl Tables) -> ProviderResult<u64> {
    match tables.get(Table::NotifyMeta, DELIVERED)? {
        Some(bytes) => number(&bytes, "the delivery cursor"),
        None => Ok(0),
    }
}

/// How long an approval can be undone from its notice, in seconds (ADR 86).
const UNDONE_WITHIN: u64 = 24 * 3600;

/// Drops what `user` has beyond `keep` notifications, the oldest first. One of
/// an approval that can still be undone goes after every other: those who ask
/// for access are told of too, and would push it out.
fn trim(tables: &mut impl TablesMut, user: &str, keep: usize) -> ProviderResult<()> {
    let all = user_notifications(tables, user, usize::MAX)?;
    if all.len() <= keep.max(1) {
        return Ok(());
    }
    let at = |one: &Notification| time::unix(&one.event.at).unwrap_or_default();
    let now = all.first().map_or(0, |(_, newest)| at(newest));
    let (undoable, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, one)| {
        let approval = matches!(
            one.event.kind,
            EventKind::DeviceAdmitted {
                approval: Some(_),
                ..
            }
        );
        approval && now.saturating_sub(at(one)) < UNDONE_WITHIN
    });
    for (key, _) in undoable.iter().chain(&others).skip(keep.max(1)) {
        tables.remove(Table::Notifications, key)?;
    }
    Ok(())
}

pub(crate) fn deliver(
    tables: &mut impl TablesMut,
    event: &Event,
    users: &[String],
    keep: usize,
) -> ProviderResult<()> {
    if event.seq <= delivered(tables)? {
        return Ok(());
    }
    for user in users {
        let notification = Notification {
            id: event.seq,
            read: false,
            event: event.clone(),
        };
        tables.put(
            Table::Notifications,
            &notification_key(user, event.seq)?,
            &encode(&notification)?,
        )?;
        trim(tables, user, keep)?;
    }
    tables.put(Table::NotifyMeta, DELIVERED, &number_key(event.seq))
}

/// Gives one person a notification of `kind` without writing an event:
/// it takes the next number of the event log's sequence, so it is unique
/// and sorts with the person's other notifications, and the log itself
/// only shows a gap. Used by the in-product channel of the
/// communications layer (ADR 18), inside the transaction that marks its
/// delivery delivered.
pub(crate) fn notify_one(
    tables: &mut impl TablesMut,
    user: &str,
    kind: EventKind,
    unix: u64,
    keep: usize,
) -> ProviderResult<u64> {
    let seq = next_event(tables)?;
    let after = seq
        .checked_add(1)
        .ok_or_else(|| ProviderError::Invalid("state store: the event counter is full".into()))?;
    tables.put(Table::EventMeta, NEXT_EVENT, &number_key(after))?;
    let notification = Notification {
        id: seq,
        read: false,
        event: Event {
            seq,
            at: time::rfc3339(unix),
            kind,
        },
    };
    tables.put(
        Table::Notifications,
        &notification_key(user, seq)?,
        &encode(&notification)?,
    )?;
    trim(tables, user, keep)?;
    Ok(seq)
}

pub(crate) fn notifications(
    tables: &impl Tables,
    user: &str,
    unread_only: bool,
    limit: usize,
) -> ProviderResult<Vec<Notification>> {
    let all = user_notifications(tables, user, usize::MAX)?;
    Ok(all
        .into_iter()
        .map(|(_, notification)| notification)
        .filter(|notification| !unread_only || !notification.read)
        .take(limit)
        .collect())
}

pub(crate) fn unread(tables: &impl Tables, user: &str) -> ProviderResult<u64> {
    Ok(user_notifications(tables, user, usize::MAX)?
        .iter()
        .filter(|(_, notification)| !notification.read)
        .count() as u64)
}

pub(crate) fn mark_read(
    tables: &mut impl TablesMut,
    user: &str,
    id: Option<u64>,
) -> ProviderResult<u64> {
    let mut changed = 0;
    for (key, mut notification) in user_notifications(tables, user, usize::MAX)? {
        if notification.read || id.is_some_and(|id| id != notification.id) {
            continue;
        }
        notification.read = true;
        tables.put(Table::Notifications, &key, &encode(&notification)?)?;
        changed += 1;
    }
    Ok(changed)
}

pub(crate) fn clear(tables: &mut impl TablesMut, user: &str, ids: &[u64]) -> ProviderResult<u64> {
    let mut removed = 0;
    for (key, notification) in user_notifications(tables, user, usize::MAX)? {
        if ids.contains(&notification.id) {
            tables.remove(Table::Notifications, &key)?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
pub(crate) mod contract {
    //! The behaviour every store must have, run against each of them.

    use paapeos_core::apps::{AppId, AppRecord, AppState, Grants, InstalledApp, Manifest};
    use paapeos_core::events::{EventKind, Topic};
    use paapeos_core::model::Health;
    use paapeos_core::ports::{AppStore, EventLog, NotificationStore};

    const LINK: &str = "manifest_version = 1\n[app]\nid = \"wiki\"\nversion = \"1.0.0\"\nname = \"Wiki\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\"]\n[entry]\nkind = \"link\"\nurl = \"https://wiki.example.com\"\n";

    pub(crate) fn record(revision: u64, version: &str) -> AppRecord {
        let manifest = Manifest::from_toml(&LINK.replace("1.0.0", version)).unwrap();
        AppRecord {
            app: InstalledApp {
                manifest,
                state: AppState::Enabled,
                grants: Grants::default(),
                ungranted: Vec::new(),
                endpoint: None,
                service: None,
                installed_by: "owner".to_string(),
                installed_at: 100,
                updated_at: 100 + revision,
                revision,
                health: None,
                events_cursor: None,
                origin: None,
            },
            secret: "secret".to_string(),
        }
    }

    pub(crate) async fn apps(store: &dyn AppStore) {
        let wiki = AppId::new("wiki").unwrap();
        assert!(store.apps().await.unwrap().is_empty());
        assert!(store.app(&wiki).await.unwrap().is_none());
        assert!(store.put_app(record(1, "1.0.0"), None).await.unwrap());
        assert!(
            !store.put_app(record(1, "1.0.0"), None).await.unwrap(),
            "exists"
        );
        assert!(
            !store.put_app(record(2, "1.1.0"), Some(7)).await.unwrap(),
            "stale"
        );
        assert!(store.put_app(record(2, "1.1.0"), Some(1)).await.unwrap());
        // A change of state keeps the manifest revision list as it is.
        let mut disabled = record(3, "1.1.0");
        disabled.app.state = AppState::Disabled;
        assert!(store.put_app(disabled, Some(2)).await.unwrap());
        let stored = store.app(&wiki).await.unwrap().unwrap();
        assert_eq!(stored.app.revision, 3);
        assert_eq!(stored.secret, "secret");
        let versions: Vec<String> = store
            .manifests(&wiki)
            .await
            .unwrap()
            .iter()
            .map(|r| r.version.to_string())
            .collect();
        assert_eq!(versions, ["1.0.0", "1.1.0"]);
        assert!(!store.remove_app(&wiki, 2).await.unwrap(), "stale");
        assert!(store.remove_app(&wiki, 3).await.unwrap());
        assert!(store.apps().await.unwrap().is_empty());
        assert!(store.manifests(&wiki).await.unwrap().is_empty());
        assert!(!store.remove_app(&wiki, 3).await.unwrap(), "gone");
        // Made once: what is kept stays, whatever is offered later.
        assert_eq!(store.person_salt([1; 32]).await.unwrap(), [1; 32]);
        assert_eq!(store.person_salt([2; 32]).await.unwrap(), [1; 32]);
    }

    fn health(n: u64) -> EventKind {
        EventKind::HealthChanged {
            subject: format!("service-{n}"),
            from: Health::Up,
            to: Health::Down,
        }
    }

    pub(crate) async fn events(log: &dyn EventLog) {
        assert_eq!(log.last().await.unwrap(), 0);
        let empty = log.read(0, 10).await.unwrap();
        assert!(empty.events.is_empty());
        assert_eq!((empty.next, empty.missed), (0, 0));
        for n in 1..=5 {
            let event = log.append(health(n), 1000 + n, 3).await.unwrap();
            assert_eq!(event.seq, n);
        }
        assert_eq!(log.last().await.unwrap(), 5);
        // Only the newest three are kept; a reader from 0 missed two.
        let page = log.read(0, 10).await.unwrap();
        let seqs: Vec<u64> = page.events.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [3, 4, 5]);
        assert_eq!((page.next, page.missed), (5, 2));
        let page = log.read(3, 1).await.unwrap();
        assert_eq!(page.events[0].seq, 4);
        assert_eq!((page.next, page.missed), (4, 0));
        let page = log.read(5, 10).await.unwrap();
        assert!(page.events.is_empty());
        assert_eq!((page.next, page.missed), (5, 0));
        assert_eq!(page.events.len(), 0);
        assert_eq!(
            log.read(0, 10).await.unwrap().events[0].at,
            "1970-01-01T00:16:43Z"
        );
    }

    pub(crate) async fn notifications(store: &dyn NotificationStore, log: &dyn EventLog) {
        assert!(store.subscriptions("ana").await.unwrap().is_empty());
        store
            .set_subscriptions("ana", vec![Topic::Health, Topic::Apps])
            .await
            .unwrap();
        store
            .set_subscriptions("bo", vec![Topic::Tasks])
            .await
            .unwrap();
        store.set_subscriptions("bo", vec![]).await.unwrap();
        assert_eq!(
            store.subscribers().await.unwrap(),
            vec![("ana".to_string(), vec![Topic::Health, Topic::Apps])]
        );
        assert_eq!(store.delivered().await.unwrap(), 0);
        let users = vec!["ana".to_string(), "an".to_string()];
        let mut events = Vec::new();
        for n in 1..=4 {
            events.push(log.append(health(n), 2000, 100).await.unwrap());
        }
        for event in &events {
            store.deliver(event, &users, 3).await.unwrap();
        }
        // Delivering again after a crash changes nothing.
        store.deliver(&events[1], &users, 3).await.unwrap();
        assert_eq!(store.delivered().await.unwrap(), 4);
        let ids: Vec<u64> = store
            .notifications("ana", false, 10)
            .await
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(ids, [4, 3, 2], "newest first, the oldest beyond 3 dropped");
        assert_eq!(store.notifications("an", false, 10).await.unwrap().len(), 3);
        assert_eq!(store.unread("ana").await.unwrap(), 3);
        assert_eq!(store.mark_read("ana", Some(3)).await.unwrap(), 1);
        assert_eq!(store.mark_read("ana", Some(3)).await.unwrap(), 0);
        assert_eq!(store.mark_read("ana", Some(99)).await.unwrap(), 0);
        let unread: Vec<u64> = store
            .notifications("ana", true, 10)
            .await
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(unread, [4, 2]);
        assert_eq!(store.mark_read("ana", None).await.unwrap(), 2);
        assert_eq!(store.unread("ana").await.unwrap(), 0);
        assert_eq!(
            store.unread("an").await.unwrap(),
            3,
            "another person's are theirs"
        );
        assert!(store
            .notifications("nobody", false, 10)
            .await
            .unwrap()
            .is_empty());
        // Cleared, they are gone for that person alone, read or not.
        assert_eq!(store.clear("ana", &[4, 2, 99]).await.unwrap(), 2);
        assert_eq!(store.clear("ana", &[4]).await.unwrap(), 0);
        let left: Vec<u64> = store
            .notifications("ana", false, 10)
            .await
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(left, [3]);
        assert_eq!(store.notifications("an", false, 10).await.unwrap().len(), 3);
        assert_eq!(store.clear("ana", &[]).await.unwrap(), 0);
    }
}
