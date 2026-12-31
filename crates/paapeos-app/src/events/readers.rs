//! Whom an event may be told to (ADR 49).
//!
//! An event names what it is about, so the rules of `[access]` are asked
//! about it wherever somebody is told of one: the event log and its stream,
//! the notification centre when it delivers and when it is read, and the
//! relay into messages. They all ask [`Readers`], which holds the rules in
//! force now: a rule saved in Settings applies to the next event, also of a
//! stream opened before it.

use crate::access::Visible;
use paapeos_core::access::{AccessPolicy, Level, Subject};
use paapeos_core::api::AttentionKind;
use paapeos_core::apps::AppInfo;
use paapeos_core::events::{Event, EventKind, Topic};
use paapeos_core::model::{Audience, Principal, Role};
use paapeos_core::ports::{AppStore, ProviderResult};
use paapeos_core::roster::{state_key, Roster};
use paapeos_core::sections::SectionDeclaration;
use paapeos_core::service::Capability;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

/// How many steps of requests are remembered as told in private.
const PRIVATE: usize = 256;

/// The rules and the people of the house, as they are now.
#[derive(Default)]
pub struct Readers {
    policy: RwLock<Arc<AccessPolicy>>,
    roster: Option<Arc<RwLock<Roster>>>,
    apps: Option<Arc<dyn AppStore>>,
    /// What a person was told in private of a request, by their notification
    /// centre: the event of the same step is not told to them again.
    private: Mutex<VecDeque<(String, EventKind)>>,
}

/// One reader of events, with what they see of the house.
pub(crate) struct Reader {
    visible: Visible,
    /// The name their own actions carry.
    name: Option<String>,
    /// `None` when nobody here knows it: then the audience of an app that is
    /// installed does not refuse them.
    role: Option<Role>,
}

/// The audience of each installed app some events are about.
type Audiences = HashMap<String, Audience>;

/// The installed app `event` is about, and how far somebody has to get with
/// it to be told.
fn app_of(event: &EventKind) -> Option<(&str, Level)> {
    match event {
        EventKind::HealthChanged { subject, .. } => {
            Some((subject.strip_prefix("app:")?, Level::Discover))
        }
        EventKind::AppInstalled { app, .. }
        | EventKind::AppUpdated { app, .. }
        | EventKind::AppRemoved { app, .. }
        | EventKind::AppStateChanged { app, .. } => Some((app.as_str(), Level::Discover)),
        // What the app wrote is what it holds.
        EventKind::AppEvent { app, .. } => Some((app.as_str(), Level::Read)),
        _ => None,
    }
}

/// The name and the generation a [`state_key`] is made of.
fn named(key: &str) -> (&str, u64) {
    key.rsplit_once('#')
        .and_then(|(name, generation)| Some((name, generation.parse().ok()?)))
        .unwrap_or((key, 0))
}

/// The name of the owner of the notification centre `key`. A name may hold a
/// `#` of its own: only a generation at its end is taken off.
pub(crate) fn owner_name(key: &str) -> &str {
    named(key).0
}

impl Reader {
    /// Whether the events of `topic` are for somebody of their role: those of
    /// tasks name nothing a rule could be asked about, and are for who reads
    /// the lab. Of the others it is each event that says.
    pub(super) fn follows(&self, topic: &Topic) -> bool {
        *topic != Topic::Tasks || self.role.is_none_or(Role::may_read)
    }

    fn sees_app(&self, app: &str, level: Level, audiences: &Audiences) -> bool {
        match self.visible.app(app) {
            Some(granted) => granted >= level,
            None => {
                // One that is not installed may be followed by a viewer: that
                // tells nothing, since `shows` is asked of each event.
                let audience = audiences.get(app).copied().unwrap_or_default();
                self.role.is_none_or(|role| role.reaches(audience))
            }
        }
    }

    fn shows(&self, event: &EventKind, audiences: &Audiences) -> bool {
        if let Some((app, level)) = app_of(event) {
            // One removed since has no audience left to ask, and it may have
            // been for operators only.
            if self.visible.app(app).is_none() && !audiences.contains_key(app) {
                return self.role.is_some_and(Role::may_act);
            }
            return self.sees_app(app, level, audiences);
        }
        match event {
            EventKind::HealthChanged { subject, .. } => {
                self.visible.allows(subject, None, Level::Discover)
            }
            // The target is free text that names services and apps in many
            // ways, so it is not guessed whether a hidden one is in it.
            EventKind::ActionRan { actor, .. } => {
                !self.visible.hides() || self.name.as_deref() == Some(actor)
            }
            // A certificate names hosts, and one may be of what is hidden.
            EventKind::AttentionChanged {
                what: AttentionKind::Certificate,
                source: Some(source),
                ..
            } => !self.visible.hides() && self.visible.allows(source, None, Level::Read),
            // What reports it is known by its id. Of what no service reports,
            // or several do, it is not known whether it is hidden.
            EventKind::AttentionChanged { source, .. } => match source {
                Some(source) => self.visible.allows(source, None, Level::Read),
                None => !self.visible.hides(),
            },
            // It names devices no service answers for.
            EventKind::DeviceMoved { .. } => !self.visible.hides(),
            // Who asked for a title is told apart from this; the house's
            // event is for who may read the request manager.
            EventKind::RequestChanged { source, .. } => {
                self.visible
                    .allows(source, Some(Capability::Requests), Level::Read)
            }
            // About no service or app; and a private notice or a message is
            // already its one reader's.
            _ => true,
        }
    }
}

impl Readers {
    /// Readers with no rules yet: `roster` says who the people are, and
    /// `apps` what audience an installed app has.
    #[must_use]
    pub fn new(roster: Option<Arc<RwLock<Roster>>>, apps: Option<Arc<dyn AppStore>>) -> Readers {
        Readers {
            policy: RwLock::default(),
            roster,
            apps,
            private: Mutex::default(),
        }
    }

    /// The notification centre of the person `name`, by their
    /// [`state_key`].
    pub(crate) fn centre_of(&self, name: &str) -> String {
        let generation = self.roster.as_ref().and_then(|roster| {
            let roster = roster.read().unwrap_or_else(PoisonError::into_inner);
            roster.generation(name)
        });
        state_key(name, generation.unwrap_or(0))
    }

    /// Whether `name` is a person of the roster.
    pub(crate) fn knows(&self, name: &str) -> bool {
        self.roster.as_ref().is_some_and(|roster| {
            let roster = roster.read().unwrap_or_else(PoisonError::into_inner);
            roster.get(name).is_some()
        })
    }

    /// Whether the notification centre `key` is still somebody's: not once
    /// the person was removed, nor when the name is another person's now.
    pub(crate) fn still_somebody(&self, key: &str) -> bool {
        let Some(roster) = &self.roster else {
            return true;
        };
        let roster = roster.read().unwrap_or_else(PoisonError::into_inner);
        let (name, then) = named(key);
        !roster.removed(name) && roster.generation(name).is_none_or(|now| now == then)
    }

    /// What the owner of the notification centre `key` may read of
    /// `capability` of the service `source` now. Somebody known only to the
    /// identity provider is taken at what they could do when they asked:
    /// what the provider says of them is not known here.
    pub(crate) fn reads(&self, key: &str, source: &str, capability: Capability) -> bool {
        !self.knows(named(key).0)
            || self
                .subscriber(key)
                .visible
                .allows(source, Some(capability), Level::Read)
    }

    /// Remembers that the owner of the notification centre `key` is told of
    /// `event` in private, before it is published.
    pub(crate) fn told_in_private(&self, key: &str, event: &EventKind) {
        let mut private = self.private.lock().unwrap_or_else(PoisonError::into_inner);
        if private.len() >= PRIVATE {
            private.pop_front();
        }
        private.push_back((key.to_string(), event.clone()));
    }

    /// Whether the owner of the notification centre `key` was told of `event`
    /// in private.
    pub(crate) fn knows_already(&self, key: &str, event: &EventKind) -> bool {
        matches!(event, EventKind::RequestChanged { .. })
            && self
                .private
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|(who, what)| who == key && what == event)
    }

    /// Whether `subject` sees what the installed app `app` reports.
    ///
    /// # Errors
    ///
    /// When the app store cannot be read.
    pub(crate) async fn reads_app(
        &self,
        subject: &Subject<'_>,
        app: &paapeos_core::apps::AppId,
    ) -> ProviderResult<bool> {
        let audiences = match &self.apps {
            Some(apps) => audiences_of(apps.as_ref()).await?,
            None => Audiences::new(),
        };
        Ok(self
            .caller(subject)
            .sees_app(app.as_str(), Level::Read, &audiences))
    }

    /// Whether the owner of the notification centre `key` still opens `app`,
    /// placed in `section`: by the rule of `[access]` when it has one,
    /// otherwise by its audience and its section's. Of somebody known only
    /// to the identity provider, whose role is not known here, only a rule
    /// says no.
    pub(crate) fn still_opens(
        &self,
        key: &str,
        app: &AppInfo,
        section: Option<&SectionDeclaration>,
    ) -> bool {
        if !self.still_somebody(key) {
            return false;
        }
        let reader = self.subscriber(key);
        match reader.visible.app(app.id.as_str()) {
            Some(granted) => granted >= Level::Read,
            None => reader.role.is_none_or(|role| {
                role.reaches(app.audience)
                    && section.is_none_or(|section| role.reaches(section.audience))
            }),
        }
    }

    /// The rules from now on.
    pub fn set_access(&self, policy: AccessPolicy) {
        *self.policy.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(policy);
    }

    fn policy(&self) -> Arc<AccessPolicy> {
        self.policy
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The notification centres of the roster's operators, by their
    /// [`state_key`](paapeos_core::roster::state_key).
    pub(super) fn operators(&self) -> Vec<String> {
        let Some(roster) = self.roster.as_ref() else {
            return Vec::new();
        };
        let roster = roster.read().unwrap_or_else(PoisonError::into_inner);
        roster
            .people()
            .filter(|person| person.role.may_act())
            .map(|person| paapeos_core::roster::state_key(&person.name, person.generation))
            .collect()
    }

    /// The generation and the role of the person `name`, when the roster has
    /// them.
    pub(crate) fn known(&self, name: &str) -> Option<(u64, Role)> {
        let roster = self.roster.as_ref()?;
        let roster = roster.read().unwrap_or_else(PoisonError::into_inner);
        roster
            .get(name)
            .map(|person| (person.generation, person.role))
    }

    /// Who asks with a request.
    pub(super) fn caller(&self, subject: &Subject<'_>) -> Reader {
        Reader {
            visible: Visible::new(&self.policy(), subject),
            name: subject.principal().map(|who| who.name.clone()),
            role: Some(subject.principal().map_or(Role::Viewer, |who| who.role)),
        }
    }

    /// The person `name` of the roster, when that is who has `generation`.
    /// Anybody else is a stranger: people who sign in with the identity
    /// provider are not in the roster, and what the provider says of them
    /// is only known while they are signed in.
    fn person(&self, name: &str, generation: Option<u64>) -> Option<Reader> {
        let roster = self.roster.as_ref()?;
        let roster = roster.read().unwrap_or_else(PoisonError::into_inner);
        let person = roster.get(name)?;
        if generation.is_some_and(|generation| generation != person.generation) {
            return Some(Reader {
                visible: Visible::of_a_stranger(&self.policy(), None),
                name: None,
                role: None,
            });
        }
        Some(self.caller(&Subject::person(&Principal {
            name: name.to_string(),
            role: person.role,
        })))
    }

    fn stranger(&self, name: Option<&str>) -> Reader {
        Reader {
            visible: Visible::of_a_stranger(&self.policy(), name),
            name: name.map(str::to_string),
            role: None,
        }
    }

    /// The owner of a notification centre, by their
    /// [`state_key`](paapeos_core::roster::state_key).
    pub(super) fn subscriber(&self, key: &str) -> Reader {
        let recycled = key
            .rsplit_once('#')
            .and_then(|(name, generation)| Some((name, generation.parse().ok()?)));
        recycled
            .and_then(|(name, generation)| self.person(name, Some(generation)))
            .or_else(|| self.person(key, Some(0)))
            .unwrap_or_else(|| self.stranger(Some(key)))
    }

    /// Who a message goes to: a person by name, or nobody known (`None`) at
    /// the end of an address.
    pub(crate) fn recipient(&self, name: Option<&str>) -> Reader {
        name.and_then(|name| self.person(name, None))
            .unwrap_or_else(|| self.stranger(name))
    }

    /// Whether `reader` may be told of `event`.
    ///
    /// # Errors
    ///
    /// When it is about an app and the app store cannot be read.
    pub(crate) async fn tells(&self, reader: &Reader, event: &EventKind) -> ProviderResult<bool> {
        let audiences = self.audiences([event]).await?;
        Ok(reader.shows(event, &audiences))
    }

    /// Those of `items` that `reader` may be told of, each about the event
    /// `of` it.
    pub(super) async fn keep<T>(
        &self,
        reader: &Reader,
        mut items: Vec<T>,
        of: fn(&T) -> &EventKind,
    ) -> ProviderResult<Vec<T>> {
        let audiences = self.audiences(items.iter().map(of)).await?;
        items.retain(|item| reader.shows(of(item), &audiences));
        Ok(items)
    }

    /// Those of `events` that `subject` may read, by the rules of now.
    ///
    /// # Errors
    ///
    /// When some are about apps and the app store cannot be read.
    pub async fn shown(
        &self,
        subject: &Subject<'_>,
        events: Vec<Event>,
    ) -> ProviderResult<Vec<Event>> {
        self.keep(&self.caller(subject), events, |event| &event.kind)
            .await
    }

    /// The audiences of the installed apps, when an event is about one.
    async fn audiences<'a>(
        &self,
        events: impl IntoIterator<Item = &'a EventKind>,
    ) -> ProviderResult<Audiences> {
        let Some(apps) = &self.apps else {
            return Ok(Audiences::new());
        };
        if !events.into_iter().any(|event| app_of(event).is_some()) {
            return Ok(Audiences::new());
        }
        audiences_of(apps.as_ref()).await
    }
}

async fn audiences_of(apps: &dyn AppStore) -> ProviderResult<Audiences> {
    Ok(apps
        .apps()
        .await?
        .into_iter()
        .map(|record| {
            let app = &record.app.manifest.app;
            (app.id.as_str().to_string(), app.audience)
        })
        .collect())
}
