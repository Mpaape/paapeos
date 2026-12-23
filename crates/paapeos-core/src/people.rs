//! Whose data a household section shows (ADR 31).
//!
//! Some sections show what belongs to one person: their messages, their
//! photos, their study decks, their folders, their screens of installed
//! apps. Who may read them is decided here, from who asks and how, by the
//! use cases and never by a front end:
//!
//! - **A person** (a session, a sign-in with the identity provider, a token
//!   of the configuration file) reads their own things, whatever their role:
//!   a member as much as an operator, and nobody else's, an operator
//!   included.
//! - **A program** (an agent, a client, an app with an issued credential, or
//!   a program approved from another device) reads none of them, unless its
//!   credential was granted that explicitly ([`OwnGrant`]): then it reads
//!   what was granted, of the one person who granted it.
//! - **A machine** of the pool and **nobody** (an open server) read none.
//!
//! Which account in the product behind a section is a person's is declared
//! by the operator, per account (`options.person` of the service); nothing
//! is ever matched by a name or an address the product knows.

use crate::apps::AppId;
use crate::credentials::ActorKind;
use crate::model::Principal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A kind of thing that belongs to one person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Own {
    /// Their inboxes (ADR 26).
    Messages,
    /// Their photo libraries (ADR 29).
    Photos,
    /// Their study decks (ADR 26).
    Study,
    /// Their folders and the folders shared with them (ADR 36).
    Files,
    /// Their screens of installed apps, and the buttons on them: the app is
    /// told it is them ([`person_key`], ADR 14).
    Apps,
    /// A kind this build does not know, sent by a newer server; never
    /// granted.
    #[serde(other)]
    Unknown,
}

impl Own {
    /// Every kind a credential may be granted.
    pub const ALL: [Own; 5] = [
        Own::Messages,
        Own::Photos,
        Own::Study,
        Own::Files,
        Own::Apps,
    ];

    /// The kind as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Own::Messages => "messages",
            Own::Photos => "photos",
            Own::Study => "study",
            Own::Files => "files",
            Own::Apps => "apps",
            Own::Unknown => "unknown",
        }
    }

    /// The kind `text` names, if any.
    ///
    /// ```
    /// use paapeos_core::people::Own;
    ///
    /// assert_eq!(Own::parse("photos"), Some(Own::Photos));
    /// assert_eq!(Own::parse("apps"), Some(Own::Apps));
    /// assert_eq!(Own::parse("finance"), None);
    /// ```
    #[must_use]
    pub fn parse(text: &str) -> Option<Own> {
        Own::ALL.into_iter().find(|own| own.slug() == text)
    }
}

/// The key the app `app` is told for the person whose storage key is `owner`
/// ([`Asker::storage_owner`] of [`Own::Apps`], ADR 14): the same on every
/// device of theirs, another in every app, and another once they are removed
/// and added again. `salt` is a random value the installation makes once and
/// keeps to itself, so an app can neither guess the key of somebody who never
/// opened it nor compare its keys with another app's. It is the first 128
/// bits of SHA-256 over `salt`, the length of the app's id (eight bytes), the
/// id and `owner`, in lower-case hexadecimal.
///
/// The same function finds whose a key is, by trying the people who may see
/// the app.
///
/// ```
/// use paapeos_core::apps::AppId;
/// use paapeos_core::people::person_key;
///
/// let salt = [7; 32];
/// let chores = AppId::new("chores").unwrap();
/// let ana = person_key(&salt, &chores, "ana");
/// assert_eq!(ana.len(), 32);
/// assert_eq!(ana, person_key(&salt, &chores, "ana"));
/// assert_ne!(ana, person_key(&salt, &chores, "ana#4"));
/// assert_ne!(ana, person_key(&salt, &AppId::new("goals").unwrap(), "ana"));
/// assert_ne!(ana, person_key(&[8; 32], &chores, "ana"));
/// ```
#[must_use]
pub fn person_key(salt: &[u8; 32], app: &AppId, owner: &str) -> String {
    let app = app.as_str().as_bytes();
    let mut hash = Sha256::new();
    hash.update(salt);
    hash.update((app.len() as u64).to_le_bytes());
    hash.update(app);
    hash.update(owner.as_bytes());
    // Cut to half: what is shown cannot be extended into another key.
    hash.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What an issued credential was granted of its issuer's own things: the
/// person it reads for, and what it reads. Given only at issue, by the
/// person themselves, and never more than their own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnGrant {
    /// The person whose things it reads: who issued the credential.
    pub person: String,
    /// What it reads of them; nothing when empty.
    #[serde(default)]
    pub reads: Vec<Own>,
}

/// Nobody: what a screen built for no one in particular reads.
pub static NOBODY: Asker = Asker {
    principal: None,
    kind: None,
    grant: None,
    generation: 0,
};

/// Who asks for a person's own things, with what the use case needs to
/// decide: who they are, what kind of caller, and what was granted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asker {
    /// Who, when known.
    pub principal: Option<Principal>,
    /// What kind of caller: a person, or a kind of program. `None` is
    /// treated as a program.
    pub kind: Option<ActorKind>,
    /// What a program's credential was granted, if anything.
    pub grant: Option<OwnGrant>,
    /// The roster identity generation whose state this caller reads. For a
    /// program grant, this is the generation of the person named by it.
    pub generation: u64,
}

impl Asker {
    /// Nobody: reads no one's things.
    #[must_use]
    pub fn nobody() -> Asker {
        Asker::default()
    }

    /// A person signed in as `principal`.
    #[must_use]
    pub fn person(principal: Principal) -> Asker {
        Asker {
            principal: Some(principal),
            kind: Some(ActorKind::Person),
            grant: None,
            generation: 0,
        }
    }

    /// A program of `kind`, signed in as `principal`, with what its
    /// credential was granted.
    #[must_use]
    pub fn program(principal: Principal, kind: ActorKind, grant: Option<OwnGrant>) -> Asker {
        Asker {
            principal: Some(principal),
            kind: Some(kind),
            grant,
            generation: 0,
        }
    }

    /// This caller reading the state of roster identity `generation`.
    #[must_use]
    pub fn with_generation(mut self, generation: u64) -> Asker {
        self.generation = generation;
        self
    }

    /// Who asks, when known.
    #[must_use]
    pub fn principal(&self) -> Option<&Principal> {
        self.principal.as_ref()
    }

    /// Whether it is a person, signed in with a role a person holds.
    #[must_use]
    pub fn is_person(&self) -> bool {
        self.kind == Some(ActorKind::Person)
            && self
                .principal
                .as_ref()
                .is_some_and(|principal| principal.role.for_people())
    }

    /// Whether they read who the people are and the rules of access: an
    /// operator who is a person, never a viewer nor a program (ADR 44, 49).
    #[must_use]
    pub fn reads_roster(&self) -> bool {
        self.is_person()
            && self
                .principal
                .as_ref()
                .is_some_and(|who| who.role.may_act())
    }

    /// The person whose `what` this caller may read: themselves when they
    /// are a person, the person who granted it when a program's credential
    /// was granted `what`, and nobody otherwise.
    ///
    /// ```
    /// use paapeos_core::credentials::ActorKind;
    /// use paapeos_core::model::{Principal, Role};
    /// use paapeos_core::people::{Asker, Own, OwnGrant};
    ///
    /// let ana = Principal { name: "ana".into(), role: Role::Member };
    /// assert_eq!(Asker::person(ana).owner(Own::Messages), Some("ana"));
    ///
    /// let bot = Principal { name: "ana-bot".into(), role: Role::Viewer };
    /// let plain = Asker::program(bot.clone(), ActorKind::Agent, None);
    /// assert_eq!(plain.owner(Own::Messages), None);
    /// let grant = OwnGrant { person: "ana".into(), reads: vec![Own::Study] };
    /// let granted = Asker::program(bot, ActorKind::Agent, Some(grant));
    /// assert_eq!(granted.owner(Own::Study), Some("ana"));
    /// assert_eq!(granted.owner(Own::Messages), None);
    /// ```
    #[must_use]
    pub fn owner(&self, what: Own) -> Option<&str> {
        let principal = self.principal.as_ref()?;
        if !principal.role.for_people() || what == Own::Unknown {
            return None;
        }
        match self.kind? {
            ActorKind::Person => Some(principal.name.as_str()),
            ActorKind::Agent | ActorKind::Client | ActorKind::App => self
                .grant
                .as_ref()
                .filter(|grant| !grant.person.is_empty() && grant.reads.contains(&what))
                .map(|grant| grant.person.as_str()),
            ActorKind::Machine | ActorKind::Unknown => None,
        }
    }

    /// The storage key of the person whose `what` this caller may read.
    /// Unlike [`owner`](Self::owner), this is generation-scoped and must not
    /// be shown as the person's display name.
    #[must_use]
    pub fn storage_owner(&self, what: Own) -> Option<String> {
        self.owner(what)
            .map(|name| crate::roster::state_key(name, self.generation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Role;

    fn who(name: &str, role: Role) -> Principal {
        Principal {
            name: name.into(),
            role,
        }
    }

    #[test]
    fn a_person_of_any_role_reads_their_own_and_only_theirs() {
        for role in [Role::Member, Role::Viewer, Role::Operator] {
            let asker = Asker::person(who("ana", role));
            for own in Own::ALL {
                assert_eq!(asker.owner(own), Some("ana"));
            }
            assert!(asker.is_person());
        }
    }

    #[test]
    fn programs_machines_and_nobody_read_nothing_without_a_grant() {
        for kind in [
            ActorKind::Agent,
            ActorKind::Client,
            ActorKind::App,
            ActorKind::Machine,
            ActorKind::Unknown,
        ] {
            let asker = Asker::program(who("ana", Role::Operator), kind, None);
            for own in Own::ALL {
                assert_eq!(asker.owner(own), None, "{kind:?} {own:?}");
            }
        }
        assert_eq!(Asker::nobody().owner(Own::Messages), None);
        // A machine's role reads nothing, whatever it claims to be.
        let machine = Asker::person(who("ana", Role::Machine));
        assert_eq!(machine.owner(Own::Study), None);
        // An unknown kind is a program.
        let unknown = Asker {
            principal: Some(who("ana", Role::Viewer)),
            kind: None,
            grant: None,
            generation: 0,
        };
        assert_eq!(unknown.owner(Own::Study), None);
    }

    #[test]
    fn a_grant_reads_only_what_it_names_of_its_one_person() {
        let grant = OwnGrant {
            person: "ana".into(),
            reads: vec![Own::Messages],
        };
        let agent = Asker::program(who("helper", Role::Viewer), ActorKind::Agent, Some(grant));
        assert_eq!(agent.owner(Own::Messages), Some("ana"));
        assert_eq!(agent.owner(Own::Photos), None);
        assert_eq!(agent.owner(Own::Unknown), None);
        // A machine's credential is never read through a grant.
        let machine = Asker::program(
            who("helper", Role::Viewer),
            ActorKind::Machine,
            agent.grant.clone(),
        );
        assert_eq!(machine.owner(Own::Messages), None);
        // A grant with no person is no grant.
        let empty = Asker::program(
            who("helper", Role::Viewer),
            ActorKind::Agent,
            Some(OwnGrant {
                person: String::new(),
                reads: vec![Own::Messages],
            }),
        );
        assert_eq!(empty.owner(Own::Messages), None);
    }

    #[test]
    fn storage_owners_follow_the_identity_not_just_its_name() {
        let original = Asker::person(who("ana", Role::Viewer));
        let replacement = original.clone().with_generation(4);
        assert_eq!(original.owner(Own::Study), Some("ana"));
        assert_eq!(original.storage_owner(Own::Study).as_deref(), Some("ana"));
        assert_eq!(replacement.owner(Own::Study), Some("ana"));
        assert_eq!(
            replacement.storage_owner(Own::Study).as_deref(),
            Some("ana#4")
        );
    }

    #[test]
    fn kinds_read_and_write_as_one_word() {
        let read: Vec<Own> = serde_json::from_str(r#"["messages","photos","study","x"]"#).unwrap();
        assert_eq!(
            read,
            vec![Own::Messages, Own::Photos, Own::Study, Own::Unknown]
        );
        assert_eq!(Own::parse("unknown"), None);
    }
}
