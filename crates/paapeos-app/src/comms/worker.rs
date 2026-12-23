//! The worker: digests, deliveries, retries and what a restart finds.

use super::{unavailable, Comms, CommsError, WORKER};
use paapeos_core::comms::{
    digest_text, jitter_seed, AddressKind, Delivery, DeliveryState, DigestMerge, Envelope, Message,
    MessageKind, NewDelivery, NewMessage, Outcome, Reason,
};
use paapeos_core::model::AuditOutcome;
use std::collections::{BTreeMap, BTreeSet};

/// The most deliveries one pass takes.
const BATCH: usize = 100;
/// The most messages one prune removes.
pub const PRUNE_BATCH: usize = 1000;

/// What one pass of the worker did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TickReport {
    /// Digests written from batched deliveries.
    pub digests: usize,
    /// Deliveries the channels took.
    pub delivered: usize,
    /// Deliveries to try again later.
    pub deferred: usize,
    /// Deliveries held by quiet hours or the rate limit.
    pub held: usize,
    /// Deliveries that are now dead.
    pub dead: usize,
    /// Deliveries that are now uncertain.
    pub uncertain: usize,
}

/// What became of one delivery.
enum Done {
    Delivered,
    /// Deferred; `unreachable` when its channel could not be reached.
    Deferred {
        unreachable: bool,
    },
    Held,
    Dead,
    Uncertain,
    Skipped,
}

impl Comms {
    /// What a restart found: every delivery left `sending`. On a channel
    /// that cannot show it twice it is pending again; on any other it is
    /// uncertain (it may have gone), audited, and waits for an operator.
    /// Returns how many were found.
    ///
    /// # Errors
    ///
    /// [`CommsError::Unavailable`] when the outbox or the audit log cannot
    /// be used.
    pub async fn recover(&self) -> Result<usize, CommsError> {
        let found = self.store.in_flight().await.map_err(unavailable)?;
        let now = self.clock.now_unix();
        for delivery in &found {
            let exactly_once = self
                .channels
                .get(&delivery.channel)
                .is_some_and(|channel| channel.exactly_once());
            let interrupted = Outcome::deferred(
                Reason::Interrupted,
                "the server stopped while it was being handed over",
            );
            let next = if exactly_once {
                Delivery {
                    state: DeliveryState::Pending,
                    due_at: now,
                    updated_at: now,
                    last: Some(interrupted),
                    ..delivery.clone()
                }
            } else {
                Delivery {
                    state: DeliveryState::Uncertain,
                    updated_at: now,
                    last: Some(interrupted),
                    ..delivery.clone()
                }
            };
            if self
                .store
                .update(next, delivery.version)
                .await
                .map_err(unavailable)?
                && !exactly_once
            {
                self.record(
                    WORKER,
                    super::actions::DELIVERY,
                    &format!("delivery {} on {}", delivery.id, delivery.channel),
                    AuditOutcome::Failed(
                        "uncertain: the server stopped while handing it over; an operator decides whether to send it again"
                            .to_string(),
                    ),
                )
                .await?;
            }
        }
        Ok(found.len())
    }

    /// Removes from the outbox the messages that settled more than
    /// `[comms] outbox_days` ago, at most [`PRUNE_BATCH`] in one call;
    /// nothing when it keeps everything. A message with a delivery still on
    /// its way or uncertain is never removed. Returns how many went.
    ///
    /// # Errors
    ///
    /// [`CommsError::Unavailable`] when the outbox cannot be used.
    pub async fn prune(&self) -> Result<usize, CommsError> {
        let Some(before) = self.settings().prune_before(self.clock.now_unix()) else {
            return Ok(0);
        };
        self.store
            .prune(before, PRUNE_BATCH)
            .await
            .map_err(unavailable)
    }

    /// One pass: writes the digests that are due, then hands each due
    /// delivery to its channel.
    ///
    /// # Errors
    ///
    /// [`CommsError::Unavailable`] when the outbox cannot be used; what
    /// was done stays done.
    pub async fn tick(&self) -> Result<TickReport, CommsError> {
        let mut report = TickReport::default();
        let now = self.clock.now_unix();
        let due = self.store.due(now, BATCH).await.map_err(unavailable)?;
        let (batched, pending): (Vec<Delivery>, Vec<Delivery>) = due
            .into_iter()
            .partition(|delivery| delivery.state == DeliveryState::Batched);
        report.digests = self.digests(batched, now).await?;
        // The digests just written are due now.
        let pending = if report.digests > 0 {
            self.store
                .due(now, BATCH)
                .await
                .map_err(unavailable)?
                .into_iter()
                .filter(|delivery| delivery.state == DeliveryState::Pending)
                .collect()
        } else {
            pending
        };
        // A channel that could not be reached is not tried again in this
        // pass: each try may cost its whole timeout, and the worker sends
        // one delivery at a time, so the other channels would wait.
        let mut unreachable: BTreeSet<String> = BTreeSet::new();
        for delivery in pending {
            let done = if unreachable.contains(&delivery.channel) {
                let until = now + self.settings().retry.base_seconds.max(1);
                self.hold(
                    &delivery,
                    until,
                    "held: its channel could not be reached a moment ago",
                )
                .await?
            } else {
                let channel = delivery.channel.clone();
                let done = self.deliver(delivery).await?;
                if matches!(done, Done::Deferred { unreachable: true }) {
                    unreachable.insert(channel);
                }
                done
            };
            match done {
                Done::Delivered => report.delivered += 1,
                Done::Deferred { .. } => report.deferred += 1,
                Done::Held => report.held += 1,
                Done::Dead => report.dead += 1,
                Done::Uncertain => report.uncertain += 1,
                Done::Skipped => {}
            }
        }
        Ok(report)
    }

    /// Collects batched deliveries into one digest per channel and
    /// address; returns how many digests were written.
    async fn digests(&self, batched: Vec<Delivery>, now: u64) -> Result<usize, CommsError> {
        let mut groups: BTreeMap<(String, String), Vec<Delivery>> = BTreeMap::new();
        for delivery in batched {
            groups
                .entry((delivery.channel.clone(), delivery.address.clone()))
                .or_default()
                .push(delivery);
        }
        let mut written = 0;
        for ((channel, address), deliveries) in groups {
            let mut messages: Vec<Message> = Vec::with_capacity(deliveries.len());
            for delivery in &deliveries {
                if let Some(stored) = self
                    .store
                    .message(delivery.message)
                    .await
                    .map_err(unavailable)?
                {
                    messages.push(stored.message);
                }
            }
            let Some(first) = messages.first() else {
                continue;
            };
            let (subject, text) = digest_text(&messages);
            let digest = Message {
                kind: MessageKind::Digest,
                priority: messages
                    .iter()
                    .map(|message| message.priority)
                    .max()
                    .unwrap_or_default(),
                recipient: first.recipient.clone(),
                subject,
                text,
                html: None,
                dedup_key: None,
                place: None,
            };
            let merge = DigestMerge {
                digest: NewMessage {
                    message: digest,
                    source: WORKER.to_string(),
                    created_at: now,
                    deliveries: vec![NewDelivery {
                        channel,
                        address,
                        state: DeliveryState::Pending,
                        due_at: now,
                        last: None,
                    }],
                    dedup_since: now,
                },
                merged: deliveries.iter().map(|d| (d.id, d.version)).collect(),
            };
            if self
                .store
                .merge_digest(merge)
                .await
                .map_err(unavailable)?
                .is_some()
            {
                written += 1;
            }
        }
        Ok(written)
    }

    /// Writes `next` over `delivery`; `false` when it changed meanwhile.
    async fn save(&self, delivery: &Delivery, next: Delivery) -> Result<bool, CommsError> {
        self.store
            .update(next, delivery.version)
            .await
            .map_err(unavailable)
    }

    /// Holds a delivery until `until`, for `why`, without counting an
    /// attempt.
    async fn hold(&self, delivery: &Delivery, until: u64, why: &str) -> Result<Done, CommsError> {
        let next = Delivery {
            due_at: until,
            updated_at: self.clock.now_unix(),
            last: Some(Outcome::deferred(Reason::Held, why)),
            ..delivery.clone()
        };
        Ok(if self.save(delivery, next).await? {
            Done::Held
        } else {
            Done::Skipped
        })
    }

    /// One delivery, from due to its outcome.
    async fn deliver(&self, delivery: Delivery) -> Result<Done, CommsError> {
        let now = self.clock.now_unix();
        let Some(channel) = self.channels.get(&delivery.channel).cloned() else {
            let outcome = Outcome::failed(
                Reason::Policy,
                format!("the channel {} is no longer configured", delivery.channel),
            );
            return self
                .settle(&delivery, delivery.attempts, outcome, false)
                .await;
        };
        let Some(stored) = self
            .store
            .message(delivery.message)
            .await
            .map_err(unavailable)?
        else {
            let outcome = Outcome::failed(Reason::Invalid, "its message is no longer kept");
            return self
                .settle(&delivery, delivery.attempts, outcome, false)
                .await;
        };
        let message = &stored.message;
        if let Some(until) = self
            .settings()
            .quiet_hours
            .as_ref()
            .and_then(|quiet| quiet.until(now, message.kind, message.priority))
        {
            return self
                .hold(&delivery, until, "held through quiet hours")
                .await;
        }
        let limit = self.settings().rate_limit;
        if limit.per_recipient > 0 {
            let since = now.saturating_sub(limit.window_seconds);
            let sent = self
                .store
                .sent_since(&delivery.channel, &delivery.address, since)
                .await
                .map_err(unavailable)?;
            if let Some(until) = limit.wait_until(now, &sent) {
                return self
                    .hold(&delivery, until, "held by the rate limit of its recipient")
                    .await;
            }
        }
        let attempt = delivery.attempts + 1;
        let envelope = Envelope {
            delivery: delivery.id,
            message_id: delivery.message,
            attempt,
            // The notification centre leads to the place by itself.
            message: if channel.address_kind() == AddressKind::User {
                message.clone()
            } else {
                self.with_address(message.clone())
            },
            address: delivery.address.clone(),
            source: stored.source.clone(),
            created_at: stored.created_at,
        };
        let exactly_once = channel.exactly_once();
        let prepared = match channel.prepare(&envelope).await {
            Ok(prepared) => prepared,
            // Nothing went: the attempt counts, its outcome is final.
            Err(outcome) => return self.settle(&delivery, attempt, outcome, exactly_once).await,
        };
        // The mark that makes a restart treat it as possibly sent is
        // committed before the hand-over, never after.
        let sending = Delivery {
            state: DeliveryState::Sending,
            attempts: attempt,
            updated_at: now,
            ..delivery.clone()
        };
        if !self.save(&delivery, sending).await? {
            return Ok(Done::Skipped);
        }
        let Some(sending) = self
            .store
            .delivery(delivery.id)
            .await
            .map_err(unavailable)?
        else {
            return Ok(Done::Skipped);
        };
        let outcome = prepared.commit().await;
        self.settle(&sending, attempt, outcome, exactly_once).await
    }

    /// Records how an attempt ended, from the delivery as it was read.
    async fn settle(
        &self,
        delivery: &Delivery,
        attempts: u32,
        outcome: Outcome,
        exactly_once: bool,
    ) -> Result<Done, CommsError> {
        let now = self.clock.now_unix();
        let (state, due_at, done) = match &outcome {
            Outcome::Delivered { .. } => {
                (DeliveryState::Delivered, delivery.due_at, Done::Delivered)
            }
            Outcome::Deferred {
                reason: Reason::Interrupted,
                ..
            } if !exactly_once => (DeliveryState::Uncertain, delivery.due_at, Done::Uncertain),
            Outcome::Deferred { retry_after, .. } if attempts < self.settings().retry.attempts => {
                let wait = self
                    .settings()
                    .retry
                    .backoff(attempts, jitter_seed(delivery.id.0, attempts))
                    .max(retry_after.unwrap_or(0));
                let unreachable = matches!(
                    outcome.reason(),
                    Some(Reason::Unreachable | Reason::Timeout)
                );
                (
                    DeliveryState::Pending,
                    now + wait,
                    Done::Deferred { unreachable },
                )
            }
            Outcome::Deferred { .. } | Outcome::Failed { .. } => {
                (DeliveryState::Dead, delivery.due_at, Done::Dead)
            }
        };
        let next = Delivery {
            state,
            attempts,
            due_at,
            updated_at: now,
            last: Some(outcome.clone()),
            ..delivery.clone()
        };
        if !self.save(delivery, next).await? {
            // The channel wrote the outcome itself (the notification
            // centre), or an operator moved it: nothing to add.
            return Ok(
                match self
                    .store
                    .delivery(delivery.id)
                    .await
                    .map_err(unavailable)?
                {
                    Some(found) if found.state == DeliveryState::Delivered => Done::Delivered,
                    _ => Done::Skipped,
                },
            );
        }
        if matches!(done, Done::Dead | Done::Uncertain) {
            let why = match done {
                Done::Dead => format!(
                    "dead after {attempts} attempt(s): {} {}",
                    outcome.reason().map_or("", |r| r.slug()),
                    outcome.detail()
                ),
                _ => format!("uncertain: {}", outcome.detail()),
            };
            self.record(
                WORKER,
                super::actions::DELIVERY,
                &format!("delivery {} on {}", delivery.id, delivery.channel),
                AuditOutcome::Failed(why),
            )
            .await?;
        }
        Ok(done)
    }
}
