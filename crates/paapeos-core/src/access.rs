//! Who in the house may discover, open, read or operate one service, one
//! app or one link (ADR 49).
//!
//! A role ([`Role`]) says what somebody may do everywhere. The rules here
//! say it for one resource: a rule **replaces** the role for the resource it
//! names, for everyone, an operator included; a resource with no rule is
//! decided by the role, exactly as before there were rules. What a rule does
//! not grant is not granted.
//!
//! This is the whole decision and nothing else: no I/O, no front end, no
//! product. It decides about paapeOS alone. A product reached at its own
//! address decides by itself who gets in.
//!
//! A rule never widens what belongs to one person: whose inbox, photos or
//! folders a service holds is still said by the service's own options
//! (ADR 31), and who reads a sensitive section by its readers (ADR 25).
//!
//! # Examples
//!
//! ```
//! use paapeos_core::access::{AccessPolicy, Level, Resource, Subject};
//! use paapeos_core::model::{Principal, Role};
//! use paapeos_core::service::Capability;
//!
//! let policy: AccessPolicy = toml::from_str(r#"
//!     [services.diary]
//!     people = { ana = "operate" }
//!
//!     [services.films]
//!     household = { may = "read", only = ["media"] }
//!     people = { bo = "none" }
//! "#).unwrap();
//! let ana = Principal { name: "ana".into(), role: Role::Member };
//! let ops = Principal { name: "ops".into(), role: Role::Operator };
//! let (ana, ops) = (Subject::person(&ana), Subject::person(&ops));
//!
//! let diary = Resource::Service("diary");
//! assert_eq!(policy.level(&ana, &diary), Some(Level::Operate));
//! assert_eq!(policy.level(&ops, &diary), None);
//!
//! let films = policy.grant(&ana, &Resource::Service("films")).unwrap();
//! assert!(films.allows(Level::Read, Some(Capability::Media)));
//! assert!(!films.allows(Level::Read, Some(Capability::Requests)));
//!
//! // No rule: the role decides.
//! let wiki = Resource::Service("wiki");
//! assert_eq!(policy.level(&ops, &wiki), Some(Level::Operate));
//! assert_eq!(policy.level(&ana, &wiki), None);
//! ```

use crate::config::{AppEntry, ServiceEntry};
use crate::credentials::ActorKind;
use crate::model::{Audience, Principal, Role};
use crate::sections::check_text;
use crate::service::Capability;
use serde::de::value::MapAccessDeserializer;
use serde::de::{Error as _, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// The most people one rule names.
pub const PEOPLE_MAX: usize = 64;

/// How far somebody gets with one resource. Each level includes the ones
/// before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Not at all: written for one person, it takes them out of what the
    /// household is granted.
    None,
    /// Know it is there: its name and its state.
    Discover,
    /// Have its address and open it.
    Open,
    /// Read, in paapeOS, what it holds.
    Read,
    /// Carry out its actions.
    Operate,
}

impl Level {
    /// Every level, from the least.
    pub const ALL: [Level; 5] = [
        Level::None,
        Level::Discover,
        Level::Open,
        Level::Read,
        Level::Operate,
    ];

    /// The level as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Level::None => "none",
            Level::Discover => "discover",
            Level::Open => "open",
            Level::Read => "read",
            Level::Operate => "operate",
        }
    }

    /// The level `text` names, if any.
    ///
    /// ```
    /// use paapeos_core::access::Level;
    ///
    /// assert_eq!(Level::parse("read"), Some(Level::Read));
    /// assert_eq!(Level::parse("admin"), None);
    /// ```
    #[must_use]
    pub fn parse(text: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|level| level.slug() == text)
    }
}

/// What somebody is granted of one resource: a level, and for a service the
/// capabilities it is limited to.
///
/// Written as one word (`"read"`) or, to grant only some capabilities of a
/// service, as a table: `{ may = "read", only = ["media"] }`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Grant {
    /// How far they get.
    pub may: Level,
    /// The only capabilities whose data and actions they get; every one the
    /// service has when empty. What is not a capability's (its name, its
    /// state, its address) follows the level alone.
    pub only: Vec<Capability>,
}

impl Grant {
    /// `may`, of everything the resource has.
    #[must_use]
    pub fn whole(may: Level) -> Grant {
        Grant {
            may,
            only: Vec::new(),
        }
    }

    /// Whether it reaches `needed`, for `capability` when the thing asked
    /// for is one capability's data or action.
    #[must_use]
    pub fn allows(&self, needed: Level, capability: Option<Capability>) -> bool {
        self.may != Level::None
            && self.may >= needed
            && capability
                .is_none_or(|capability| self.only.is_empty() || self.only.contains(&capability))
    }
}

/// The table form of a [`Grant`].
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantTable {
    may: Level,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only: Option<Vec<Capability>>,
}

impl Serialize for Grant {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.only.is_empty() {
            self.may.serialize(serializer)
        } else {
            GrantTable {
                may: self.may,
                only: Some(self.only.clone()),
            }
            .serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for Grant {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Grant, D::Error> {
        struct WordOrTable;

        impl<'de> Visitor<'de> for WordOrTable {
            type Value = Grant;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "none, discover, open, read or operate, or { may = \"...\", only = [...] }",
                )
            }

            fn visit_str<E: serde::de::Error>(self, word: &str) -> Result<Grant, E> {
                Level::parse(word)
                    .map(Grant::whole)
                    .ok_or_else(|| E::invalid_value(serde::de::Unexpected::Str(word), &self))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Grant, A::Error> {
                let table = GrantTable::deserialize(MapAccessDeserializer::new(map))?;
                // An empty list would read as "every capability".
                if table.only.as_ref().is_some_and(Vec::is_empty) {
                    return Err(A::Error::custom(
                        "only must name a capability; leave it out to grant them all",
                    ));
                }
                Ok(Grant {
                    may: table.may,
                    only: table.only.unwrap_or_default(),
                })
            }
        }

        deserializer.deserialize_any(WordOrTable)
    }
}

/// Who gets what of one resource. An empty rule grants nobody anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// What each person is granted, by the name they sign in with. A
    /// person's own grant wins over the household's, also when it is less.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub people: BTreeMap<String, Grant>,
    /// What everyone signed in as a person is granted, members included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub household: Option<Grant>,
    /// Whether agents and apps acting for a person get what that person is
    /// granted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agents: bool,
}

impl Rule {
    /// The rule of a private resource: `person` alone, with everything.
    ///
    /// ```
    /// use paapeos_core::access::{Level, Rule};
    ///
    /// let rule = Rule::private("ana");
    /// assert_eq!(rule.of("ana").unwrap().may, Level::Operate);
    /// assert!(rule.of("bo").is_none());
    /// ```
    #[must_use]
    pub fn private(person: &str) -> Rule {
        Rule {
            people: BTreeMap::from([(person.to_string(), Grant::whole(Level::Operate))]),
            ..Rule::default()
        }
    }

    /// What the person `name` is granted; `None` when nothing.
    #[must_use]
    pub fn of(&self, name: &str) -> Option<&Grant> {
        self.people
            .get(name)
            .or(self.household.as_ref())
            .filter(|grant| grant.may != Level::None)
    }

    fn validate(&self, key: &str, service: bool) -> Result<(), String> {
        if self.people.len() > PEOPLE_MAX {
            return Err(format!("{key}.people names more than {PEOPLE_MAX} people"));
        }
        for name in self.people.keys() {
            check_text(name, 1, 120)
                .map_err(|rule| format!("{key}.people: \"{}\" {rule}", name.escape_debug()))?;
        }
        let people = self
            .people
            .iter()
            .map(|(name, grant)| (format!("{key}.people.{name}"), grant));
        let household = self
            .household
            .iter()
            .map(|grant| (format!("{key}.household"), grant));
        for (key, grant) in people.chain(household) {
            if !service && !grant.only.is_empty() {
                return Err(format!(
                    "{key}.only: only a service has capabilities to choose from"
                ));
            }
            // A word this build does not know reads as Unknown.
            if grant.only.contains(&Capability::Unknown) {
                return Err(format!(
                    "{key}.only: not a capability of a service; they are {}",
                    Capability::ALL
                        .into_iter()
                        .chain(Capability::PERSONAL)
                        .map(Capability::slug)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        Ok(())
    }
}

/// One thing of the house somebody may be granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource<'a> {
    /// A service of the registry, by its id. A service listed among the apps
    /// (`category`) is still this service.
    Service(&'a str),
    /// An installed app, by its id, with the audience its manifest and its
    /// section give it: who sees it when no rule names it.
    App(&'a str, Audience),
    /// A web app that is only a link (`[[apps]]`), by its name.
    Link(&'a str),
    /// A television that signed in, by the name it signed in with.
    Television(&'a str),
}

impl<'a> Resource<'a> {
    /// The one that an entry of the configuration names, by one of a link's
    /// slug, a service's id and an installed app's; `None` for none or several.
    #[must_use]
    pub fn named(
        link: Option<&'a str>,
        service: Option<&'a str>,
        app: Option<&'a str>,
    ) -> Option<Resource<'a>> {
        match (link, service, app) {
            (Some(link), None, None) => Some(Resource::Link(link)),
            (None, Some(service), None) => Some(Resource::Service(service)),
            // Whoever names one checks that it has a rule, so this audience
            // is never asked; were it, it is the narrowest.
            (None, None, Some(app)) => Some(Resource::App(app, Audience::Operator)),
            _ => None,
        }
    }
}

/// Who asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Subject<'a> {
    principal: Option<&'a Principal>,
    kind: ActorKind,
    owner: Option<&'a str>,
}

impl<'a> Subject<'a> {
    /// Nobody: a reader of an open server who did not sign in. They read as
    /// a viewer what no rule names, and nothing that a rule does.
    #[must_use]
    pub fn nobody() -> Subject<'a> {
        Subject {
            principal: None,
            kind: ActorKind::Unknown,
            owner: None,
        }
    }

    /// A person signed in as `principal`.
    #[must_use]
    pub fn person(principal: &'a Principal) -> Subject<'a> {
        Subject {
            principal: Some(principal),
            kind: ActorKind::Person,
            owner: Some(&principal.name),
        }
    }

    /// Who they are signed in as, when they are.
    #[must_use]
    pub fn principal(&self) -> Option<&'a Principal> {
        self.principal
    }

    /// A program of `kind` signed in as `principal`, acting for the person
    /// `owner`: who approved the device, or who issued the credential.
    #[must_use]
    pub fn program(
        principal: &'a Principal,
        kind: ActorKind,
        owner: Option<&'a str>,
    ) -> Subject<'a> {
        Subject {
            principal: Some(principal),
            kind,
            owner,
        }
    }

    /// What the role alone gives, to the readers of `audience`.
    fn by_role(&self, audience: Audience) -> Option<Grant> {
        if !audience.admits(self.principal) {
            return None;
        }
        let acts = self.principal.is_some_and(|who| who.role.may_act());
        Some(Grant::whole(if acts {
            Level::Operate
        } else {
            Level::Read
        }))
    }

    /// What `rule` gives.
    fn by_rule(&self, rule: &Rule) -> Option<Grant> {
        let role = self.principal?.role;
        if !role.for_people() {
            return None;
        }
        let admitted = match self.kind {
            ActorKind::Person | ActorKind::Client => true,
            ActorKind::Agent | ActorKind::App => rule.agents,
            ActorKind::Machine | ActorKind::Unknown => false,
        };
        if !admitted {
            return None;
        }
        let mut grant = rule.of(self.owner?)?.clone();
        // Let in to read, a program never acts, whatever its person may do:
        // what was said when it was approved stays true.
        if self.kind != ActorKind::Person && role == Role::Viewer {
            grant.may = grant.may.min(Level::Read);
        }
        Some(grant)
    }
}

/// `[access]`: the rules, by what they are about. Empty by default: the role
/// decides everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessPolicy {
    /// `[access.services.<id>]`: services of the registry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, Rule>,
    /// `[access.apps.<id>]`: installed apps.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub apps: BTreeMap<String, Rule>,
    /// `[access.links.<slug>]`: entries of `[[apps]]`, by the
    /// [slug](link_slug) of their name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, Rule>,
    /// `[access.televisions.<slug>]`: televisions that signed in, by the
    /// [slug](link_slug) of the name each signed in with. `operate` lets
    /// somebody send a game to one (ADR 50); whoever it is signed in as
    /// always may.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub televisions: BTreeMap<String, Rule>,
}

impl AccessPolicy {
    /// Whether no rule was written: the role decides everything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.services.is_empty()
            && self.apps.is_empty()
            && self.links.is_empty()
            && self.televisions.is_empty()
    }

    /// The rule about `resource`, when there is one.
    #[must_use]
    pub fn rule(&self, resource: &Resource) -> Option<&Rule> {
        match resource {
            Resource::Service(id) => self.services.get(*id),
            Resource::App(id, _) => self.apps.get(*id),
            Resource::Link(name) => self.links.get(&link_slug(name)),
            Resource::Television(name) => self.televisions.get(&link_slug(name)),
        }
    }

    /// What `subject` is granted of `resource`: by its rule when it has one,
    /// by the role otherwise. `None` when nothing, and then the resource
    /// does not exist for them.
    #[must_use]
    pub fn grant(&self, subject: &Subject, resource: &Resource) -> Option<Grant> {
        match (self.rule(resource), resource) {
            (Some(rule), _) => subject.by_rule(rule),
            (None, Resource::App(_, audience)) => subject.by_role(*audience),
            (None, Resource::Service(_) | Resource::Link(_) | Resource::Television(_)) => {
                subject.by_role(Audience::Viewer)
            }
        }
    }

    /// How far `subject` gets with `resource`; `None` when it does not exist
    /// for them. A service's grant may be limited to some capabilities: ask
    /// [`grant`](Self::grant) before giving their data.
    #[must_use]
    pub fn level(&self, subject: &Subject, resource: &Resource) -> Option<Level> {
        self.grant(subject, resource).map(|grant| grant.may)
    }

    /// Whether `subject` gets as far as `level` with `resource`, for
    /// `capability` when what is asked for is one capability's data or
    /// action.
    ///
    /// ```
    /// use paapeos_core::access::{AccessPolicy, Level, Resource, Subject};
    /// use paapeos_core::model::{Principal, Role};
    /// use paapeos_core::service::Capability;
    ///
    /// let ana = Principal { name: "ana".into(), role: Role::Viewer };
    /// let ana = Subject::person(&ana);
    /// let films = Resource::Service("films");
    /// let media = Some(Capability::Media);
    /// let policy = AccessPolicy::default();
    /// assert!(policy.allows(&ana, &films, media, Level::Read));
    /// assert!(!policy.allows(&ana, &films, media, Level::Operate));
    /// ```
    #[must_use]
    pub fn allows(
        &self,
        subject: &Subject,
        resource: &Resource,
        capability: Option<Capability>,
        level: Level,
    ) -> bool {
        self.grant(subject, resource)
            .is_some_and(|grant| grant.allows(level, capability))
    }

    /// Checks what serde cannot: the names of the resources and of the
    /// people, and the capabilities a grant is limited to.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that breaks a rule.
    pub fn validate(&self) -> Result<(), String> {
        for (id, rule) in &self.services {
            let valid = !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !valid {
                return Err(format!(
                    "access.services: \"{}\" is not a service id (lowercase letters, digits and hyphens)",
                    id.escape_debug()
                ));
            }
            rule.validate(&format!("access.services.{id}"), true)?;
        }
        for (id, rule) in &self.apps {
            if crate::apps::AppId::new(id).is_err() {
                return Err(format!(
                    "access.apps: \"{}\" is not the id of an app",
                    id.escape_debug()
                ));
            }
            rule.validate(&format!("access.apps.{id}"), false)?;
        }
        for (kind, rules) in [("links", &self.links), ("televisions", &self.televisions)] {
            for (slug, rule) in rules {
                if slug.is_empty() || link_slug(slug) != *slug {
                    return Err(format!(
                        "access.{kind}: \"{}\" is not the slug of a name; write \"{}\"",
                        slug.escape_debug(),
                        link_slug(slug)
                    ));
                }
                rule.validate(&format!("access.{kind}.{slug}"), false)?;
            }
        }
        Ok(())
    }

    /// The rules that name a service or a link the configuration does not
    /// have, by key: a misspelt rule leaves open what it was written to
    /// close. Not an error, because a service may be taken out for a while
    /// and must find its rule again when it is back. Installed apps and
    /// televisions are not in the configuration, so their rules are not
    /// checked here.
    #[must_use]
    pub fn unmatched(&self, services: &[ServiceEntry], links: &[AppEntry]) -> Vec<String> {
        let services = self
            .services
            .keys()
            .filter(|id| !services.iter().any(|service| service.id == **id))
            .map(|id| format!("access.services.{id}"));
        let links = self
            .links
            .keys()
            .filter(|slug| !links.iter().any(|link| link_slug(&link.name) == **slug))
            .map(|slug| format!("access.links.{slug}"));
        services.chain(links).collect()
    }
}

/// The slug a link's rule is written under: its name in lowercase, with one
/// hyphen for each run of anything but letters and digits. Letters keep
/// their accents and their script, so two names only share a rule when they
/// differ in case or punctuation.
///
/// ```
/// use paapeos_core::access::link_slug;
///
/// assert_eq!(link_slug("My Wiki (old)"), "my-wiki-old");
/// assert_eq!(link_slug("Câmera"), "câmera");
/// ```
#[must_use]
pub fn link_slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    if slug.ends_with('-') {
        slug.pop();
    }
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = r#"
        [services.diary]
        people = { ana = "operate" }

        [services.films]
        household = "read"
        people = { ana = { may = "operate", only = ["media", "requests"] }, bo = "none", cy = "open" }

        [services.notes]
        people = { bo = "read", ops = "operate" }
        agents = true

        [services.closed]

        [apps.bookmarks]
        people = { ana = "operate" }

        [links.my-wiki]
        people = { bo = "open" }
    "#;

    const FILMS: Resource = Resource::Service("films");
    const NOTES: Resource = Resource::Service("notes");

    fn policy() -> AccessPolicy {
        let policy: AccessPolicy = toml::from_str(RULES).unwrap();
        policy.validate().unwrap();
        policy
    }

    fn who(name: &str, role: Role) -> Principal {
        Principal {
            name: name.into(),
            role,
        }
    }

    #[test]
    fn without_a_rule_the_role_decides_as_before() {
        let empty = AccessPolicy::default();
        for policy in [empty, policy()] {
            for (role, reads) in [
                (Role::Operator, Some(Level::Operate)),
                (Role::Viewer, Some(Level::Read)),
                (Role::Member, None),
                (Role::Machine, None),
                (Role::Unknown, None),
            ] {
                let principal = who("ana", role);
                for subject in [
                    Subject::person(&principal),
                    Subject::program(&principal, ActorKind::Agent, None),
                    Subject::program(&principal, ActorKind::Machine, Some("ana")),
                ] {
                    for resource in [Resource::Service("other"), Resource::Link("Other")] {
                        assert_eq!(policy.level(&subject, &resource), reads, "{role:?}");
                    }
                }
            }
            let open = policy.level(&Subject::nobody(), &Resource::Service("other"));
            assert_eq!(open, Some(Level::Read), "an open server reads");
        }
    }

    #[test]
    fn an_app_without_a_rule_keeps_its_audience() {
        let policy = policy();
        let app = |audience| Resource::App("other", audience);
        let member = who("ana", Role::Member);
        let viewer = who("ana", Role::Viewer);
        let member = Subject::person(&member);
        let viewer = Subject::person(&viewer);
        assert_eq!(
            policy.level(&member, &app(Audience::Member)),
            Some(Level::Read)
        );
        assert_eq!(policy.level(&member, &app(Audience::Viewer)), None);
        assert_eq!(policy.level(&viewer, &app(Audience::Operator)), None);
        // A rule replaces the audience, both ways.
        let ruled = Resource::App("bookmarks", Audience::Operator);
        assert_eq!(policy.level(&member, &ruled), Some(Level::Operate));
        let bo = who("bo", Role::Viewer);
        let ruled = Resource::App("bookmarks", Audience::Member);
        assert_eq!(policy.level(&Subject::person(&bo), &ruled), None);
    }

    #[test]
    fn a_rule_replaces_the_role_an_operator_s_included() {
        let policy = policy();
        let diary = Resource::Service("diary");
        for role in [Role::Member, Role::Viewer, Role::Operator] {
            let (ana, bo) = (who("ana", role), who("bo", role));
            assert_eq!(
                policy.level(&Subject::person(&ana), &diary),
                Some(Level::Operate)
            );
            assert_eq!(policy.level(&Subject::person(&bo), &diary), None);
            let closed = Resource::Service("closed");
            assert_eq!(policy.level(&Subject::person(&ana), &closed), None);
        }
        assert_eq!(policy.level(&Subject::nobody(), &diary), None);
        // Even the household is people who signed in.
        assert_eq!(policy.level(&Subject::nobody(), &FILMS), None);
        let machine = who("ana", Role::Machine);
        assert_eq!(policy.level(&Subject::person(&machine), &diary), None);
        // A link is found by its name, however it is written.
        let bo = who("bo", Role::Member);
        let ops = who("ops", Role::Operator);
        let wiki = Resource::Link("My Wiki!");
        assert_eq!(
            policy.level(&Subject::person(&bo), &wiki),
            Some(Level::Open)
        );
        assert_eq!(policy.level(&Subject::person(&ops), &wiki), None);
    }

    #[test]
    fn a_person_s_own_grant_wins_over_the_household_s() {
        let policy = policy();
        let level = |name| policy.level(&Subject::person(&who(name, Role::Viewer)), &FILMS);
        assert_eq!(level("dee"), Some(Level::Read), "the household's");
        assert_eq!(level("ana"), Some(Level::Operate), "more");
        assert_eq!(level("cy"), Some(Level::Open), "less");
        assert_eq!(level("bo"), None, "taken out, and nobody else");
    }

    #[test]
    fn a_grant_reaches_its_level_and_only_its_capabilities() {
        let policy = policy();
        let ana = who("ana", Role::Member);
        let grant = policy.grant(&Subject::person(&ana), &FILMS).unwrap();
        assert!(grant.allows(Level::Operate, Some(Capability::Media)));
        assert!(grant.allows(Level::Read, Some(Capability::Requests)));
        assert!(!grant.allows(Level::Read, Some(Capability::Downloads)));
        assert!(grant.allows(Level::Open, None));
        let read = Grant::whole(Level::Read);
        assert!(read.allows(Level::Discover, None) && read.allows(Level::Open, None));
        assert!(read.allows(Level::Read, Some(Capability::Downloads)));
        assert!(!read.allows(Level::Operate, None));
        assert!(!Grant::whole(Level::None).allows(Level::None, None));
    }

    #[test]
    fn roles_rules_levels_and_kinds_give_one_table() {
        use ActorKind::{Agent, App, Client, Machine, Person, Unknown};
        let ana = |level: &str| format!("[services.x]\npeople = {{ ana = \"{level}\" }}\n");
        let agents = |level: &str| format!("{}agents = true\n", ana(level));
        let words = Level::ALL.map(Level::slug);
        for role in [
            Role::Unknown,
            Role::Machine,
            Role::Member,
            Role::Viewer,
            Role::Operator,
        ] {
            let principal = who("bot", role);
            for kind in [Person, Client, Agent, App, Machine, Unknown] {
                // ana herself, or a program of hers under its own name.
                let person = who("ana", role);
                let subject = if kind == Person {
                    Subject::person(&person)
                } else {
                    Subject::program(&principal, kind, Some("ana"))
                };
                let got = |raw: &str| {
                    let policy: AccessPolicy = toml::from_str(raw).unwrap();
                    let service = Resource::Service("x");
                    let level = policy.level(&subject, &service);
                    for needed in &Level::ALL[1..] {
                        assert_eq!(
                            policy.allows(&subject, &service, None, *needed),
                            level.is_some_and(|level| level >= *needed),
                        );
                    }
                    level
                };
                let today = if role.may_act() {
                    Some(Level::Operate)
                } else {
                    role.may_read().then_some(Level::Read)
                };
                assert_eq!(got(""), today, "{role:?} {kind:?}");
                assert_eq!(got("[services.x]"), None);
                assert_eq!(got("[services.x]\npeople = { bo = \"operate\" }"), None);
                for (word, level) in words.iter().zip(Level::ALL) {
                    let reads = kind != Person && role == Role::Viewer;
                    let level = if reads { level.min(Level::Read) } else { level };
                    let granted = (role.for_people() && level != Level::None).then_some(level);
                    let plain = granted.filter(|_| matches!(kind, Person | Client));
                    let opted = granted.filter(|_| !matches!(kind, Machine | Unknown));
                    assert_eq!(got(&ana(word)), plain, "{role:?} {kind:?} {word}");
                    assert_eq!(got(&agents(word)), opted, "{role:?} {kind:?} {word}");
                }
            }
        }
    }

    #[test]
    fn a_program_gets_what_the_person_behind_it_has() {
        let policy = policy();
        let level = |kind, owner: Option<&str>, resource| {
            let bot = who("bot", Role::Viewer);
            policy.level(&Subject::program(&bot, kind, owner), resource)
        };
        assert_eq!(
            level(ActorKind::Client, Some("cy"), &FILMS),
            Some(Level::Open)
        );
        assert_eq!(level(ActorKind::Client, Some("bo"), &FILMS), None);
        assert_eq!(
            level(ActorKind::Agent, Some("bo"), &NOTES),
            Some(Level::Read)
        );
        assert_eq!(level(ActorKind::Agent, Some("ana"), &NOTES), None);
        // With nobody behind it, not even what the household has.
        assert_eq!(level(ActorKind::Client, None, &FILMS), None);
        // The program's own name is nobody's.
        let named = who("bo", Role::Viewer);
        let agent = Subject::program(&named, ActorKind::Agent, Some("ana"));
        assert_eq!(policy.level(&agent, &NOTES), None);
    }

    #[test]
    fn a_program_let_in_to_read_never_acts() {
        let policy: AccessPolicy =
            toml::from_str("[services.x]\npeople = { ana = \"operate\" }\nagents = true\n")
                .unwrap();
        let service = Resource::Service("x");
        let level = |kind, role| {
            let program = who("bot", role);
            policy.level(&Subject::program(&program, kind, Some("ana")), &service)
        };
        for kind in [ActorKind::Client, ActorKind::Agent, ActorKind::App] {
            assert_eq!(level(kind, Role::Viewer), Some(Level::Read), "{kind:?}");
            // A member's television has what the member has.
            assert_eq!(level(kind, Role::Member), Some(Level::Operate), "{kind:?}");
            assert_eq!(
                level(kind, Role::Operator),
                Some(Level::Operate),
                "{kind:?}"
            );
        }
        // The role of a person is replaced: ana reads the house and acts here.
        let ana = who("ana", Role::Viewer);
        assert_eq!(
            policy.level(&Subject::person(&ana), &service),
            Some(Level::Operate)
        );
    }

    #[test]
    fn what_a_rule_cannot_say_is_refused_with_its_key() {
        for (raw, key) in [
            ("[services.\"My Diary\"]", "access.services"),
            ("[apps.\"../x\"]", "access.apps"),
            ("[links.\"My Wiki\"]", "write \"my-wiki\""),
            (
                "[services.a.people]\n\"\" = \"read\"",
                "access.services.a.people",
            ),
            (
                "[services.a]\nhousehold = { may = \"read\", only = [\"medai\"] }",
                "access.services.a.household.only",
            ),
            (
                "[links.a.people]\nana = { may = \"open\", only = [\"media\"] }",
                "access.links.a.people.ana.only",
            ),
        ] {
            let policy: AccessPolicy = toml::from_str(raw).unwrap();
            let error = policy.validate().unwrap_err();
            assert!(error.contains(key), "{raw}: {error}");
        }
        for raw in [
            "[service.a]",
            "[services.a]\npeople = [\"ana\"]",
            "[services.a]\nagent = true",
            "[services.a]\nhousehold = \"admin\"",
            "[services.a]\nhousehold = { only = [\"media\"] }",
            "[services.a]\nhousehold = { may = \"read\", only = [] }",
            "[services.a]\nhousehold = { may = \"read\", but = [\"media\"] }",
        ] {
            assert!(toml::from_str::<AccessPolicy>(raw).is_err(), "{raw}");
        }
        let many: BTreeMap<String, Grant> = (0..=PEOPLE_MAX)
            .map(|n| (format!("p{n}"), Grant::whole(Level::Read)))
            .collect();
        let rule = Rule {
            people: many,
            ..Rule::default()
        };
        assert!(rule.validate("access.services.a", true).is_err());
    }

    #[test]
    fn a_policy_reads_back_as_it_was_written() {
        let policy = policy();
        let written = toml::to_string(&policy).unwrap();
        assert_eq!(toml::from_str::<AccessPolicy>(&written).unwrap(), policy);
        assert!(written.contains("ana = \"operate\""), "{written}");
        assert!(AccessPolicy::default().is_empty() && !policy.is_empty());
        for level in Level::ALL {
            assert_eq!(Level::parse(level.slug()), Some(level));
        }
    }

    #[test]
    fn a_link_s_slug_is_stable_and_keeps_its_letters() {
        for (name, slug) in [
            ("  Wiki -- (Old)  ", "wiki-old"),
            ("写真", "写真"),
            ("İstanbul", "i-stanbul"),
            ("!!", ""),
        ] {
            assert_eq!(link_slug(name), slug);
            assert_eq!(link_slug(&link_slug(name)), slug, "{name}");
        }
    }
}
