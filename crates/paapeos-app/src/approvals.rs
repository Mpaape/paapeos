//! What was let in within the last day, kept apart from its session (ADR 86,
//! 89): undoing an approval has to find it after the session is gone, since
//! a browser that signs in again, or forgets its device, ends the one it was
//! given.

use crate::sessions::UNDO_WITHIN;
use paapeos_core::credentials::holder;
use paapeos_core::model::{Principal, Role};
use paapeos_core::ports::{ProviderError, ProviderResult, StateStore};
use paapeos_core::session::{Approval, SessionRecord};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Where they are kept.
const PREFIX: &str = "approvals/";

/// One device that was let in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Given {
    /// The approval, by whose id it is undone, with the one it came of.
    pub approval: Approval,
    /// The session it opened.
    pub session: String,
    /// Whom it signed in as.
    pub name: String,
    /// As what.
    pub role: Role,
    /// Its rough name.
    #[serde(default)]
    pub device: String,
    /// When, in unix seconds.
    pub at: u64,
}

impl Given {
    /// The approval that opened `record`; `None` for a session that its
    /// holder opened with a proof of their own.
    #[must_use]
    pub fn of(record: &SessionRecord) -> Option<Given> {
        Some(Given {
            approval: record.approval.clone()?,
            session: record.id.clone(),
            name: record.principal.name.clone(),
            role: record.principal.role,
            device: record.device.clone(),
            at: record.created_at,
        })
    }

    /// The user it is of, whatever program acts for them.
    #[must_use]
    pub fn user(&self) -> &str {
        holder(&self.name)
    }

    /// Whether it can still be undone at `now`.
    #[must_use]
    pub fn stands(&self, now: u64) -> bool {
        now.saturating_sub(self.at) < UNDO_WITHIN
    }

    /// Whether `by` may undo it: an operator, or its user from a device that
    /// may do no less.
    #[must_use]
    pub fn may_be_undone_by(&self, by: &Principal) -> bool {
        by.role.may_act()
            || (by.role.for_people()
                && self.role.for_people()
                && holder(&by.name) == self.user()
                && self.role <= by.role)
    }
}

/// The approvals of the last day.
pub struct Approvals {
    state: Arc<dyn StateStore>,
}

impl Approvals {
    /// Kept in `state`.
    #[must_use]
    pub fn new(state: Arc<dyn StateStore>) -> Approvals {
        Approvals { state }
    }

    /// Notes the approval that opened `record`, if one did.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    pub async fn note(&self, record: &SessionRecord) -> ProviderResult<()> {
        let Some(given) = Given::of(record) else {
            return Ok(());
        };
        let bytes = serde_json::to_vec(&given)
            .map_err(|error| ProviderError::Invalid(format!("an approval: {error}")))?;
        let key = format!("{PREFIX}{}", given.approval.id);
        self.state.put(&key, bytes).await
    }

    /// Those that can still be undone at `now`; the others are forgotten.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn standing(&self, now: u64) -> ProviderResult<Vec<Given>> {
        let mut standing = Vec::new();
        for key in self.state.keys(PREFIX).await? {
            let Some(bytes) = self.state.get(&key).await? else {
                continue;
            };
            match serde_json::from_slice::<Given>(&bytes) {
                Ok(given) if given.stands(now) => standing.push(given),
                _ => self.state.delete(&key).await?,
            }
        }
        Ok(standing)
    }

    /// The approval `id`, while it can still be undone at `now`.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn given(&self, id: &str, now: u64) -> ProviderResult<Option<Given>> {
        let kept = self.state.get(&format!("{PREFIX}{id}")).await?;
        let given = kept.and_then(|bytes| serde_json::from_slice::<Given>(&bytes).ok());
        Ok(given.filter(|given| given.stands(now)))
    }

    /// Forgets the approval `id`: it was undone.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    pub async fn forget(&self, id: &str) -> ProviderResult<()> {
        self.state.delete(&format!("{PREFIX}{id}")).await
    }
}
