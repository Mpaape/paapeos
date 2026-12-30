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
        // One that is being collected has a session, which is undone.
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

    /// Takes back, by the word of `by`, what came of the `approval` that is
    /// undone and nobody used yet: the approvals that no device collected and
    /// the invitations that wait. Returns what they granted, and whether it
    /// could all be recorded: nobody uses them in either case.
    pub async fn take_back(
        &self,
        by: &str,
        approval: &str,
        now: u64,
    ) -> (Vec<Grant>, Result<(), DeviceError>) {
        let its = |grant: &Grant| grant.approval.came_of.as_deref() == Some(approval);
        let mut taken = Vec::new();
        let mut events = Vec::new();
        for pending in self.requests.lock().await.iter_mut() {
            let grant = match &pending.state {
                State::Approved(grant) | State::Collecting(grant) if its(grant) => {
                    (**grant).clone()
                }
                _ => continue,
            };
            events.push((
                UNDO_ACTION,
                format!("{} for {}", pending.describe(), grant.principal.name),
            ));
            pending.state = State::Undone;
            taken.push(grant);
        }
        let mut invitations = self.invitations.lock().await;
        for invitation in invitations.extract_if(.., |one| its(&one.grant)) {
            events.push((CANCEL_ACTION, invitation.describe()));
            taken.push(invitation.grant);
        }
        drop(invitations);
        let mut recorded = Ok(());
        for (action, what) in events {
            let event = event(by, action, what, AuditOutcome::Succeeded, now);
            let failure = "what that device gave was taken back, but it could not be recorded";
            recorded = recorded.and(self.record(event, failure).await);
        }
        (taken, recorded)
    }

    /// The approvals `viewer` gave, or every one for an operator, that no
    /// device collected yet: their grants, the newest first.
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

    /// The session the device of the invitation `secret` would end with, when
    /// it is a session: nobody may redeem it once that one is gone, or the
    /// device would have nothing left to end with.
    pub async fn invited_on(&self, secret: &SecretDigest) -> Option<String> {
        let invitations = self.invitations.lock().await;
        invitations
            .iter()
            .find(|invitation| invitation.secret.matches(secret))
            .and_then(|invitation| invitation.grant.approved_by.clone())
            .filter(|by| !by.contains(':'))
    }

    /// Ends the invitation `secret`, because the session that made it ended.
    pub async fn inviter_gone(&self, secret: &SecretDigest, now: u64) {
        let mut invitations = self.invitations.lock().await;
        let Some(index) = invitations
            .iter()
            .position(|one| one.secret.matches(secret))
        else {
            return;
        };
        let invitation = invitations.swap_remove(index);
        let refused = AuditOutcome::Refused("the session that made it ended before its use".into());
        // Refused all the same when it cannot be recorded.
        let _ = self
            .audit
            .record(invitation.audit(ENROL_ACTION, refused, now))
            .await;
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

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_store::MemoryStore;

    fn logins() -> DeviceLogins {
        DeviceLogins::new(Arc::new(MemoryStore::default()))
    }

    #[test]
    fn a_session_shows_one_address_at_a_time_and_each_has_its_own_marker() {
        let logins = logins();
        let first = logins.offer("eva", "s1", [0xff, 0xff], 0);
        assert_eq!(first, "ffff");
        // The same bits again are another marker, not somebody else's.
        let other = logins.offer("ana", "s2", [0xff, 0xff], 0);
        assert_eq!(other, "0000");
        assert_eq!(logins.offer_of("ffff", 1).as_deref(), Some("eva"));
        assert_eq!(logins.offer_of("0000", 1).as_deref(), Some("ana"));
        let again = logins.offer("eva", "s1", [0, 9], 5);
        assert_eq!(logins.offer_of(&first, 6), None, "the last one ended");
        logins.contest(&again);
        assert!(logins.offered_on("s1", 6).unwrap().contested);
        assert!(!logins.offered_on("s2", 6).unwrap().contested);
        assert_eq!(logins.offer_of(&again, 5 + OFFER_TTL), None, "over");
        logins.end_offer("s2");
        assert_eq!(logins.offered_on("s2", 6), None);
    }

    #[test]
    fn many_addresses_at_once_leave_the_newest() {
        let logins = logins();
        for n in 0..=MAX_OFFERS {
            let session = format!("s{n}");
            logins.offer("eva", &session, [1, n as u8], 0);
        }
        assert_eq!(logins.offered_on("s0", 1), None);
        assert!(logins.offered_on("s1", 1).is_some());
        assert!(logins.offered_on(&format!("s{MAX_OFFERS}"), 1).is_some());
    }

    #[tokio::test]
    async fn an_invitation_lasts_a_day_for_a_member_and_ten_minutes_for_anybody_else() {
        let logins = logins();
        let by = Approver {
            session: Some("s1".to_string()),
            came_of: None,
            principal: Principal {
                name: "eva".to_string(),
                role: Role::Operator,
            },
            origin: "token:0011".to_string(),
            origin_role: Role::Operator,
            device: "Firefox".to_string(),
            by_person: true,
            owner_generation: None,
            proved: true,
        };
        for (n, role, lasts) in [
            (1, Role::Member, MEMBER_INVITATION_TTL),
            (2, Role::Viewer, INVITATION_TTL),
            (3, Role::Operator, INVITATION_TTL),
        ] {
            let new = NewInvitation {
                id: format!("i{n}"),
                secret: SecretDigest([n; 32]),
                device: "ana".to_string(),
                role,
                person: Some(InvitedPerson {
                    name: format!("ana{n}"),
                    generation: 0,
                    identity_generation: 0,
                }),
                made: true,
            };
            assert_eq!(logins.invite(&by, new, 100).await, Ok(lasts), "{role:?}");
        }
        assert_eq!(logins.invitations(101).await.len(), 3);
        // Only who reads or changes everything ends with the inviter's session.
        let made = logins.invitations.lock().await;
        let ends: Vec<_> = made
            .iter()
            .map(|one| one.grant.approved_by.clone())
            .collect();
        drop(made);
        assert_eq!(ends, [None, Some("s1".into()), Some("s1".into())]);
        let later = logins.invitations(100 + INVITATION_TTL).await;
        assert_eq!(later.len(), 1, "{later:?}");
        assert_eq!((later[0].person.as_str(), later[0].made), ("ana1", true));
        // Only an operator takes one back, once.
        let viewer = Principal {
            name: "vic".to_string(),
            role: Role::Viewer,
        };
        assert!(logins.cancel_invitation(&viewer, "i1", 101).await.is_err());
        let gone = logins.cancel_invitation(&by.principal, "i1", 101).await;
        assert_eq!(gone.unwrap().unwrap().person, "ana1");
        let again = logins.cancel_invitation(&by.principal, "i1", 101).await;
        assert_eq!(again.unwrap(), None);
    }
}
