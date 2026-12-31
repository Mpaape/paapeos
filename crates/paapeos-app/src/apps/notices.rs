//! What an app tells one person, and nobody else (ADR 87, part 3).
//!
//! An event that carries a `person` is no event of the bus: it is never
//! published, logged, nor counted by what it says. It becomes a private
//! message in that person's notification centre, when they said yes to this
//! app themselves, and otherwise nothing at all. The app is told neither.
//! What leaves the server says the app's name and the event's declared title,
//! which the operator read at install, and none of the app's words.

use super::{clean_to, unavailable, AppError, AppEventIn, Apps};
use crate::comms::{clean, fill, Comms, CommsError};
use crate::events::{owner_name, Notifier};
use data_encoding::HEXLOWER;
use paapeos_core::access::Level as Reach;
use paapeos_core::apps::{
    item, AppId, AppRecord, EventDeclaration, InstalledApp, LocalId, NotifyMode, Placement,
    Severity,
};
use paapeos_core::comms::{Message, MessageKind, Priority, Recipient, SUBJECT_MAX};
use paapeos_core::events::EventKind;
use paapeos_core::model::Principal;
use paapeos_core::ports::{ProviderError, ProviderResult, StateStore};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::Target;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The most notices one app gives one person in a day (UTC).
pub const PERSONAL_NOTICES_MAX: u32 = 20;
/// The most characters of a notice's text.
const TEXT_MAX: usize = 500;
/// Where what each app told is counted, under its id.
const TOLD: &str = "apps/told/";
/// How many notices of an app are remembered so that a later event ends them.
const OPEN_MAX: usize = 500;
const DAY: u64 = 86_400;

/// Where a notice for one person is written, and by what it leaves the
/// server.
pub struct PersonalNotices {
    notifier: Arc<Notifier>,
    state: Arc<dyn StateStore>,
    comms: Option<Arc<Comms>>,
    texts: I18n,
    language: Lang,
}

/// What an app told its people today: numbers, and which notices are open.
/// None of its words.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Told {
    /// The day of the counts, in days since 1970.
    day: u64,
    /// How many notices each notification centre was given on it.
    #[serde(default)]
    today: BTreeMap<String, u32>,
    /// Whether the operators were told on it that there were too many.
    #[serde(default)]
    said: bool,
    /// The notices a later event may end, oldest first.
    #[serde(default)]
    open: Vec<Open>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Open {
    centre: String,
    /// What it is about: a sum of the event and its key.
    about: String,
    /// The notification.
    id: u64,
}

/// What is told a person apart from how: the event, its declaration, and the
/// notification centre it goes to.
struct Telling<'a> {
    record: &'a AppRecord,
    declared: &'a EventDeclaration,
    centre: &'a str,
    event: &'a AppEventIn,
}

impl PersonalNotices {
    /// Notices listed by `notifier` and counted in `state`, written in the
    /// server's `language`: a notice is kept before anybody reads it.
    ///
    /// # Errors
    ///
    /// When the translations cannot be read.
    pub fn new(
        notifier: Arc<Notifier>,
        state: Arc<dyn StateStore>,
        language: Lang,
    ) -> Result<PersonalNotices, String> {
        Ok(PersonalNotices {
            notifier,
            state,
            comms: None,
            texts: I18n::load().map_err(|error| error.to_string())?,
            language,
        })
    }

    /// Also by the routes of `[comms]`, without the app's words.
    #[must_use]
    pub fn with_comms(mut self, comms: Option<Arc<Comms>>) -> PersonalNotices {
        self.comms = comms;
        self
    }

    async fn told(&self, app: &AppId, day: u64) -> ProviderResult<Told> {
        let kept = self.state.get(&format!("{TOLD}{app}")).await?;
        // One that does not read is begun again.
        let told: Told = kept
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if told.day == day {
            return Ok(told);
        }
        let mut open = told.open;
        open.retain(|one| self.notifier.readers().still_somebody(&one.centre));
        Ok(Told {
            day,
            open,
            ..Told::default()
        })
    }

    async fn keep(&self, app: &AppId, told: &Told) -> ProviderResult<()> {
        let bytes =
            serde_json::to_vec(told).map_err(|error| ProviderError::Invalid(error.to_string()))?;
        self.state.put(&format!("{TOLD}{app}"), bytes).await
    }

    /// The app `app` was removed: what was counted of it goes, and so does
    /// every yes to it. Another app of the same id asks again.
    pub(super) async fn forget(&self, app: &AppId) -> ProviderResult<()> {
        self.notifier.forget_mine(app).await?;
        self.state.delete(&format!("{TOLD}{app}")).await
    }

    /// The app's name and the event's declared title, in the server's
    /// language.
    fn subject(&self, telling: &Telling<'_>) -> String {
        let (app, lang) = (&telling.record.app.manifest.app, self.language.code());
        let title = telling.declared.titles.pick(&telling.declared.title, lang);
        let values = [("app", app.names.pick(&app.name, lang)), ("title", title)];
        clean(
            &fill(self.texts.t(self.language, "apps.notice.subject"), &values),
            SUBJECT_MAX,
        )
    }

    /// Gives one notice to its person, or ends an earlier one. Whether
    /// something was told.
    async fn tell(&self, telling: &Telling<'_>, now: u64) -> ProviderResult<bool> {
        let (app, centre) = (telling.record.app.id(), telling.centre);
        let mut told = self.told(app, now / DAY).await?;
        let about = about(telling.event);
        let earlier = told
            .open
            .iter()
            .position(|open| open.centre == centre && open.about == about);
        if telling.event.resolved {
            if let Some(at) = earlier {
                let id = told.open.remove(at).id;
                self.notifier.mark_read(centre, Some(id)).await?;
                self.keep(app, &told).await?;
            }
            return Ok(earlier.is_some());
        }
        let given = told.today.entry(centre.to_owned()).or_default();
        if *given >= PERSONAL_NOTICES_MAX {
            if !told.said {
                told.said = true;
                self.keep(app, &told).await?;
                self.tell_operators(telling.record, now).await?;
            }
            return Ok(false);
        }
        // Counted before it is told: a store that takes no more never makes
        // room for a notice too many.
        *given += 1;
        // Only now: one past the limit leaves the earlier one to be ended.
        let earlier = earlier.map(|at| told.open.remove(at).id);
        self.keep(app, &told).await?;
        if let Some(id) = earlier {
            self.notifier.mark_read(centre, Some(id)).await?;
        }
        let subject = self.subject(telling);
        let priority = priority(telling.declared.severity);
        let id = self
            .notifier
            .tell_one(
                centre,
                EventKind::Message {
                    message_kind: MessageKind::Notice,
                    priority,
                    subject: subject.clone(),
                    text: words(&telling.event.text),
                    source: source(app),
                    delivery: 0,
                    place: place(telling),
                },
                now,
            )
            .await?;
        told.open.push(Open {
            centre: centre.to_owned(),
            about,
            id,
        });
        let extra = told.open.len().saturating_sub(OPEN_MAX);
        told.open.drain(..extra);
        self.keep(app, &told).await?;
        self.send_outside(app, centre, id, subject, priority).await;
        Ok(true)
    }

    /// Says by the routes that leave the server that there is something to
    /// read, and not what: neither its text nor the item it leads to.
    async fn send_outside(
        &self,
        app: &AppId,
        centre: &str,
        id: u64,
        subject: String,
        priority: Priority,
    ) {
        let Some(comms) = &self.comms else {
            return;
        };
        let message = Message {
            kind: MessageKind::Notice,
            priority,
            recipient: Recipient::User(owner_name(centre).to_owned()),
            subject,
            text: self
                .texts
                .t(self.language, "apps.notice.outside")
                .to_owned(),
            html: None,
            dedup_key: Some(format!("{}/{id}", source(app))),
            place: Some(Target::Notifications),
        };
        match comms.publish_outside(&source(app), message).await {
            Ok(_) => {}
            // No route leads out: it is listed, which is what they chose.
            Err(CommsError::Refused(_)) => {}
            Err(CommsError::Unavailable(error)) => {
                tracing::warn!(%app, %error, "a private notice is listed and went by no route");
            }
        }
    }

    /// Tells the operators, once after an update, which actions of `app` the
    /// manifest declares and the app was not granted.
    pub(super) async fn ungranted(
        &self,
        app: &InstalledApp,
        ungranted: &[LocalId],
        now: u64,
    ) -> ProviderResult<()> {
        let lang = self.language.code();
        let info = &app.manifest.app;
        let name = info.names.pick(&info.name, lang);
        let actions = ungranted
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let values = [("app", name), ("actions", actions.as_str())];
        let say = |key: &str| fill(self.texts.t(self.language, key), &values);
        let place = info.places.first().and_then(|screen| {
            let widget = app.manifest.widget(screen.as_str())?;
            (widget.placement == Placement::Screen).then(|| Target::AppScreen {
                app: app.id().to_string(),
                screen: widget.id.to_string(),
                item: None,
            })
        });
        self.notifier
            .tell_operators(
                EventKind::Message {
                    message_kind: MessageKind::Notice,
                    priority: Priority::Normal,
                    subject: clean(&say("apps.ungranted.notice"), SUBJECT_MAX),
                    text: clean(&say("apps.ungranted.notice_text"), TEXT_MAX),
                    source: "paapeOS".to_owned(),
                    delivery: 0,
                    place,
                },
                now,
            )
            .await
    }

    /// Tells the operators, once a day for an app, that it says too much. It
    /// names no person, and holds nothing the app wrote.
    async fn tell_operators(&self, record: &AppRecord, now: u64) -> ProviderResult<()> {
        let app = &record.app.manifest.app;
        let max = PERSONAL_NOTICES_MAX.to_string();
        let values = [
            ("app", app.names.pick(&app.name, self.language.code())),
            ("max", max.as_str()),
        ];
        let say = |key: &str| fill(self.texts.t(self.language, key), &values);
        self.notifier
            .tell_operators(
                EventKind::Message {
                    message_kind: MessageKind::Notice,
                    priority: Priority::Normal,
                    subject: clean(&say("apps.notice.noisy"), SUBJECT_MAX),
                    text: String::new(),
                    source: "paapeOS".to_owned(),
                    delivery: 0,
                    place: None,
                },
                now,
            )
            .await
    }
}

/// Who hands the notices of `app` over.
fn source(app: &AppId) -> String {
    format!("app:{app}")
}

/// What an event is about, so that a later one ends it. A sum: the key is the
/// app's word.
fn about(event: &AppEventIn) -> String {
    let digest = Sha256::digest(
        [event.id.as_str(), event.key.as_str()]
            .join("\0")
            .as_bytes(),
    );
    HEXLOWER.encode(&digest[..8])
}

fn words(text: &str) -> String {
    clean(&clean_to(text, 4 * TEXT_MAX), TEXT_MAX)
}

fn priority(severity: Severity) -> Priority {
    match severity {
        Severity::Critical => Priority::High,
        Severity::Warning => Priority::Normal,
        Severity::Info | Severity::Unknown => Priority::Low,
    }
}

/// The place of the app the notice leads to: one of its own declared screens,
/// and the item of it when that is one.
fn place(telling: &Telling<'_>) -> Option<Target> {
    let app = &telling.record.app;
    let screen = telling.event.screen.as_deref()?;
    let widget = app.manifest.widget(screen)?;
    (widget.placement == Placement::Screen).then(|| Target::AppScreen {
        app: app.id().to_string(),
        screen: screen.to_owned(),
        item: telling
            .event
            .item
            .as_deref()
            .and_then(item)
            .map(str::to_owned),
    })
}

/// An app a person may be told of, and what they said yes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChoice {
    /// The app.
    pub app: AppId,
    /// Its name, in the reader's language.
    pub name: String,
    /// Whether it may tell one person something: the operator granted it
    /// `notify`, and it declares an event a person may choose.
    pub personal: bool,
}

/// What became of the notices of one page.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Given {
    /// How many were told, or ended an earlier one.
    pub told: usize,
    /// How many reached nobody, whatever the reason.
    pub dropped: usize,
}

impl Apps {
    /// The enabled apps `caller` opens that declare an event, by name.
    pub(crate) async fn that_tell(
        &self,
        caller: Option<&Principal>,
        lang: Lang,
    ) -> Result<Vec<AppChoice>, AppError> {
        if !self.enabled() {
            return Ok(Vec::new());
        }
        let mut found: Vec<AppChoice> = self
            .store
            .apps()
            .await
            .map_err(unavailable)?
            .into_iter()
            .filter(|record| {
                record.app.enabled()
                    && !record.app.manifest.events.is_empty()
                    && self.shown(record, caller, Reach::Read)
            })
            .map(|record| {
                let manifest = &record.app.manifest;
                let chosen = |event: &EventDeclaration| event.notify == NotifyMode::OptIn;
                AppChoice {
                    app: record.app.id().clone(),
                    name: manifest
                        .app
                        .names
                        .pick(&manifest.app.name, lang.code())
                        .to_owned(),
                    personal: self.private.is_some()
                        && record.app.grants.notify
                        && manifest.events.iter().any(chosen),
                }
            })
            .collect();
        found.sort_by(|a, b| (&a.name, &a.app).cmp(&(&b.name, &b.app)));
        Ok(found)
    }

    /// Tells each of `events` to the person it names. Nothing of what comes
    /// of it goes back to the app: it asks for its next page as it would have.
    pub(super) async fn tell_people(&self, record: &AppRecord, events: &[AppEventIn]) -> Given {
        let mut given = Given::default();
        let Some(private) = &self.private else {
            given.dropped = events.len();
            return given;
        };
        for event in events {
            match self.tell_person(private, record, event).await {
                Ok(true) => given.told += 1,
                Ok(false) => given.dropped += 1,
                Err(error) => {
                    given.dropped += 1;
                    tracing::warn!(app = %record.app.id(), %error, "a private notice was not given");
                }
            }
        }
        given
    }

    async fn tell_person(
        &self,
        private: &PersonalNotices,
        record: &AppRecord,
        event: &AppEventIn,
    ) -> ProviderResult<bool> {
        let manifest = &record.app.manifest;
        let Some(declared) = manifest
            .event(event.id.as_str())
            .filter(|declared| declared.notify == NotifyMode::OptIn && record.app.grants.notify)
        else {
            return Ok(false);
        };
        let key = event.person.as_deref().unwrap_or_default();
        // Only who said yes is looked for: a key of anybody else, of nobody
        // and of somebody who left end the same way.
        let mut whose = None;
        for centre in private.notifier.chose_mine(record.app.id()).await? {
            if self.person_for(record.app.id(), &centre).await? == key {
                whose = Some(centre);
            }
        }
        let section = self.settings.sections.get(manifest.app.section.as_str());
        let Some(centre) = whose.filter(|centre| {
            private
                .notifier
                .readers()
                .still_opens(centre, &manifest.app, section)
        }) else {
            return Ok(false);
        };
        let telling = Telling {
            record,
            declared,
            centre: &centre,
            event,
        };
        private.tell(&telling, self.clock.now_unix()).await
    }
}
