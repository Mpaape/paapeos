//! The outbox's records (see `paapeos_core::comms`), kept the same way by
//! every store, over the same [`Tables`] as the pool: each call runs in
//! one transaction and writes all or nothing.
//!
//! | Table | Key | Value |
//! |---|---|---|
//! | `comms_meta` | a name | a number |
//! | `comms_messages` | message id | the message as JSON |
//! | `comms_dedup` | recipient key, a zero byte, deduplication key | message id, created at |
//! | `comms_deliveries` | delivery id | the delivery as JSON |
//! | `comms_due` | due at, delivery id | nothing (pending and batched only) |
//! | `comms_in_flight` | delivery id | nothing (sending only) |
//! | `comms_sent` | channel, 0, address, 0, delivered at, delivery id | nothing |
//! | `comms_stats` | channel | its counters as JSON |
//!
//! The in-product channel writes into the notification centre's own table
//! (see the `platform` module), in the transaction that marks its delivery
//! delivered.
//!
//! Numbers are big-endian, so keys sort as the numbers do. Channel names,
//! addresses and user names are checked before they get here and never
//! hold a zero byte.

use crate::pool::{Entry, Table, Tables, TablesMut};
use paapeos_core::comms::{
    CentreNotice, ChannelStats, Delivery, DeliveryId, DeliveryState, DigestMerge, Enqueued,
    MessageId, NewMessage, OutboxQuery, Reason, StoredMessage,
};
use paapeos_core::events::EventKind;
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::ops::Bound;

const NEXT_MESSAGE: &[u8] = b"next_message";
const NEXT_DELIVERY: &[u8] = b"next_delivery";
/// How many deliveries a listing reads at a time while it filters.
const PAGE: usize = 256;

fn damaged(what: &str) -> ProviderError {
    ProviderError::Invalid(format!("state store: comms: {what} is damaged"))
}

fn encode<T: Serialize>(value: &T) -> ProviderResult<Vec<u8>> {
    serde_json::to_vec(value)
        .map_err(|error| ProviderError::Invalid(format!("state store: comms: {error}")))
}

fn decode<T: DeserializeOwned>(bytes: &[u8], what: &str) -> ProviderResult<T> {
    serde_json::from_slice(bytes)
        .map_err(|error| ProviderError::Invalid(format!("state store: comms: {what}: {error}")))
}

fn number(bytes: &[u8], what: &str) -> ProviderResult<u64> {
    <[u8; 8]>::try_from(bytes)
        .map(u64::from_be_bytes)
        .map_err(|_| damaged(what))
}

fn next_number(tables: &mut impl TablesMut, counter: &[u8]) -> ProviderResult<u64> {
    let next = match tables.get(Table::CommsMeta, counter)? {
        Some(bytes) => number(&bytes, "a counter")?,
        None => 1,
    };
    let after = next.checked_add(1).ok_or_else(|| damaged("a counter"))?;
    tables.put(Table::CommsMeta, counter, &after.to_be_bytes())?;
    Ok(next)
}

fn pair(first: u64, second: u64) -> [u8; 16] {
    let mut key = [0u8; 16];
    key[..8].copy_from_slice(&first.to_be_bytes());
    key[8..].copy_from_slice(&second.to_be_bytes());
    key
}

fn text_key(parts: &[&str]) -> Vec<u8> {
    let mut key = Vec::new();
    for part in parts {
        key.extend_from_slice(part.as_bytes());
        key.push(0);
    }
    key
}

fn sent_key(delivery: &Delivery) -> Vec<u8> {
    let mut key = text_key(&[&delivery.channel, &delivery.address]);
    key.extend_from_slice(&pair(delivery.updated_at, delivery.id.0));
    key
}

fn read_delivery(tables: &impl Tables, id: DeliveryId) -> ProviderResult<Option<Delivery>> {
    tables
        .get(Table::CommsDeliveries, &id.0.to_be_bytes())?
        .map(|bytes| decode(&bytes, "a delivery"))
        .transpose()
}

/// Writes `new` over `old` and keeps every index right: the due and
/// in-flight indexes follow the state, a delivery that became delivered
/// is counted for the rate limit, and an attempt that ended is counted in
/// its channel's status.
fn write_delivery(
    tables: &mut impl TablesMut,
    old: Option<&Delivery>,
    new: &Delivery,
) -> ProviderResult<()> {
    if let Some(old) = old {
        if old.state.is_waiting() {
            tables.remove(Table::CommsDue, &pair(old.due_at, old.id.0))?;
        }
        if old.state == DeliveryState::Sending {
            tables.remove(Table::CommsInFlight, &old.id.0.to_be_bytes())?;
        }
    }
    tables.put(
        Table::CommsDeliveries,
        &new.id.0.to_be_bytes(),
        &encode(new)?,
    )?;
    if new.state.is_waiting() {
        tables.put(Table::CommsDue, &pair(new.due_at, new.id.0), &[])?;
    }
    if new.state == DeliveryState::Sending {
        tables.put(Table::CommsInFlight, &new.id.0.to_be_bytes(), &[])?;
    }
    let was_delivered = old.is_some_and(|old| old.state == DeliveryState::Delivered);
    if new.state == DeliveryState::Delivered && !was_delivered {
        tables.put(Table::CommsSent, &sent_key(new), &[])?;
    }
    let attempt_ended =
        old.is_some_and(|old| old.state == DeliveryState::Sending || new.attempts > old.attempts);
    if let Some(last) = &new.last {
        if attempt_ended
            && new.state != DeliveryState::Sending
            && last.reason() != Some(Reason::Held)
        {
            let mut stats = stats(tables, &new.channel)?;
            match last {
                paapeos_core::comms::Outcome::Delivered { .. } => stats.delivered += 1,
                paapeos_core::comms::Outcome::Deferred { .. } => stats.deferred += 1,
                paapeos_core::comms::Outcome::Failed { .. } => stats.failed += 1,
            }
            stats.last = Some(last.clone());
            stats.last_at = Some(new.updated_at);
            tables.put(Table::CommsStats, new.channel.as_bytes(), &encode(&stats)?)?;
        }
    }
    Ok(())
}

fn insert(tables: &mut impl TablesMut, new: &NewMessage) -> ProviderResult<Enqueued> {
    let id = MessageId(next_number(tables, NEXT_MESSAGE)?);
    let stored = StoredMessage {
        id,
        message: new.message.clone(),
        source: new.source.clone(),
        created_at: new.created_at,
    };
    tables.put(Table::CommsMessages, &id.0.to_be_bytes(), &encode(&stored)?)?;
    if let Some(key) = &new.message.dedup_key {
        let dedup = text_key(&[&new.message.recipient.key(), key]);
        tables.put(Table::CommsDedup, &dedup, &pair(id.0, new.created_at))?;
    }
    let mut deliveries = Vec::with_capacity(new.deliveries.len());
    for planned in &new.deliveries {
        if !planned.state.is_waiting() {
            return Err(ProviderError::Invalid(
                "state store: comms: a new delivery must be pending or batched".to_string(),
            ));
        }
        let delivery = Delivery {
            id: DeliveryId(next_number(tables, NEXT_DELIVERY)?),
            message: id,
            channel: planned.channel.clone(),
            address: planned.address.clone(),
            state: planned.state,
            attempts: 0,
            due_at: planned.due_at,
            created_at: new.created_at,
            updated_at: new.created_at,
            last: planned.last.clone(),
            merged_into: None,
            version: 1,
        };
        write_delivery(tables, None, &delivery)?;
        deliveries.push(delivery.id);
    }
    Ok(Enqueued {
        message: id,
        deliveries,
        duplicate: false,
    })
}

pub(crate) fn enqueue(tables: &mut impl TablesMut, new: &NewMessage) -> ProviderResult<Enqueued> {
    if let Some(key) = &new.message.dedup_key {
        let dedup = text_key(&[&new.message.recipient.key(), key]);
        if let Some(bytes) = tables.get(Table::CommsDedup, &dedup)? {
            let bytes: [u8; 16] = bytes
                .try_into()
                .map_err(|_| damaged("a deduplication key"))?;
            let earlier = number(&bytes[..8], "a deduplication key")?;
            let at = number(&bytes[8..], "a deduplication key")?;
            if at >= new.dedup_since {
                return Ok(Enqueued {
                    message: MessageId(earlier),
                    deliveries: Vec::new(),
                    duplicate: true,
                });
            }
        }
    }
    insert(tables, new)
}

pub(crate) fn message(
    tables: &impl Tables,
    id: MessageId,
) -> ProviderResult<Option<StoredMessage>> {
    tables
        .get(Table::CommsMessages, &id.0.to_be_bytes())?
        .map(|bytes| decode(&bytes, "a message"))
        .transpose()
}

pub(crate) fn delivery(tables: &impl Tables, id: DeliveryId) -> ProviderResult<Option<Delivery>> {
    read_delivery(tables, id)
}

pub(crate) fn deliveries(
    tables: &impl Tables,
    query: &OutboxQuery,
) -> ProviderResult<Vec<Delivery>> {
    let mut found = Vec::new();
    let mut upper: Option<Vec<u8>> = query.before.map(|id| id.0.to_be_bytes().to_vec());
    while found.len() < query.limit {
        let to = match &upper {
            Some(key) => Bound::Excluded(key.as_slice()),
            None => Bound::Unbounded,
        };
        let page: Vec<Entry> =
            tables.scan(Table::CommsDeliveries, Bound::Unbounded, to, true, PAGE)?;
        let Some((last_key, _)) = page.last() else {
            break;
        };
        let next = last_key.clone();
        for (_, value) in &page {
            let delivery: Delivery = decode(value, "a delivery")?;
            if query.state.is_none_or(|state| state == delivery.state) {
                found.push(delivery);
                if found.len() == query.limit {
                    break;
                }
            }
        }
        if page.len() < PAGE {
            break;
        }
        upper = Some(next);
    }
    Ok(found)
}

pub(crate) fn due(tables: &impl Tables, now: u64, limit: usize) -> ProviderResult<Vec<Delivery>> {
    let to = pair(now, u64::MAX);
    let keys = tables.scan(
        Table::CommsDue,
        Bound::Unbounded,
        Bound::Included(&to),
        false,
        limit,
    )?;
    let mut due = Vec::with_capacity(keys.len());
    for (key, _) in keys {
        let id = number(
            key.get(8..16).ok_or_else(|| damaged("the due index"))?,
            "the due index",
        )?;
        let delivery =
            read_delivery(tables, DeliveryId(id))?.ok_or_else(|| damaged("the due index"))?;
        due.push(delivery);
    }
    Ok(due)
}

pub(crate) fn in_flight(tables: &impl Tables) -> ProviderResult<Vec<Delivery>> {
    let keys = tables.scan(
        Table::CommsInFlight,
        Bound::Unbounded,
        Bound::Unbounded,
        false,
        usize::MAX,
    )?;
    let mut sending = Vec::with_capacity(keys.len());
    for (key, _) in keys {
        let id = number(&key, "the in-flight index")?;
        let delivery =
            read_delivery(tables, DeliveryId(id))?.ok_or_else(|| damaged("the in-flight index"))?;
        sending.push(delivery);
    }
    Ok(sending)
}

/// The delivery at `expected`, or `None` when it is missing or moved on.
fn current(
    tables: &impl Tables,
    id: DeliveryId,
    expected: u64,
) -> ProviderResult<Option<Delivery>> {
    Ok(read_delivery(tables, id)?.filter(|found| found.version == expected))
}

pub(crate) fn update(
    tables: &mut impl TablesMut,
    mut delivery: Delivery,
    expected: u64,
) -> ProviderResult<bool> {
    let Some(old) = current(tables, delivery.id, expected)? else {
        return Ok(false);
    };
    delivery.version = expected + 1;
    write_delivery(tables, Some(&old), &delivery)?;
    Ok(true)
}

pub(crate) fn deliver_to_centre(
    tables: &mut impl TablesMut,
    mut delivery: Delivery,
    expected: u64,
    notice: &CentreNotice,
) -> ProviderResult<bool> {
    let Some(old) = current(tables, delivery.id, expected)? else {
        return Ok(false);
    };
    let kind = EventKind::Message {
        message_kind: notice.kind,
        priority: notice.priority,
        subject: notice.subject.clone(),
        text: notice.text.clone(),
        source: notice.source.clone(),
        delivery: notice.delivery.0,
        place: notice.place.clone(),
    };
    crate::platform::notify_one(tables, &notice.user, kind, notice.at, notice.keep)?;
    delivery.version = expected + 1;
    write_delivery(tables, Some(&old), &delivery)?;
    Ok(true)
}

pub(crate) fn merge_digest(
    tables: &mut impl TablesMut,
    merge: &DigestMerge,
) -> ProviderResult<Option<Enqueued>> {
    let mut merged = Vec::with_capacity(merge.merged.len());
    for (id, expected) in &merge.merged {
        match current(tables, *id, *expected)? {
            Some(found) if found.state == DeliveryState::Batched => merged.push(found),
            _ => return Ok(None),
        }
    }
    let enqueued = insert(tables, &merge.digest)?;
    let into = enqueued.deliveries.first().copied();
    for old in merged {
        let mut new = old.clone();
        new.state = DeliveryState::Merged;
        new.merged_into = into;
        new.updated_at = merge.digest.created_at;
        new.version = old.version + 1;
        write_delivery(tables, Some(&old), &new)?;
    }
    Ok(Some(enqueued))
}

pub(crate) fn sent_since(
    tables: &impl Tables,
    channel: &str,
    address: &str,
    since: u64,
) -> ProviderResult<Vec<u64>> {
    let prefix = text_key(&[channel, address]);
    let mut from = prefix.clone();
    from.extend_from_slice(&pair(since.saturating_add(1), 0));
    let mut to = prefix.clone();
    to.extend_from_slice(&pair(u64::MAX, u64::MAX));
    let keys = tables.scan(
        Table::CommsSent,
        Bound::Included(&from),
        Bound::Included(&to),
        false,
        usize::MAX,
    )?;
    keys.iter()
        .map(|(key, _)| {
            number(
                key.get(prefix.len()..prefix.len() + 8)
                    .ok_or_else(|| damaged("the sent index"))?,
                "the sent index",
            )
        })
        .collect()
}

pub(crate) fn stats(tables: &impl Tables, channel: &str) -> ProviderResult<ChannelStats> {
    Ok(tables
        .get(Table::CommsStats, channel.as_bytes())?
        .map(|bytes| decode(&bytes, "a channel's status"))
        .transpose()?
        .unwrap_or_default())
}

/// Removes, oldest first, at most `limit` messages whose every delivery has
/// settled (delivered, merged or dead) and last changed before `before`,
/// with their deliveries and indexes; a message still on its way or
/// uncertain stays, however old. Returns how many it removed.
pub(crate) fn prune(
    tables: &mut impl TablesMut,
    before: u64,
    limit: usize,
) -> ProviderResult<usize> {
    let mut removed = 0;
    let mut from: Option<Vec<u8>> = None;
    loop {
        let lower = match &from {
            Some(key) => Bound::Excluded(key.as_slice()),
            None => Bound::Unbounded,
        };
        let page: Vec<Entry> =
            tables.scan(Table::CommsDeliveries, lower, Bound::Unbounded, false, PAGE)?;
        let complete = page.len() < PAGE;
        let mut groups: Vec<(MessageId, Vec<Delivery>, Vec<u8>)> = Vec::new();
        for (key, value) in &page {
            let delivery: Delivery = decode(value, "a delivery")?;
            match groups.last_mut() {
                Some((message, deliveries, last)) if *message == delivery.message => {
                    deliveries.push(delivery);
                    last.clone_from(key);
                }
                _ => groups.push((delivery.message, vec![delivery], key.clone())),
            }
        }
        // A message's deliveries are numbered together; the last group of
        // a full page may go on in the next one.
        if !complete && groups.len() > 1 {
            groups.pop();
        }
        let Some((_, _, last_key)) = groups.last() else {
            return Ok(removed);
        };
        let next = last_key.clone();
        for (message, deliveries, _) in &groups {
            // Numbers grow with time: from here on, nothing is old enough.
            if deliveries
                .iter()
                .any(|delivery| delivery.created_at >= before)
            {
                return Ok(removed);
            }
            let settled = deliveries
                .iter()
                .all(|delivery| delivery.state.is_settled() && delivery.updated_at < before);
            if !settled {
                continue;
            }
            for delivery in deliveries {
                tables.remove(Table::CommsDeliveries, &delivery.id.0.to_be_bytes())?;
                if delivery.state == DeliveryState::Delivered {
                    tables.remove(Table::CommsSent, &sent_key(delivery))?;
                }
            }
            let key = message.0.to_be_bytes();
            if let Some(bytes) = tables.get(Table::CommsMessages, &key)? {
                let stored: StoredMessage = decode(&bytes, "a message")?;
                if let Some(dedup) = &stored.message.dedup_key {
                    let dedup = text_key(&[&stored.message.recipient.key(), dedup]);
                    // Only when it still names this message.
                    let names_it = tables
                        .get(Table::CommsDedup, &dedup)?
                        .is_some_and(|bytes| bytes.get(..8) == Some(&key[..]));
                    if names_it {
                        tables.remove(Table::CommsDedup, &dedup)?;
                    }
                }
                tables.remove(Table::CommsMessages, &key)?;
            }
            removed += 1;
            if removed >= limit {
                return Ok(removed);
            }
        }
        if complete {
            return Ok(removed);
        }
        from = Some(next);
    }
}

#[cfg(test)]
pub(crate) mod contract {
    //! What every outbox must do, run against each store.

    use paapeos_core::comms::{
        CentreNotice, Delivery, DeliveryState, DigestMerge, Message, MessageKind, NewDelivery,
        NewMessage, OutboxQuery, Outcome, Priority, Reason, Recipient,
    };
    use paapeos_core::events::EventKind;
    use paapeos_core::ports::{NotificationStore, OutboxStore};

    pub(crate) fn message(key: Option<&str>) -> Message {
        Message {
            kind: MessageKind::Alert,
            priority: Priority::High,
            recipient: Recipient::User("ana".into()),
            subject: "Disk full".into(),
            text: "node-1".into(),
            html: None,
            dedup_key: key.map(str::to_string),
            place: None,
        }
    }

    pub(crate) fn new(
        key: Option<&str>,
        at: u64,
        channels: &[(&str, DeliveryState)],
    ) -> NewMessage {
        NewMessage {
            message: message(key),
            source: "operator".into(),
            created_at: at,
            deliveries: channels
                .iter()
                .map(|(channel, state)| NewDelivery {
                    channel: (*channel).to_string(),
                    address: "ana@example.com".into(),
                    state: *state,
                    due_at: at,
                    last: None,
                })
                .collect(),
            dedup_since: at.saturating_sub(100),
        }
    }

    fn with(delivery: &Delivery, state: DeliveryState, last: Option<Outcome>, at: u64) -> Delivery {
        Delivery {
            state,
            last,
            updated_at: at,
            ..delivery.clone()
        }
    }

    /// What pruning must do: remove what settled before the cut, keep what
    /// is on its way or uncertain, however old, and keep what is newer.
    pub(crate) async fn prune(store: &dyn OutboxStore) {
        let settle = |state: DeliveryState| (state, state);
        let mut made = Vec::new();
        for (at, states) in [
            // Settled long ago: goes.
            (
                100,
                vec![
                    settle(DeliveryState::Delivered),
                    settle(DeliveryState::Dead),
                ],
            ),
            // Old but one delivery still pending: stays.
            (
                110,
                vec![
                    settle(DeliveryState::Delivered),
                    settle(DeliveryState::Pending),
                ],
            ),
            // Old and uncertain: stays for the operator.
            (120, vec![settle(DeliveryState::Uncertain)]),
            // Merged into a digest long ago: goes.
            (130, vec![settle(DeliveryState::Merged)]),
            // Settled, but recently: stays.
            (5000, vec![settle(DeliveryState::Delivered)]),
        ] {
            let channels: Vec<(&str, DeliveryState)> = states
                .iter()
                .map(|_| ("mail", DeliveryState::Pending))
                .collect();
            let enqueued = store
                .enqueue(new(Some(&format!("k{at}")), at, &channels))
                .await
                .unwrap();
            for (id, (_, state)) in enqueued.deliveries.iter().zip(&states) {
                let delivery = store.delivery(*id).await.unwrap().unwrap();
                if *state != DeliveryState::Pending {
                    let changed = with(&delivery, *state, None, at + 1);
                    assert!(store.update(changed, delivery.version).await.unwrap());
                }
            }
            made.push(enqueued);
        }
        assert_eq!(store.prune(1000, 100).await.unwrap(), 2);
        let kept: Vec<bool> = {
            let mut kept = Vec::new();
            for enqueued in &made {
                kept.push(store.message(enqueued.message).await.unwrap().is_some());
            }
            kept
        };
        assert_eq!(kept, [false, true, true, false, true]);
        for gone in [&made[0], &made[3]] {
            for id in &gone.deliveries {
                assert!(store.delivery(*id).await.unwrap().is_none());
            }
        }
        // The pending one is still due, and nothing more goes.
        assert_eq!(store.due(u64::MAX, 10).await.unwrap().len(), 1);
        assert_eq!(store.prune(1000, 100).await.unwrap(), 0);
        // A deduplication key of a removed message no longer holds.
        let again = store
            .enqueue(new(Some("k100"), 1001, &[("mail", DeliveryState::Pending)]))
            .await
            .unwrap();
        assert!(!again.duplicate);
        // The limit holds.
        assert_eq!(store.prune(u64::MAX, 1).await.unwrap(), 1);
    }

    pub(crate) async fn outbox(store: &dyn OutboxStore, centre: &dyn NotificationStore) {
        // Enqueue writes a message and every delivery, and indexes them.
        let first = store
            .enqueue(new(
                Some("disk/node-1"),
                1000,
                &[
                    ("mail", DeliveryState::Pending),
                    ("phone", DeliveryState::Pending),
                ],
            ))
            .await
            .unwrap();
        assert!(!first.duplicate);
        assert_eq!(first.deliveries.len(), 2);
        let stored = store.message(first.message).await.unwrap().unwrap();
        assert_eq!(stored.message.subject, "Disk full");

        // The same key within the window is a duplicate and writes nothing.
        let again = store
            .enqueue(new(
                Some("disk/node-1"),
                1050,
                &[("mail", DeliveryState::Pending)],
            ))
            .await
            .unwrap();
        assert!(again.duplicate);
        assert_eq!(again.message, first.message);
        assert!(again.deliveries.is_empty());
        // Past the window it is a new message.
        let later = store
            .enqueue(new(
                Some("disk/node-1"),
                1200,
                &[("mail", DeliveryState::Pending)],
            ))
            .await
            .unwrap();
        assert!(!later.duplicate);
        assert_ne!(later.message, first.message);

        // Due: soonest first, only what is due.
        assert!(store.due(999, 10).await.unwrap().is_empty());
        let due = store.due(1000, 10).await.unwrap();
        assert_eq!(due.len(), 2);
        assert_eq!(store.due(5000, 10).await.unwrap().len(), 3);

        // Compare and swap.
        let mail = due[0].clone();
        let sending = Delivery {
            attempts: 1,
            ..with(&mail, DeliveryState::Sending, None, 1001)
        };
        assert!(store.update(sending.clone(), mail.version).await.unwrap());
        assert!(
            !store.update(sending.clone(), mail.version).await.unwrap(),
            "stale version"
        );
        assert_eq!(store.in_flight().await.unwrap().len(), 1);
        assert_eq!(
            store.due(1000, 10).await.unwrap().len(),
            1,
            "not due while sending"
        );
        let sending = store.delivery(mail.id).await.unwrap().unwrap();
        assert_eq!(sending.version, mail.version + 1);
        let delivered = with(
            &sending,
            DeliveryState::Delivered,
            Some(Outcome::delivered("250 ok")),
            1002,
        );
        assert!(store.update(delivered, sending.version).await.unwrap());
        assert!(store.in_flight().await.unwrap().is_empty());
        assert_eq!(
            store
                .sent_since("mail", "ana@example.com", 900)
                .await
                .unwrap(),
            vec![1002]
        );
        assert!(store
            .sent_since("mail", "ana@example.com", 1002)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .sent_since("phone", "ana@example.com", 0)
            .await
            .unwrap()
            .is_empty());
        let stats = store.channel_stats("mail").await.unwrap();
        assert_eq!((stats.delivered, stats.deferred, stats.failed), (1, 0, 0));
        assert_eq!(stats.last_at, Some(1002));
        assert_eq!(store.channel_stats("nothing").await.unwrap().delivered, 0);

        // A deferral after an attempt counts; a hold does not.
        let phone = store.delivery(first.deliveries[1]).await.unwrap().unwrap();
        let held = Delivery {
            due_at: 2000,
            ..with(
                &phone,
                DeliveryState::Pending,
                Some(Outcome::deferred(Reason::Held, "quiet hours")),
                1003,
            )
        };
        assert!(store.update(held, phone.version).await.unwrap());
        assert_eq!(
            store.channel_stats("phone").await.unwrap(),
            Default::default()
        );
        let phone = store.delivery(phone.id).await.unwrap().unwrap();
        let deferred = Delivery {
            attempts: 1,
            ..with(
                &phone,
                DeliveryState::Pending,
                Some(Outcome::deferred(Reason::Timeout, "slow")),
                1004,
            )
        };
        assert!(store.update(deferred, phone.version).await.unwrap());
        assert_eq!(store.channel_stats("phone").await.unwrap().deferred, 1);

        // Listing: newest first, by state, by page.
        let all = store
            .deliveries(OutboxQuery {
                state: None,
                before: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(all.len(), 3);
        assert!(all[0].id > all[1].id);
        let delivered = store
            .deliveries(OutboxQuery {
                state: Some(DeliveryState::Delivered),
                before: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(delivered.len(), 1);
        let page = store
            .deliveries(OutboxQuery {
                state: None,
                before: Some(all[0].id),
                limit: 1,
            })
            .await
            .unwrap();
        assert_eq!(page[0].id, all[1].id);

        // The notification centre: listed once, with the delivery, atomically.
        let listed = store
            .enqueue(new(None, 3000, &[("inbox", DeliveryState::Pending)]))
            .await
            .unwrap();
        let inbox = store.delivery(listed.deliveries[0]).await.unwrap().unwrap();
        let notice = CentreNotice {
            user: "ana".into(),
            delivery: inbox.id,
            kind: MessageKind::Alert,
            priority: Priority::High,
            subject: "Disk full".into(),
            text: "node-1".into(),
            source: "operator".into(),
            place: None,
            at: 3001,
            keep: 2,
        };
        let done = with(
            &inbox,
            DeliveryState::Delivered,
            Some(Outcome::delivered("listed")),
            3001,
        );
        assert!(!store
            .deliver_to_centre(done.clone(), inbox.version + 7, notice.clone())
            .await
            .unwrap());
        assert!(
            centre
                .notifications("ana", false, 10)
                .await
                .unwrap()
                .is_empty(),
            "nothing on a stale write"
        );
        assert!(store
            .deliver_to_centre(done.clone(), inbox.version, notice.clone())
            .await
            .unwrap());
        assert!(!store
            .deliver_to_centre(done, inbox.version, notice)
            .await
            .unwrap());
        let notes = centre.notifications("ana", false, 10).await.unwrap();
        assert_eq!(notes.len(), 1);
        assert!(!notes[0].read);
        assert!(
            matches!(&notes[0].event.kind, EventKind::Message { subject, delivery, .. } if subject == "Disk full" && *delivery == inbox.id.0)
        );
        assert!(centre
            .notifications("an", false, 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(centre.unread("ana").await.unwrap(), 1);

        // A digest replaces what it collects, or nothing when one moved.
        let a = store
            .enqueue(new(None, 4000, &[("mail", DeliveryState::Batched)]))
            .await
            .unwrap();
        let b = store
            .enqueue(new(None, 4001, &[("mail", DeliveryState::Batched)]))
            .await
            .unwrap();
        let a = store.delivery(a.deliveries[0]).await.unwrap().unwrap();
        let b = store.delivery(b.deliveries[0]).await.unwrap().unwrap();
        let digest = || DigestMerge {
            digest: new(None, 5000, &[("mail", DeliveryState::Pending)]),
            merged: vec![(a.id, a.version), (b.id, b.version)],
        };
        let stale = DigestMerge {
            merged: vec![(a.id, a.version), (b.id, b.version + 1)],
            ..digest()
        };
        assert_eq!(store.merge_digest(stale).await.unwrap(), None);
        assert_eq!(
            store.delivery(a.id).await.unwrap().unwrap().state,
            DeliveryState::Batched
        );
        let merged = store.merge_digest(digest()).await.unwrap().unwrap();
        let into = merged.deliveries[0];
        for id in [a.id, b.id] {
            let delivery = store.delivery(id).await.unwrap().unwrap();
            assert_eq!(delivery.state, DeliveryState::Merged);
            assert_eq!(delivery.merged_into, Some(into));
        }
        assert_eq!(
            store.merge_digest(digest()).await.unwrap(),
            None,
            "only once"
        );
        let due: Vec<_> = store
            .due(5000, 50)
            .await
            .unwrap()
            .iter()
            .map(|d| d.id)
            .collect();
        assert!(due.contains(&into) && !due.contains(&a.id));
    }
}
