//! The accounts of the roster's people at the identity provider (ADR 84).
//!
//! `[people.<name>] accounts` lists addresses. The first sign-in whose token
//! shows one of them, verified by the provider, binds the provider's subject
//! to that person; from then on it is the subject that counts, never the
//! address. A sign-in by a bound subject is that person, with the roster's
//! role, for as long as the binding holds: the roster has that person, of
//! that generation, and still lists that address.
//!
//! The bindings are kept in the state store and, for the checks of every
//! request, in memory. An address goes to the audit log and to Settings,
//! never to the server's log nor to an error page.

use super::{fingerprint, place_name, Sso, SsoError};
use paapeos_core::identity::{ClaimValue, Claims};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::ports::ProviderError;
use paapeos_core::roster::{account_address, Person, Roster};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock, RwLockWriteGuard};

/// The audit action of an account bound to a person.
pub const BOUND_ACTION: &str = "sso_account_bound";
/// The audit action of a binding an operator deleted.
pub const UNLINK_ACTION: &str = "sso_account_unlinked";

fn event(actor: &str, action: &str, target: String, outcome: AuditOutcome, at: u64) -> AuditEvent {
    AuditEvent {
        id: String::new(),
        at: time::rfc3339(at),
        actor: actor.to_string(),
        action: action.to_string(),
        target,
        outcome,
        operation: None,
        via: None,
        reason: None,
    }
}

/// Cuts the addresses of people out of what an event of single sign-on
/// says, for who may not read who the people are.
pub(crate) fn cut_event(event: &mut AuditEvent) {
    if ![super::SIGN_IN_ACTION, BOUND_ACTION, UNLINK_ACTION].contains(&event.action.as_str()) {
        return;
    }
    for text in [&mut event.actor, &mut event.target] {
        if text.contains('@') {
            let words = text.split(' ').map(|word| match word.contains('@') {
                true => "somebody's address",
                false => word,
            });
            *text = words.collect::<Vec<_>>().join(" ");
        }
    }
}

/// Whose account a subject is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Bound {
    person: String,
    /// The person's generation in the roster: somebody added again under a
    /// freed name is another person.
    generation: u64,
    address: String,
    at: u64,
}

impl Bound {
    /// The person of `roster` this still is, when it holds.
    fn holder<'r>(&self, roster: &'r Roster) -> Option<&'r Person> {
        roster.get(&self.person).filter(|person| {
            person.generation == self.generation && person.accounts.contains(&self.address)
        })
    }
}

/// An account of a person that was signed in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The person's name.
    pub person: String,
    /// The address of the account.
    pub address: String,
    /// When it was first signed in with, in unix seconds.
    pub at: u64,
}

/// What the provider says about somebody's address.
#[derive(Default)]
pub(super) struct Address {
    /// The `email` claim, as the roster writes addresses; empty when it is
    /// not an address. `None` when there is no such claim.
    text: Option<String>,
    /// Whether `email_verified` says yes; `None` when there is no such claim.
    verified: Option<bool>,
}

impl Address {
    pub(super) fn of(claims: &Claims) -> Address {
        Address {
            text: claims.get("email").map(|email| {
                email
                    .as_text()
                    .and_then(account_address)
                    .unwrap_or_default()
            }),
            verified: claims.get("email_verified").map(|verified| match verified {
                ClaimValue::Bool(verified) => *verified,
                ClaimValue::Text(verified) => verified == "true",
                _ => false,
            }),
        }
    }

    /// With what the userinfo answer adds: an address the signed token does
    /// not have, or its word about the very address the token has. A word
    /// about one address never vouches for another.
    pub(super) fn or_from(self, userinfo: &Claims) -> Address {
        let other = Address::of(userinfo);
        if self.text.is_none() {
            return other;
        }
        let verified = self
            .verified
            .or(other.verified.filter(|_| other.text == self.text));
        Address { verified, ..self }
    }
}

/// What stands in the origin of a person's session where the role mapping
/// does for somebody known by their groups: who the person is, and the
/// version of their access, so a role changed or a person removed ends it.
fn mapping_of(person: &Person) -> String {
    fingerprint(&format!(
        "account\n{}\n{}",
        person.name, person.access_generation
    ))
}

impl Sso {
    /// The people whose accounts sign in here: the live roster, shared with
    /// authentication.
    #[must_use]
    pub fn with_roster(mut self, roster: Arc<RwLock<Roster>>) -> Sso {
        self.roster = roster;
        self
    }

    fn roster_now(&self) -> Roster {
        // A roster that cannot be read lets nobody in.
        self.roster.read().map(|r| r.clone()).unwrap_or_default()
    }

    fn records(&self) -> String {
        format!("sso/accounts/{}/", self.provider_id)
    }

    /// Reads which accounts are bound. Until then no person's session is
    /// known, so it is called before the server answers anybody.
    ///
    /// # Errors
    ///
    /// When the store cannot be read. A record that is not one is left out.
    pub async fn recall_accounts(&self) -> Result<(), ProviderError> {
        let prefix = self.records();
        let _naming = self.naming.lock().await;
        for key in self.names.keys(&prefix).await? {
            let Some(bytes) = self.names.get(&key).await? else {
                continue;
            };
            if let Ok(bound) = serde_json::from_slice(&bytes) {
                self.bound_now()
                    .insert(key[prefix.len()..].to_string(), bound);
            }
        }
        Ok(())
    }

    fn bound_now(&self) -> RwLockWriteGuard<'_, HashMap<String, Bound>> {
        self.bound.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn bound_in<R>(&self, read: impl FnOnce(&HashMap<String, Bound>) -> R) -> R {
        read(&self.bound.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The person of the roster `subject` signs in as, with the fingerprint
    /// their session carries, once every check of the token has passed.
    /// `None` for somebody whose address is nobody's account here: their
    /// groups decide.
    pub(super) async fn person_for(
        &self,
        subject: &str,
        address: &Address,
        place: &str,
        now: u64,
    ) -> Result<Option<(Principal, String)>, (String, SsoError)> {
        let _naming = self.naming.lock().await;
        let roster = self.roster_now();
        let subject = fingerprint(subject);
        let signed_in = |person: &Person| {
            let principal = Principal {
                name: person.name.clone(),
                role: person.role,
            };
            Some((principal, mapping_of(person)))
        };
        let known = self.bound_in(|bound| bound.get(&subject).cloned());
        if let Some(person) = known.as_ref().and_then(|bound| bound.holder(&roster)) {
            return Ok(signed_in(person));
        }
        let Some((text, person)) = address
            .text
            .as_deref()
            .and_then(|text| Some((text, roster.account(text)?)))
        else {
            return Ok(None);
        };
        // Never by an address the provider does not vouch for: in many,
        // anybody writes any address in their own profile.
        if address.verified != Some(true) {
            return Err((
                text.to_string(),
                SsoError::NotVerified(
                    "the provider does not say that it verified the address of this account".into(),
                ),
            ));
        }
        let taken = self.bound_in(|bound| {
            bound.iter().any(|(other, bound)| {
                *other != subject && bound.address == text && bound.holder(&roster).is_some()
            })
        });
        if taken {
            return Err((
                text.to_string(),
                SsoError::AccountTaken(
                    "the address is linked to another account at the provider".into(),
                ),
            ));
        }
        let bound = Bound {
            person: person.name.clone(),
            generation: person.generation,
            address: text.to_string(),
            at: now,
        };
        self.bind(&subject, bound, place)
            .await
            .map_err(|error| (person.name.clone(), SsoError::Provider(error)))?;
        Ok(signed_in(person))
    }

    /// Keeps and records the binding, or neither.
    async fn bind(&self, subject: &str, bound: Bound, place: &str) -> Result<(), ProviderError> {
        let key = format!("{}{subject}", self.records());
        let bytes = serde_json::to_vec(&bound)
            .map_err(|error| ProviderError::Invalid(error.to_string()))?;
        self.names.put(&key, bytes).await?;
        let recorded = self
            .audit
            .record(event(
                &bound.person,
                BOUND_ACTION,
                format!("{} from {}", bound.address, place_name(place)),
                AuditOutcome::Succeeded,
                bound.at,
            ))
            .await;
        if let Err(error) = recorded {
            self.names.delete(&key).await?;
            return Err(error);
        }
        self.bound_now().insert(subject.to_string(), bound);
        Ok(())
    }

    /// The person whose session has `origin`, by one of their accounts:
    /// while the account is bound to them, the roster lists it, and their
    /// access is the one they signed in with. `None` for any other session.
    #[must_use]
    pub fn person_of(&self, origin: &str) -> Option<String> {
        let parts = self.parts(origin)?;
        let roster = self.roster.read().ok()?;
        self.bound_in(|bound| {
            let person = bound.get(parts.subject)?.holder(&roster)?;
            (mapping_of(person) == parts.mapping).then(|| person.name.clone())
        })
    }

    /// The accounts that were signed in with, of the people of the roster.
    #[must_use]
    pub fn links(&self) -> Vec<Link> {
        let roster = self.roster_now();
        let mut links: Vec<Link> = self.bound_in(|bound| {
            bound
                .values()
                .filter(|bound| bound.holder(&roster).is_some())
                .map(|bound| Link {
                    person: bound.person.clone(),
                    address: bound.address.clone(),
                    at: bound.at,
                })
                .collect()
        });
        links.sort_by(|a, b| (&a.person, &a.address).cmp(&(&b.person, &b.address)));
        links
    }

    /// The operators of `roster` who can sign in with an account that was
    /// signed in with before.
    #[must_use]
    pub fn operators_linked(&self, roster: &Roster) -> Vec<String> {
        self.bound_in(|bound| {
            bound
                .values()
                .filter_map(|bound| bound.holder(roster))
                .filter(|person| person.role == Role::Operator)
                .map(|person| person.name.clone())
                .collect()
        })
    }

    /// For `by`, forgets the binding of `person`'s account `address`, which
    /// stays theirs: the next verified sign-in with it binds anew. Returns
    /// what was recorded, or `None` when nobody signed in with it.
    ///
    /// # Errors
    ///
    /// When it cannot be recorded or the store cannot be written: the
    /// binding stays.
    pub async fn unlink(
        &self,
        by: &Principal,
        person: &str,
        address: &str,
        now: u64,
    ) -> Result<Option<AuditEvent>, ProviderError> {
        let links = self.links();
        let Some(link) = account_address(address).and_then(|address| {
            links
                .into_iter()
                .find(|link| link.person == person && link.address == address)
        }) else {
            return Ok(None);
        };
        let target = format!("{} of {}", link.address, link.person);
        let event = |outcome| event(&by.name, UNLINK_ACTION, target.clone(), outcome, now);
        self.audit.record(event(AuditOutcome::Requested)).await?;
        let forgotten = self
            .forget(|bound| bound.person == link.person && bound.address == link.address)
            .await;
        let done = event(match &forgotten {
            Ok(_) => AuditOutcome::Succeeded,
            Err(error) => AuditOutcome::Failed(error.to_string()),
        });
        let recorded = self.audit.record(done.clone()).await;
        forgotten?;
        recorded?;
        Ok(Some(done))
    }

    /// Forgets every binding that no longer holds: an address taken out of a
    /// person's accounts, and a person removed.
    ///
    /// # Errors
    ///
    /// When the store cannot be written: what is left does not hold anyway,
    /// and is tried again the next time.
    pub async fn forget_unlisted(&self) -> Result<bool, ProviderError> {
        let roster = self.roster_now();
        self.forget(|bound| bound.holder(&roster).is_none()).await
    }

    async fn forget(&self, gone: impl Fn(&Bound) -> bool) -> Result<bool, ProviderError> {
        let _naming = self.naming.lock().await;
        let subjects: Vec<String> = self.bound_in(|bound| {
            bound
                .iter()
                .filter(|(_, bound)| gone(bound))
                .map(|(subject, _)| subject.clone())
                .collect()
        });
        for subject in &subjects {
            self.names
                .delete(&format!("{}{subject}", self.records()))
                .await?;
            self.bound_now().remove(subject);
        }
        Ok(!subjects.is_empty())
    }
}
