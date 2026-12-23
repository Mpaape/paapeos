//! The in-product channel: the notification centre (ADR 15) itself.

use paapeos_core::async_trait;
use paapeos_core::comms::{
    AddressKind, CentreNotice, Delivery, DeliveryState, Envelope, Outcome, Reason,
};
use paapeos_core::model::time;
use paapeos_core::ports::{Channel, OutboxStore, PreparedDelivery};
use paapeos_core::roster::Roster;
use std::sync::{Arc, RwLock};

/// Lists a message in its user's notification centre. The notification is
/// written in the same transaction that marks the delivery delivered, so a
/// delivery sent again after a restart cannot list it twice: this channel
/// is [exactly once](Channel::exactly_once).
pub struct CentreChannel {
    store: Arc<dyn OutboxStore>,
    keep: usize,
    roster: Option<Arc<RwLock<Roster>>>,
}

impl CentreChannel {
    /// A channel over `store`, keeping each person's newest `keep`
    /// notifications.
    #[must_use]
    pub fn new(store: Arc<dyn OutboxStore>, keep: usize) -> CentreChannel {
        CentreChannel {
            store,
            keep,
            roster: None,
        }
    }

    /// Scopes each user address to the roster generation current when the
    /// delivery is prepared. Without this, the channel keeps legacy
    /// generation-0 behavior.
    #[must_use]
    pub fn with_roster(mut self, roster: Arc<RwLock<Roster>>) -> CentreChannel {
        self.roster = Some(roster);
        self
    }
}

struct Listing {
    store: Arc<dyn OutboxStore>,
    notice: CentreNotice,
}

#[async_trait]
impl PreparedDelivery for Listing {
    async fn commit(self: Box<Self>) -> Outcome {
        let delivery: Delivery = match self.store.delivery(self.notice.delivery).await {
            Ok(Some(delivery)) if delivery.state == DeliveryState::Sending => delivery,
            Ok(_) => return Outcome::failed(Reason::Invalid, "the delivery is not being sent"),
            Err(error) => return Outcome::deferred(Reason::Unreachable, error.to_string()),
        };
        let outcome = Outcome::delivered("listed in the notification centre");
        let delivered = Delivery {
            state: DeliveryState::Delivered,
            updated_at: self.notice.at,
            last: Some(outcome.clone()),
            ..delivery.clone()
        };
        match self
            .store
            .deliver_to_centre(delivered, delivery.version, self.notice)
            .await
        {
            Ok(true) => outcome,
            Ok(false) => Outcome::deferred(Reason::Interrupted, "the delivery changed meanwhile"),
            Err(error) => Outcome::deferred(Reason::Unreachable, error.to_string()),
        }
    }
}

#[async_trait]
impl Channel for CentreChannel {
    fn adapter(&self) -> &'static str {
        "centre"
    }

    fn address_kind(&self) -> AddressKind {
        AddressKind::User
    }

    fn target(&self) -> String {
        "the notification centre".to_string()
    }

    fn exactly_once(&self) -> bool {
        true
    }

    async fn prepare(&self, envelope: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
        paapeos_core::comms::validate_user(&envelope.address)
            .map_err(|error| Outcome::failed(Reason::Policy, error.to_string()))?;
        let user = match &self.roster {
            Some(roster) => {
                let generation = roster
                    .read()
                    .map_err(|_| {
                        Outcome::deferred(Reason::Unreachable, "the roster is unavailable")
                    })?
                    .generation(&envelope.address)
                    .unwrap_or(0);
                paapeos_core::roster::state_key(&envelope.address, generation)
            }
            None => envelope.address.clone(),
        };
        let message = &envelope.message;
        Ok(Box::new(Listing {
            store: self.store.clone(),
            notice: CentreNotice {
                user,
                delivery: envelope.delivery,
                kind: message.kind,
                priority: message.priority,
                subject: message.subject.clone(),
                text: message.text.clone(),
                source: envelope.source.clone(),
                place: message.place.clone(),
                at: time::now_unix(),
                keep: self.keep,
            },
        }))
    }
}
