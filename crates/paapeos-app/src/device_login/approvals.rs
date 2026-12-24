//! What a signed-in person does about other devices besides answering one:
//! showing the address a device of theirs opens, taking an approval back,
//! and the invitations that wait (ADR 86).

use super::*;

/// Seconds an "Add device" lasts.
pub const OFFER_TTL: u64 = 600;
/// The most of them at once; the oldest makes room.
const MAX_OFFERS: usize = 64;

/// The address an "Add device" shows: 16 random bits, no secret. It only
/// says whose request it is, which is answered like any other.
pub(super) struct Offer {
    marker: String,
    owner: String,
    session: String,
    until: u64,
    /// Whether another device tried it while one was waiting.
    contested: bool,
}

/// How an "Add device" stands, for the one who sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offered {
    /// Whether a second device tried its address.
    pub contested: bool,
}

/// An invitation that waits, as its maker sees it: never its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationWaiting {
    /// What names it.
    pub id: String,
    /// Whom it is for.
    pub person: String,
    /// Their role.
    pub role: Role,
    /// When it expires, in unix seconds.
    pub expires_at: u64,
    /// Whether the person was created with it.
    pub made: bool,
}

fn lock<T>(what: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl DeviceLogins {
    /// Shows an address for a device of `owner`, on their session `session`:
    /// returns its marker, made from `random`. One a session: a new one ends
    /// the last.
    pub fn offer(&self, owner: &str, session: &str, random: [u8; 2], now: u64) -> String {
        let mut offers = lock(&self.offers);
        offers.retain(|offer| now < offer.until && offer.session != session);
        if offers.len() >= MAX_OFFERS {
            offers.remove(0);
        }
        let mut number = u16::from_be_bytes(random);
        let mut marker = format!("{number:04x}");
        while offers.iter().any(|offer| offer.marker == marker) {
            number = number.wrapping_add(1);
            marker = format!("{number:04x}");
        }
        offers.push(Offer {
            marker: marker.clone(),
            owner: owner.to_string(),
            session: session.to_string(),
            until: now.saturating_add(OFFER_TTL),
            contested: false,
        });
        marker
    }

    /// Whose device opens the address with `marker`, while it lasts.
    pub fn offer_of(&self, marker: &str, now: u64) -> Option<String> {
        lock(&self.offers)
            .iter()
            .find(|offer| offer.marker == marker && now < offer.until)
            .map(|offer| offer.owner.clone())
    }

    /// How the "Add device" of `session` stands.
    pub fn offered_on(&self, session: &str, now: u64) -> Option<Offered> {
        lock(&self.offers)
            .iter()
            .find(|offer| offer.session == session && now < offer.until)
            .map(|offer| Offered {
                contested: offer.contested,
            })
    }

    /// Ends the "Add device" of `session`: its address asks nothing more.
    pub fn end_offer(&self, session: &str) {
        lock(&self.offers).retain(|offer| offer.session != session);
    }

    /// The session that shows `marker`.
    pub(super) fn offered(&self, marker: &str, now: u64) -> Option<String> {
        lock(&self.offers)
            .iter()
            .find(|offer| offer.marker == marker && now < offer.until)
            .map(|offer| offer.session.clone())
    }

    /// Notes that a second device tried `marker`.
    pub(super) fn contest(&self, marker: &str) {
        for offer in lock(&self.offers).iter_mut() {
            if offer.marker == marker {
                offer.contested = true;
            }
        }
    }

    /// Takes back the approval `approval` before its device collected it, for
    /// `by`: whoever gave it, whoever it is for, or an operator. Returns what
    /// was granted; `None` when there is no such approval left here (it was
    /// collected, and is a session's to undo).
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotAudited`], and nothing is done then.
    pub async fn undo(
        &self,
        by: &Principal,
        approval: &str,
        now: u64,
    ) -> Result<Option<Grant>, DeviceError> {
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let Some(pending) = requests.iter_mut().find(|pending| pending.id == approval) else {
            return Ok(None);
        };
        // While it is being collected its session opens: it is undone there.
        let State::Approved(grant) = &pending.state else {
            return Ok(None);
        };
        let grant = (**grant).clone();
        let its = by.name == grant.approval.by || by.name == grant.principal.name;
        if !by.role.may_act() && !(by.role.for_people() && its) {
            return Ok(None);
        }
        self.record(
            event(
                &by.name,
                UNDO_ACTION,
                format!("{} for {}", pending.describe(), grant.principal.name),
                AuditOutcome::Succeeded,
                now,
            ),
            "the undo could not be recorded, so nothing was done",
        )
        .await?;
        pending.state = State::Undone;
        Ok(Some(grant))
    }

    /// Whether the approval `approval` is being collected right now: its
    /// session is about to exist.
    pub async fn collecting(&self, approval: &str) -> bool {
        self.requests
            .lock()
            .await
            .iter()
            .any(|pending| pending.id == approval && matches!(pending.state, State::Collecting(_)))
    }

    /// The approvals `viewer` gave or received that no device collected yet:
    /// their grants, the newest first, each with when it was asked.
    pub async fn approved(&self, viewer: &Principal, now: u64) -> Vec<Grant> {
        self.requests
            .lock()
            .await
            .iter()
            .rev()
            .filter(|pending| now < pending.expires_at)
            .filter_map(|pending| match &pending.state {
                State::Approved(grant) | State::Collecting(grant) => Some((**grant).clone()),
                _ => None,
            })
            .filter(|grant| viewer.role.may_act() || grant.approval.by == viewer.name)
            .collect()
    }

    /// The invitations for people that wait, the newest first. For operators:
    /// the front end shows them to nobody else.
    pub async fn invitations(&self, now: u64) -> Vec<InvitationWaiting> {
        let invitations = self.invitations.lock().await;
        invitations
            .iter()
            .rev()
            .filter(|invitation| invitation.person.is_some() && now < invitation.expires_at)
            .map(InvitationWaiting::of)
            .collect()
    }

    /// Ends the invitation `id` before it is used, for `by`, an operator.
    /// Returns what it was, or `None` when it waits no more.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotAllowed`] for anybody else, and
    /// [`DeviceError::NotAudited`], when nothing is done.
    pub async fn cancel_invitation(
        &self,
        by: &Principal,
        id: &str,
        now: u64,
    ) -> Result<Option<InvitationWaiting>, DeviceError> {
        if !by.role.may_act() {
            return Err(DeviceError::NotAllowed(
                "only an operator takes an invitation back".to_string(),
            ));
        }
        let mut invitations = self.invitations.lock().await;
        self.expire_invitations(&mut invitations, now).await?;
        let Some(index) = invitations.iter().position(|one| one.id == id) else {
            return Ok(None);
        };
        self.record(
            event(
                &by.name,
                CANCEL_ACTION,
                invitations[index].describe(),
                AuditOutcome::Succeeded,
                now,
            ),
            "the invitation could not be taken back, since it could not be recorded",
        )
        .await?;
        Ok(Some(InvitationWaiting::of(&invitations.swap_remove(index))))
    }

    /// Whom the invitation `secret` is for, by the name everything records,
    /// while [`DeviceLogins::invited`] says it is live. Nothing is written,
    /// spent or recorded.
    pub async fn invited_name(
        &self,
        secret: &SecretDigest,
        standing: &(dyn Fn(&str) -> Option<(Role, u64)> + Send + Sync),
        now: u64,
    ) -> Option<String> {
        if !self.invited(secret, standing, now).await {
            return None;
        }
        let invitations = self.invitations.lock().await;
        invitations
            .iter()
            .find(|invitation| invitation.secret.matches(secret))
            .map(|invitation| invitation.grant.principal.name.clone())
    }
}

impl InvitationWaiting {
    fn of(invitation: &Invitation) -> InvitationWaiting {
        InvitationWaiting {
            id: invitation.id.clone(),
            person: invitation.grant.principal.name.clone(),
            role: invitation.grant.principal.role,
            expires_at: invitation.expires_at,
            made: invitation.grant.approval.made,
        }
    }
}
