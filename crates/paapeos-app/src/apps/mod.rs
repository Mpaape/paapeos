//! Apps as installed things (ADR 13, ADR 14): install, update, remove,
//! enable and disable, each audited; an app's screens, actions, search,
//! health and events over the app protocol; and what each app was granted,
//! enforced here and never in a client.
//!
//! - **Operators** install, update, remove, enable and disable apps and run
//!   their actions. Every one of these is audited as the rest of paapeOS
//!   is (ADR 4): a refusal once, an action as `requested` before anything
//!   changes and then its outcome.
//! - **Members and viewers** run the actions an app declares for members and
//!   an operator granted it ([`Apps::may_run`]). What a personal one was is
//!   written nowhere.
//! - **Viewers** list apps, read their screens and search them.
//! - **Apps** never act as a person. An app is told which person asks by a
//!   key that is its own for them ([`person_key`], ADR 14), and may read back
//!   only the capabilities it was granted, with the secret it shares with the
//!   core.
//! - **One person** may be told something by an app, once they said yes to it
//!   themselves; nobody else can read it ([`PersonalNotices`]).
//! - **Time** ([`Apps::tick`]) checks the health of each app that offers it
//!   and reads the events of each app that declares them.
//!
//! Everything an app sends is untrusted data: see [`screen_answer`].

mod acts;
mod files;
mod forms;
mod notices;
mod requests;
mod sanitize;
#[cfg(test)]
mod tests;

pub use acts::{asks, is_personal, Question};
pub use files::{AppPicture, FileFor, FILES_AT_A_TIME, PICTURE_MAX, PIECE_MAX};
pub use forms::{exact_text, sent_values, Filled};
pub use notices::{AppChoice, PersonalNotices, PERSONAL_NOTICES_MAX};
pub use sanitize::{
    clean, clean_to, screen_answer, Reader, ScreenRead, Unreadable, BLOCKS_MAX, BUTTONS_MAX,
    CARDS_MAX, COLUMNS_MAX, FORMS_MAX, POINTS_MAX, ROWS_MAX, SCREEN_MAX_BYTES, SMALL_LIST_MAX,
    TEXT_MAX_BYTES, TITLE_MAX,
};

use crate::access::Visible;
use crate::pool::hash_secret;
use crate::screens::Texts;
use crate::updates::told_app;
use crate::{ActionLimit, Admission, Throttle};
use paapeos_core::access::Level as Reach;
use paapeos_core::api::apps::{
    ActionDone, AppDetail, AppRefusal, AppRefusalKind, InstallRequest, Installed, SearchFailure,
    SearchHit, SearchResults, UpdateRequest,
};
use paapeos_core::apps::{
    is_web_url, ActionDeclaration, AppId, AppRecord, AppState, Entry, Given, Grants, Installation,
    InstalledApp, Level, LocalId, Manifest, ManifestError, Origin, ParamProblem, Placement,
    Version, Widget,
};
use paapeos_core::config::AppPlatform;
use paapeos_core::credentials::{holder, ActorKind};
use paapeos_core::events::EventKind;
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Health, Module, Principal, Role};
use paapeos_core::people::{person_key, Asker, Own};
use paapeos_core::ports::{
    AppCall, AppClient, AppRequest, AppStore, AuditLog, Clock, EventSink, ProviderError, StateStore,
};
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Command, PlaceLink, Screen, Status, Tone,
};
use paapeos_core::sections::{SectionCatalog, SectionDeclaration};
use paapeos_core::service::{AdapterInfo, Capability};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Audit names of the apps' life cycle. An app's own action is recorded as
/// `app.<app id>.<verb>`.
pub mod actions {
    /// An operator installed an app.
    pub const INSTALL: &str = "app.install";
    /// An operator updated an app.
    pub const UPDATE: &str = "app.update";
    /// An operator removed an app.
    pub const REMOVE: &str = "app.remove";
    /// An operator enabled an app.
    pub const ENABLE: &str = "app.enable";
    /// An operator disabled an app.
    pub const DISABLE: &str = "app.disable";
}

/// What every app secret starts with.
pub const SECRET_PREFIX: &str = "paapeos_app_";
/// The most bytes read of an action's answer, an events page or search
/// results.
pub const SMALL_ANSWER_MAX: usize = 64 * 1024;
/// The most events read from an app in one call.
pub const EVENTS_PER_CALL: usize = 100;
/// The longest cursor an app may give for its events, in bytes.
pub const CURSOR_MAX: usize = 512;
/// Seconds between two reads of an app's events.
pub const EVENTS_INTERVAL: u64 = 60;
/// Longest target text written to the audit log.
const TARGET_LIMIT: usize = 300;
/// How many times a write is decided again after another writer won.
const RETRIES: usize = 3;

/// Why a call about apps did not do what it asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    /// Refused, with a word a client can act on and the field at fault.
    Refused(AppRefusal),
    /// The store or the audit log could not be used. When the request
    /// itself could not be recorded, nothing was done.
    Unavailable(String),
}

impl AppError {
    fn refused(kind: AppRefusalKind, message: impl Into<String>) -> AppError {
        AppError::Refused(AppRefusal::new(kind, message))
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::Refused(refusal) => f.write_str(&refusal.message),
            AppError::Unavailable(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for AppError {}

fn invalid(error: &ManifestError) -> AppRefusal {
    AppRefusal {
        kind: AppRefusalKind::Invalid,
        message: error.to_string(),
        field: Some(error.field.clone()),
    }
}

fn unavailable(error: impl std::fmt::Display) -> AppError {
    AppError::Unavailable(error.to_string())
}

/// What the composition root gives the apps' use cases.
#[derive(Clone)]
pub struct AppsSettings {
    /// `[app_platform]`: whether apps may be installed, and where.
    pub platform: AppPlatform,
    /// The sections of this installation.
    pub sections: SectionCatalog,
    /// The adapters of this build, for `native` entries.
    pub adapters: Vec<AdapterInfo>,
    /// The `[[services]]` ids, for `native` entries.
    pub services: Vec<String>,
    /// The core's version, for `app.paapeos`.
    pub core: Version,
    /// The time limit of every call to an app.
    pub limit: Duration,
    /// How many actions one caller may ask for in a window.
    pub action_limit: ActionLimit,
}

/// What [`Apps::tick`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppsTick {
    /// Health checks made.
    pub checked: usize,
    /// Apps whose health changed.
    pub changed: usize,
    /// Events read from apps and published.
    pub events: usize,
    /// Notices for one person that were given to them.
    pub told: usize,
    /// Notices for one person that reached nobody, whatever the reason.
    pub dropped: usize,
}

/// The apps' use cases. Built by the composition root over the store, the
/// audit log, the app protocol's transport and the event bus.
#[derive(Clone)]
pub struct Apps {
    store: Arc<dyn AppStore>,
    audit: Arc<dyn AuditLog>,
    client: Option<Arc<dyn AppClient>>,
    events: Option<Arc<dyn EventSink>>,
    /// Where an app tells one person something.
    private: Option<Arc<PersonalNotices>>,
    clock: Arc<dyn Clock>,
    settings: AppsSettings,
    throttle: Arc<Throttle>,
    /// The personal actions of each person in each app.
    personal: Arc<Throttle>,
    /// Widget answers by app, widget and language, with when they expire.
    screens: Arc<Mutex<Answers>>,
    /// When each app is next checked, and its events next read.
    due: Arc<Mutex<HashMap<AppId, (u64, u64)>>>,
    /// What the rules of `[access]` say of installed apps for the caller
    /// these are for (ADR 49); nothing for the whole.
    visible: Visible,
    /// The value people's keys for apps are made with, once read.
    salt: Arc<OnceLock<[u8; 32]>>,
    /// Whether who changes these apps changes only the ones they see: a
    /// program that does not administer the server.
    seen_only: bool,
    /// Files and pictures on their way.
    passing: files::Passing,
    /// Unresolved app events declared with `attention`, waiting for people.
    requests: Arc<tokio::sync::Mutex<requests::RequestsData>>,
    /// Where those requests are kept, when the server has a state store.
    state: Option<Arc<dyn StateStore>>,
}

/// Who a widget's answer was made for, as far as the app was told.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum AskedFor {
    /// A person, by their storage key, on whichever device of theirs.
    Person(String, Role),
    /// A caller the app is told only the name of: a program that was not
    /// granted its person's apps.
    Caller(String, Role),
    /// Nobody: open mode with no sign-in.
    Nobody,
}

impl AskedFor {
    fn of(tx: &Texts<'_>) -> AskedFor {
        match (tx.asker.storage_owner(Own::Apps), tx.caller) {
            (Some(owner), Some(caller)) => AskedFor::Person(owner, caller.role),
            (None, Some(caller)) => AskedFor::Caller(caller.name.clone(), caller.role),
            (_, None) => AskedFor::Nobody,
        }
    }

    /// The storage key of the person the app is told of, if it is told one.
    fn person(&self) -> Option<&str> {
        match self {
            AskedFor::Person(owner, _) => Some(owner),
            AskedFor::Caller(..) | AskedFor::Nobody => None,
        }
    }
}

/// Whether the asker is a program a person approved from a device
/// (`ana/phone`) without letting it open their apps (ADR 52). It can only be
/// approved again, so the core says so where an app would show nothing.
fn approved_without_apps(asker: &Asker) -> bool {
    asker.kind == Some(ActorKind::Client)
        && asker.principal().is_some_and(|principal| {
            principal.role.for_people() && holder(&principal.name) != principal.name
        })
        && asker.owner(Own::Apps).is_none()
}

/// A widget's answer in one language to one caller: app, widget, which thing
/// of a list it was asked about, language code, and who asked. The app is told who asks (ADR 14) and may answer with
/// that person's own things, so what it answered one is not shown to another.
/// Its buttons are kept for who may press them, so what a rule of `[access]`
/// says of the app for this caller is part of the key: a device may be ruled
/// apart from its person.
type WidgetKey = (
    AppId,
    LocalId,
    Option<String>,
    String,
    AskedFor,
    Option<Reach>,
);
/// Widgets' answers, each with when it expires.
type Answers = HashMap<WidgetKey, (Instant, ScreenRead)>;

/// An app to install from an index (ADR 59). Its manifest was checked
/// against the index's entry; nothing is granted to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedInstall {
    /// The manifest the index lists.
    pub manifest: Manifest,
    /// The entry it is from.
    pub origin: Origin,
    /// The address of an `http` app.
    pub endpoint: Option<String>,
    /// For a `native` app: the id of the `[[services]]` entry it talks to.
    pub service: Option<String>,
    /// Install it disabled.
    pub disabled: bool,
}

/// What an operator, or an index, says of an app besides its manifest.
struct Placed {
    grants: Grants,
    endpoint: Option<String>,
    service: Option<String>,
    disabled: bool,
    origin: Option<Origin>,
}

/// A refusal written to the audit log.
struct Refusal {
    action: String,
    target: String,
    refusal: AppRefusal,
}

impl Apps {
    /// The use cases over `store` and `audit`. Without a `client`, apps
    /// served over HTTP cannot be installed or asked; without `events`,
    /// nothing is published.
    #[must_use]
    pub fn new(
        store: Arc<dyn AppStore>,
        audit: Arc<dyn AuditLog>,
        clock: Arc<dyn Clock>,
        settings: AppsSettings,
    ) -> Apps {
        Apps {
            store,
            audit,
            client: None,
            events: None,
            private: None,
            clock,
            settings,
            throttle: Arc::default(),
            personal: Arc::default(),
            screens: Arc::default(),
            due: Arc::default(),
            visible: Visible::default(),
            salt: Arc::default(),
            seen_only: false,
            passing: files::Passing::default(),
            requests: Arc::new(tokio::sync::Mutex::new(requests::RequestsData::default())),
            state: None,
        }
    }

    /// The transport of the app protocol.
    #[must_use]
    pub fn with_client(mut self, client: Arc<dyn AppClient>) -> Apps {
        self.client = Some(client);
        self
    }

    /// These apps as somebody who sees `visible` has them: the same store,
    /// limits and answers kept.
    pub(crate) fn viewed(&self, visible: &Visible) -> Apps {
        Apps {
            visible: visible.clone(),
            ..self.clone()
        }
    }

    /// These apps for somebody who changes only the ones they see.
    pub(crate) fn changing_what_is_seen(&self) -> Apps {
        Apps {
            seen_only: true,
            ..self.clone()
        }
    }

    /// Where events are published.
    #[must_use]
    pub fn with_events(mut self, events: Arc<dyn EventSink>) -> Apps {
        self.events = Some(events);
        self
    }

    /// Lets an app tell one person something, through `notices`. Without it,
    /// an event for one person reaches nobody.
    #[must_use]
    pub fn with_personal_notices(mut self, notices: PersonalNotices) -> Apps {
        self.private = Some(Arc::new(notices));
        self
    }

    /// Keeps the requests that wait for people in `state`, so they outlive a
    /// restart of the server.
    #[must_use]
    pub fn with_state(mut self, state: Arc<dyn StateStore>) -> Apps {
        self.state = Some(state);
        self
    }

    /// The sections of this installation.
    #[must_use]
    pub fn sections(&self) -> &SectionCatalog {
        &self.settings.sections
    }

    /// Whether operators may install apps.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.settings.platform.enabled
    }

    async fn publish(&self, kind: EventKind) {
        if let Some(events) = &self.events {
            // A publish that fails is counted by the bus; the action it
            // reports is already in the audit log.
            let _ = events.publish(kind).await;
        }
    }

    fn event(&self, actor: &str, action: &str, target: &str, outcome: AuditOutcome) -> AuditEvent {
        let mut target = target.to_string();
        if target.len() > TARGET_LIMIT {
            target = clean_to(&target, TARGET_LIMIT);
        }
        AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: time::rfc3339(self.clock.now_unix()),
            actor: actor.to_string(),
            action: action.to_string(),
            target,
            outcome,
            operation: None,
        }
    }

    /// Records a refusal and returns it as the error.
    async fn refuse(&self, actor: &Principal, refusal: Refusal) -> AppError {
        let kept = refusal.refusal.message.clone();
        self.refuse_saying(actor, refusal, kept).await
    }

    /// Records a refusal in the words `kept` and returns it, in its own, as
    /// the error.
    async fn refuse_saying(&self, actor: &Principal, refusal: Refusal, kept: String) -> AppError {
        let event = self.event(
            &actor.name,
            &refusal.action,
            &refusal.target,
            AuditOutcome::Refused(kept),
        );
        match self.audit.record(event).await {
            Ok(()) => AppError::Refused(refusal.refusal),
            Err(error) => {
                AppError::Unavailable(format!("the refusal could not be recorded: {error}"))
            }
        }
    }

    /// The throttle and the role, for every operator action.
    async fn admit(&self, actor: &Principal, action: &str, target: &str) -> Result<(), AppError> {
        self.throttled(actor, action, target).await?;
        self.may_act(actor, action, target).await
    }

    /// The throttle alone.
    async fn throttled(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), AppError> {
        let admission =
            self.throttle
                .admit(&actor.name, self.settings.action_limit, Instant::now());
        self.admitted(admission, actor, action, target).await
    }

    /// What a throttle said, as a refusal when it is one.
    async fn admitted(
        &self,
        admission: Admission,
        actor: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), AppError> {
        match admission {
            Admission::Allowed => {}
            Admission::FirstOver(_) => {
                let refusal = AppRefusal::new(
                    AppRefusalKind::TooMany,
                    "too many actions in a short time: further attempts in this window are refused without being recorded",
                );
                return Err(self
                    .refuse(
                        actor,
                        Refusal {
                            action: action.to_string(),
                            target: target.to_string(),
                            refusal,
                        },
                    )
                    .await);
            }
            Admission::Over(retry) => {
                return Err(AppError::refused(
                    AppRefusalKind::TooMany,
                    format!(
                        "too many actions in a short time: try again in {} s",
                        retry.as_secs().max(1)
                    ),
                ))
            }
        }
        Ok(())
    }

    /// The role, for every operator action.
    async fn may_act(&self, actor: &Principal, action: &str, target: &str) -> Result<(), AppError> {
        if !actor.role.may_act() {
            return Err(self
                .refuse(
                    actor,
                    Refusal {
                        action: action.to_string(),
                        target: target.to_string(),
                        refusal: AppRefusal::new(
                            AppRefusalKind::Forbidden,
                            "only an operator may change apps or run their actions",
                        ),
                    },
                )
                .await);
        }
        Ok(())
    }

    /// Refuses, recorded, while apps may not be installed here.
    async fn platform_on(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), AppError> {
        if self.settings.platform.enabled {
            return Ok(());
        }
        Err(self
            .refuse(
                actor,
                Refusal {
                    action: action.to_string(),
                    target: target.to_string(),
                    refusal: AppRefusal::new(
                        AppRefusalKind::Off,
                        "installing apps is off: set [app_platform] enabled = true",
                    ),
                },
            )
            .await)
    }

    /// Writes `requested`; nothing may change when it cannot be written.
    async fn requested(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), AppError> {
        self.audit
            .record(self.event(&actor.name, action, target, AuditOutcome::Requested))
            .await
            .map_err(|error| {
                AppError::Unavailable(format!(
                    "the request could not be recorded, so nothing was done: {error}"
                ))
            })
    }

    /// Writes the outcome, and nothing else.
    async fn ended(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<AuditEvent, AppError> {
        let event = self.event(&actor.name, action, target, outcome);
        self.audit.record(event.clone()).await.map_err(|error| {
            AppError::Unavailable(format!(
                "{action} {} but its result could not be recorded: {error}",
                event.outcome.slug()
            ))
        })?;
        Ok(event)
    }

    /// Writes the outcome and publishes that the action ran.
    async fn done(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<AuditEvent, AppError> {
        let event = self.ended(actor, action, target, outcome).await?;
        self.publish(EventKind::ActionRan {
            action: event.action.clone(),
            target: event.target.clone(),
            actor: event.actor.clone(),
            outcome: event.outcome.clone(),
        })
        .await;
        Ok(event)
    }

    /// Undoes a change whose outcome could not be recorded, so that no
    /// change stands unaudited, and says what happened.
    async fn undone(
        &self,
        action: &str,
        error: AppError,
        undo: impl std::future::Future<Output = paapeos_core::ports::ProviderResult<bool>>,
    ) -> AppError {
        let cause = error.to_string();
        AppError::Unavailable(match undo.await {
            Ok(true) => format!("{action} was undone, because its result could not be recorded: {cause}"),
            _ => format!(
                "{action} was carried out, but neither its result could be recorded nor the change undone: {cause}"
            ),
        })
    }

    /// Writes `current` back over the revision `now`.
    async fn restore(
        &self,
        current: &AppRecord,
        now: u64,
    ) -> paapeos_core::ports::ProviderResult<bool> {
        let mut back = current.clone();
        back.app.revision = now + 1;
        self.store.put_app(back, Some(now)).await
    }

    fn installation(&self) -> Installation<'_> {
        Installation {
            core: &self.settings.core,
            sections: &self.settings.sections,
            adapters: &self.settings.adapters,
        }
    }

    // ---------------------------------------------------------------- read

    /// Every installed app `caller` sees, by id; without its addresses one
    /// they only know is there.
    ///
    /// # Errors
    ///
    /// [`AppError::Unavailable`] when the store cannot be read.
    pub async fn list(&self, caller: Option<&Principal>) -> Result<Vec<InstalledApp>, AppError> {
        let acts = caller.is_some_and(|caller| caller.role.may_act());
        Ok(self
            .records(caller)
            .await?
            .into_iter()
            .map(|record| told_app(record.app, acts))
            .collect())
    }

    /// Every installed app, whoever may see it: for who sets the rules.
    pub(crate) async fn every(&self) -> Result<Vec<InstalledApp>, AppError> {
        Ok(self
            .store
            .apps()
            .await
            .map_err(unavailable)?
            .into_iter()
            .map(|record| record.app)
            .collect())
    }

    /// Every installed app whose actions no rule keeps from this caller.
    /// Who may ask for each is said besides ([`may_run`](Self::may_run)).
    pub(crate) async fn operable(&self) -> Result<Vec<AppRecord>, AppError> {
        let mut records = self.store.apps().await.map_err(unavailable)?;
        records.retain(|record| {
            self.visible
                .app(record.app.id().as_str())
                .is_none_or(|level| level >= Reach::Operate)
        });
        Ok(records)
    }

    /// The records of the apps `caller` sees, cut to what they may have.
    async fn records(&self, caller: Option<&Principal>) -> Result<Vec<AppRecord>, AppError> {
        Ok(self
            .store
            .apps()
            .await
            .map_err(unavailable)?
            .into_iter()
            .filter(|record| self.shown(record, caller, Reach::Discover))
            .map(|mut record| {
                if !self.shown(&record, caller, Reach::Open) {
                    record.app.endpoint = None;
                    record.app.service = None;
                    withhold(&mut record.app.manifest);
                }
                record
            })
            .collect())
    }

    /// The app `id`, when `caller` sees it: a hidden one answers as one that
    /// is not installed.
    async fn seen(
        &self,
        id: &str,
        caller: Option<&Principal>,
        level: Reach,
    ) -> Result<AppRecord, AppError> {
        let record = self.record(id).await?;
        if self.shown(&record, caller, level) {
            Ok(record)
        } else {
            Err(not_installed(id))
        }
    }

    /// The app `id`, for `actor` to change it: one hidden from them answers
    /// as one that is not installed, after the same reading.
    async fn changeable(&self, id: &str, actor: &Principal) -> Result<AppRecord, AppError> {
        let record = self.record(id).await?;
        let there = if self.seen_only {
            self.shown(&record, Some(actor), Reach::Discover)
        } else {
            self.visible
                .app(id)
                .is_none_or(|level| level >= Reach::Discover)
        };
        if there {
            Ok(record)
        } else {
            Err(not_installed(id))
        }
    }

    async fn record(&self, id: &str) -> Result<AppRecord, AppError> {
        let known = AppId::new(id).map_err(|_| not_installed(id))?;
        self.store
            .app(&known)
            .await
            .map_err(unavailable)?
            .ok_or_else(|| not_installed(id))
    }

    /// One app and its manifest revisions, for a `caller` who has its
    /// address.
    ///
    /// # Errors
    ///
    /// [`AppRefusalKind::NotFound`], also for an app `caller` does not see,
    /// or [`AppError::Unavailable`].
    pub async fn detail(
        &self,
        id: &str,
        caller: Option<&Principal>,
    ) -> Result<AppDetail, AppError> {
        let record = self.seen(id, caller, Reach::Open).await?;
        let manifests = self
            .store
            .manifests(record.app.id())
            .await
            .map_err(unavailable)?;
        let acts = caller.is_some_and(|caller| caller.role.may_act());
        Ok(AppDetail {
            app: told_app(record.app, acts),
            manifests,
        })
    }

    // ------------------------------------------------------------- install

    fn client(&self) -> Result<&Arc<dyn AppClient>, AppRefusal> {
        self.client.as_ref().ok_or_else(|| {
            AppRefusal::new(
                AppRefusalKind::NotOffered,
                "this server has no client for apps served over HTTP",
            )
        })
    }

    /// The endpoint, normalised, when it is an allowed `http` or `https`
    /// address without a query or a fragment.
    fn endpoint(&self, text: &str) -> Result<String, AppRefusal> {
        let field = |kind, message: &str| AppRefusal {
            kind,
            message: message.to_string(),
            field: Some("endpoint".to_string()),
        };
        if !is_web_url(text) || text.contains(['?', '#']) {
            return Err(field(
                AppRefusalKind::Invalid,
                "the endpoint must be an http:// or https:// address without credentials, query or fragment",
            ));
        }
        let endpoint = text.trim_end_matches('/').to_string();
        self.allowed(&endpoint).map_err(|refusal| AppRefusal {
            field: Some("endpoint".to_string()),
            ..refusal
        })?;
        Ok(endpoint)
    }

    /// Whether the address's host is in `[app_platform] allowed_hosts`.
    fn allowed(&self, url: &str) -> Result<(), AppRefusal> {
        let authority = authority(url);
        if self.settings.platform.allows_host(&authority) {
            Ok(())
        } else {
            Err(AppRefusal::new(
                AppRefusalKind::HostNotAllowed,
                format!(
                    "{} is not in [app_platform] allowed_hosts, so paapeOS does not contact it",
                    clean_to(&authority, 255)
                ),
            ))
        }
    }

    /// Reads the manifest an `http` app serves at `endpoint`.
    async fn fetch_manifest(&self, endpoint: &str) -> Result<Manifest, AppRefusal> {
        // Checked here as on every other call: an update of an app whose
        // host left the list contacts nothing.
        self.allowed(endpoint)?;
        let client = self.client()?;
        let id = request_id();
        let call = AppCall {
            endpoint,
            secret: None,
            lang: "en",
            actor: None,
            person: None,
            request_id: &id,
        };
        let bytes =
            tokio::time::timeout(self.settings.limit, client.ask(call, AppRequest::Manifest))
                .await
                .map_err(|_| {
                    AppRefusal::new(
                        AppRefusalKind::Unreachable,
                        "the app did not answer in time",
                    )
                })?
                .map_err(|error| {
                    AppRefusal::new(
                        AppRefusalKind::Unreachable,
                        format!(
                            "the app's manifest could not be read: {}",
                            clean_to(error.message(), 300)
                        ),
                    )
                })?;
        let manifest = Manifest::from_json(&bytes).map_err(|error| invalid(&error))?;
        if !matches!(manifest.entry, Entry::Http { .. }) {
            return Err(AppRefusal {
                kind: AppRefusalKind::Invalid,
                message: "an app served over HTTP must declare entry.kind = \"http\"".into(),
                field: Some("entry.kind".into()),
            });
        }
        Ok(manifest)
    }

    /// Reads the manifest of an install or an update: from the app's
    /// address for `http`, from the request for the others.
    async fn manifest_of(
        &self,
        endpoint: Option<&str>,
        text: Option<&str>,
    ) -> Result<Manifest, AppRefusal> {
        match (endpoint, text) {
            (Some(endpoint), None) => self.fetch_manifest(endpoint).await,
            (None, Some(text)) => {
                let manifest = Manifest::from_toml(text).map_err(|error| invalid(&error))?;
                if matches!(manifest.entry, Entry::Http { .. }) {
                    return Err(AppRefusal {
                        kind: AppRefusalKind::Invalid,
                        message: "an app served over HTTP is installed from its address (endpoint), which serves its manifest".into(),
                        field: Some("manifest".into()),
                    });
                }
                Ok(manifest)
            }
            _ => Err(AppRefusal {
                kind: AppRefusalKind::Invalid,
                message: "give either the address of an app served over HTTP (endpoint) or the manifest of a link or native app (manifest)".into(),
                field: Some("endpoint".into()),
            }),
        }
    }

    /// The checks a manifest passes before it is installed or updated.
    fn admissible(
        &self,
        manifest: &Manifest,
        grants: &Grants,
        service: Option<&str>,
    ) -> Result<(), AppRefusal> {
        manifest
            .check_against(self.installation())
            .map_err(|error| invalid(&error))?;
        grants.check(manifest).map_err(|error| invalid(&error))?;
        match (&manifest.entry, service) {
            (Entry::Native { .. }, Some(service)) => {
                if !self.settings.services.iter().any(|known| known == service) {
                    return Err(AppRefusal {
                        kind: AppRefusalKind::Invalid,
                        message: format!(
                            "no [[services]] entry has the id \"{}\"",
                            clean_to(service, 64)
                        ),
                        field: Some("service".into()),
                    });
                }
            }
            (_, Some(_)) => {
                return Err(AppRefusal {
                    kind: AppRefusalKind::Invalid,
                    message: "only a native app talks to a [[services]] entry".into(),
                    field: Some("service".into()),
                })
            }
            _ => {}
        }
        if let (Entry::Link { url }, true) = (&manifest.entry, manifest.offers(Level::Health)) {
            self.allowed(url).map_err(|refusal| AppRefusal {
                field: Some("entry.url".into()),
                ..refusal
            })?;
        }
        Ok(())
    }

    /// Installs an app for `actor`, an operator, and returns it with the
    /// secret it shares with the core (shown this once).
    ///
    /// # Errors
    ///
    /// A refusal ([`AppRefusalKind::Forbidden`], [`AppRefusalKind::Off`],
    /// [`AppRefusalKind::Invalid`] with the field, [`AppRefusalKind::HostNotAllowed`],
    /// [`AppRefusalKind::Unreachable`], [`AppRefusalKind::Conflict`] when
    /// the id is taken), recorded in the audit log; or
    /// [`AppError::Unavailable`] when the store or the audit log failed.
    pub async fn install(
        &self,
        actor: &Principal,
        request: InstallRequest,
    ) -> Result<Installed, AppError> {
        let target = request
            .endpoint
            .as_deref()
            .map_or_else(|| "manifest".to_string(), |e| clean_to(e, 200));
        self.admit(actor, actions::INSTALL, &target).await?;
        let refused = |refusal: AppRefusal| Refusal {
            action: actions::INSTALL.to_string(),
            target: target.clone(),
            refusal,
        };
        self.platform_on(actor, actions::INSTALL, &target).await?;
        let endpoint = match request
            .endpoint
            .as_deref()
            .map(|e| self.endpoint(e))
            .transpose()
        {
            Ok(endpoint) => endpoint,
            Err(refusal) => return Err(self.refuse(actor, refused(refusal)).await),
        };
        let manifest = match self
            .manifest_of(endpoint.as_deref(), request.manifest.as_deref())
            .await
        {
            Ok(manifest) => manifest,
            Err(refusal) => return Err(self.refuse(actor, refused(refusal)).await),
        };
        let placed = Placed {
            grants: request.grants,
            endpoint,
            service: request.service,
            disabled: request.disabled,
            origin: None,
        };
        self.place(actor, target, manifest, placed).await
    }

    /// Installs an app whose manifest an index lists (ADR 59), as
    /// [`install`](Apps::install) does, granting it nothing: an operator
    /// grants afterwards. An `http` app must answer at its `endpoint` as the
    /// same app; the manifest kept is the index's.
    ///
    /// # Errors
    ///
    /// As [`install`](Apps::install).
    pub async fn install_indexed(
        &self,
        actor: &Principal,
        request: IndexedInstall,
    ) -> Result<Installed, AppError> {
        let id = &request.manifest.app.id;
        let target = format!("{id} from the index {}", request.origin.index);
        self.admit(actor, actions::INSTALL, &target).await?;
        self.platform_on(actor, actions::INSTALL, &target).await?;
        let endpoint = match self
            .endpoint_of(&request.manifest, request.endpoint.as_deref())
            .await
        {
            Ok(endpoint) => endpoint,
            Err(refusal) => {
                let refusal = Refusal {
                    action: actions::INSTALL.to_string(),
                    target,
                    refusal,
                };
                return Err(self.refuse(actor, refusal).await);
            }
        };
        let placed = Placed {
            grants: Grants::default(),
            endpoint,
            service: request.service,
            disabled: request.disabled,
            origin: Some(request.origin),
        };
        self.place(actor, target, request.manifest, placed).await
    }

    /// Where the app of a `manifest` an index lists is served: an allowed
    /// address that answers as that app for `http`, nowhere for the others.
    async fn endpoint_of(
        &self,
        manifest: &Manifest,
        endpoint: Option<&str>,
    ) -> Result<Option<String>, AppRefusal> {
        let field = |message: String| AppRefusal {
            kind: AppRefusalKind::Invalid,
            message,
            field: Some("endpoint".into()),
        };
        let id = &manifest.app.id;
        match (&manifest.entry, endpoint) {
            (Entry::Http { .. }, Some(endpoint)) => {
                let endpoint = self.endpoint(endpoint)?;
                let served = self.fetch_manifest(&endpoint).await?;
                if served.app.id != *id {
                    return Err(field(format!(
                        "the app at that address is {}, not {id}",
                        served.app.id
                    )));
                }
                Ok(Some(endpoint))
            }
            (Entry::Http { .. }, None) => Err(field(format!(
                "{id} is served over HTTP: give the address it runs at (endpoint)"
            ))),
            (_, Some(_)) => Err(field(format!(
                "{id} is not served over HTTP: it has no address (endpoint)"
            ))),
            (_, None) => Ok(None),
        }
    }

    /// What every install does once it has a manifest; `asked` names it in
    /// the audit log until the manifest is admitted.
    async fn place(
        &self,
        actor: &Principal,
        asked: String,
        manifest: Manifest,
        placed: Placed,
    ) -> Result<Installed, AppError> {
        if let Err(refusal) = self.admissible(&manifest, &placed.grants, placed.service.as_deref())
        {
            let refusal = Refusal {
                action: actions::INSTALL.to_string(),
                target: asked,
                refusal,
            };
            return Err(self.refuse(actor, refusal).await);
        }
        let id = manifest.app.id.clone();
        let target = format!("{id} {}", manifest.app.version);
        if self.store.app(&id).await.map_err(unavailable)?.is_some() {
            return Err(self
                .refuse(
                    actor,
                    Refusal {
                        action: actions::INSTALL.into(),
                        target,
                        refusal: AppRefusal {
                            kind: AppRefusalKind::Conflict,
                            message: if placed.origin.is_none() {
                                format!("an app with the id \"{id}\" is installed already: update it instead")
                            } else {
                                format!("an app with the id \"{id}\" is installed already: update it if it came from this index, or remove it first")
                            },
                            field: Some("app.id".into()),
                        },
                    },
                )
                .await);
        }
        self.requested(actor, actions::INSTALL, &target).await?;
        let now = self.clock.now_unix();
        let secret = new_secret().map_err(AppError::Unavailable)?;
        let ungranted = placed.grants.ungranted(&manifest);
        let record = AppRecord {
            app: InstalledApp {
                manifest,
                state: if placed.disabled {
                    AppState::Disabled
                } else {
                    AppState::Enabled
                },
                grants: placed.grants,
                ungranted,
                endpoint: placed.endpoint,
                service: placed.service,
                installed_by: actor.name.clone(),
                installed_at: now,
                updated_at: now,
                revision: 1,
                health: None,
                events_cursor: None,
                origin: placed.origin,
            },
            secret,
        };
        match self.store.put_app(record.clone(), None).await {
            Ok(true) => {}
            Ok(false) => {
                self.done(
                    actor,
                    actions::INSTALL,
                    &target,
                    AuditOutcome::Failed("another operator installed it first".into()),
                )
                .await?;
                return Err(AppError::refused(
                    AppRefusalKind::Conflict,
                    "another operator installed this app first",
                ));
            }
            Err(error) => {
                self.done(
                    actor,
                    actions::INSTALL,
                    &target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                return Err(unavailable(error));
            }
        }
        if let Err(error) = self
            .done(actor, actions::INSTALL, &target, AuditOutcome::Succeeded)
            .await
        {
            let undo = self.store.remove_app(&id, record.app.revision);
            return Err(self.undone(actions::INSTALL, error, undo).await);
        }
        self.publish(EventKind::AppInstalled {
            app: id,
            version: record.app.manifest.app.version.clone(),
            actor: actor.name.clone(),
        })
        .await;
        Ok(Installed {
            app: record.app,
            secret: record.secret,
        })
    }

    // -------------------------------------------------------------- change

    /// Updates an app: a newer manifest replaces the installed one; the
    /// same version only changes the grants. An update never grants more
    /// than the operator gives in the request, and without `grants` keeps
    /// what was granted and is still asked for.
    ///
    /// # Errors
    ///
    /// As [`install`](Apps::install), and [`AppRefusalKind::Conflict`] for
    /// an older version, an unchanged one without new grants, or when
    /// another operator changed the app first.
    pub async fn update(
        &self,
        actor: &Principal,
        id: &str,
        request: UpdateRequest,
    ) -> Result<InstalledApp, AppError> {
        let target = clean_to(id, 64);
        self.admit(actor, actions::UPDATE, &target).await?;
        let refused = |refusal: AppRefusal| Refusal {
            action: actions::UPDATE.to_string(),
            target: target.clone(),
            refusal,
        };
        let current = match self.changeable(id, actor).await {
            Ok(record) => record,
            Err(AppError::Refused(refusal)) => {
                return Err(self.refuse(actor, refused(refusal)).await)
            }
            Err(error) => return Err(error),
        };
        // Changing only the grants needs neither the app nor the
        // installation as it is now: the operator can always narrow what an
        // app may do, even when it is down, hostile, or no longer fits.
        if request.manifest.is_none() {
            if let Some(grants) = request.grants.clone() {
                return self.regrant(actor, current, grants).await;
            }
        }
        self.platform_on(actor, actions::UPDATE, &target).await?;
        let old = &current.app;
        let manifest = match self
            .manifest_of(old.endpoint.as_deref(), request.manifest.as_deref())
            .await
        {
            Ok(manifest) => manifest,
            Err(refusal) => return Err(self.refuse(actor, refused(refusal)).await),
        };
        self.replace(actor, current, manifest, request.grants, None)
            .await
    }

    /// Updates an app to a manifest of the index it came from (ADR 59), as
    /// [`update`](Apps::update) does, keeping what was granted and is still
    /// asked for. The caller is the updates engine, which makes one change
    /// at a time: it is not counted against anybody's limit.
    ///
    /// # Errors
    ///
    /// As [`update`](Apps::update), and [`AppRefusalKind::Conflict`] for an
    /// app that did not come from that index at that address.
    pub async fn update_indexed(
        &self,
        actor: &Principal,
        id: &str,
        manifest: Manifest,
        origin: Origin,
    ) -> Result<InstalledApp, AppError> {
        let target = clean_to(id, 64);
        self.may_act(actor, actions::UPDATE, &target).await?;
        self.platform_on(actor, actions::UPDATE, &target).await?;
        let refusal = match self.record(id).await {
            Ok(current) => {
                let came = current.app.origin.as_ref();
                if came.is_some_and(|o| o.index == origin.index && o.address == origin.address) {
                    return self
                        .replace(actor, current, manifest, None, Some(origin))
                        .await;
                }
                AppRefusal::new(
                    AppRefusalKind::Conflict,
                    format!(
                        "{id} did not come from the index {}, so it does not update it",
                        origin.index
                    ),
                )
            }
            Err(AppError::Refused(refusal)) => refusal,
            Err(error) => return Err(error),
        };
        let refusal = Refusal {
            action: actions::UPDATE.to_string(),
            target,
            refusal,
        };
        Err(self.refuse(actor, refusal).await)
    }

    /// What every update does once it has a manifest. Without `grants` the
    /// app keeps what the new manifest still asks for, and without an
    /// `origin` the one it has.
    async fn replace(
        &self,
        actor: &Principal,
        current: AppRecord,
        manifest: Manifest,
        asked: Option<Grants>,
        origin: Option<Origin>,
    ) -> Result<InstalledApp, AppError> {
        let old = &current.app;
        let id = old.id();
        let from = old.manifest.app.version.clone();
        let to = manifest.app.version.clone();
        let check = if manifest.app.id != old.manifest.app.id {
            Err(AppRefusal {
                kind: AppRefusalKind::Invalid,
                message: format!("the manifest is of another app ({})", manifest.app.id),
                field: Some("app.id".into()),
            })
        } else if manifest.entry.kind() != old.manifest.entry.kind() {
            Err(AppRefusal {
                kind: AppRefusalKind::Invalid,
                message:
                    "an update cannot change the entry kind: remove the app and install it again"
                        .into(),
                field: Some("entry.kind".into()),
            })
        } else if to < from {
            Err(AppRefusal {
                kind: AppRefusalKind::Conflict,
                message: format!("{to} is older than the installed {from}"),
                field: Some("app.version".into()),
            })
        } else if to == from && manifest != old.manifest {
            Err(AppRefusal {
                kind: AppRefusalKind::Conflict,
                message: format!("the manifest changed but its version is still {to}: a new manifest needs a new version"),
                field: Some("app.version".into()),
            })
        } else if to == from && asked.as_ref().is_none_or(|g| *g == old.grants) {
            Err(AppRefusal::new(
                AppRefusalKind::Conflict,
                format!("{id} {to} is installed already, with these grants"),
            ))
        } else {
            Ok(())
        };
        // An update that says nothing of the grants says which actions it
        // left ungranted: nobody may be looking (ADR 59).
        let by_itself = asked.is_none();
        let grants = asked.unwrap_or_else(|| old.grants.kept_for(&old.manifest, &manifest));
        let ungranted = grants.ungranted(&manifest);
        let fallen: Vec<&str> = old
            .grants
            .actions
            .iter()
            .map(LocalId::as_str)
            .filter(|action| by_itself && !grants.may_run(action))
            .collect();
        if let Err(refusal) =
            check.and_then(|()| self.admissible(&manifest, &grants, old.service.as_deref()))
        {
            let refusal = Refusal {
                action: actions::UPDATE.to_string(),
                target: id.to_string(),
                refusal,
            };
            return Err(self.refuse(actor, refusal).await);
        }
        let mut target = format!("{id} {from} -> {to}");
        if !fallen.is_empty() {
            target = format!("{target}, to be granted again: {}", fallen.join(", "));
        }
        self.requested(actor, actions::UPDATE, &target).await?;
        let mut record = current.clone();
        record.app.manifest = manifest;
        record.app.grants = grants;
        record.app.ungranted = ungranted.clone();
        if origin.is_some() {
            record.app.origin = origin;
        }
        record.app.updated_at = self.clock.now_unix();
        record.app.revision += 1;
        let written = self
            .store
            .put_app(record.clone(), Some(current.app.revision))
            .await;
        let outcome = match &written {
            Ok(true) => AuditOutcome::Succeeded,
            Ok(false) => AuditOutcome::Failed("another operator changed the app first".into()),
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        if let Err(error) = self.done(actor, actions::UPDATE, &target, outcome).await {
            if matches!(written, Ok(true)) {
                let undo = self.restore(&current, record.app.revision);
                return Err(self.undone(actions::UPDATE, error, undo).await);
            }
            return Err(error);
        }
        match written {
            Ok(true) => {}
            Ok(false) => {
                return Err(AppError::refused(
                    AppRefusalKind::Conflict,
                    "another operator changed the app first: ask again",
                ))
            }
            Err(error) => return Err(unavailable(error)),
        }
        self.forget(record.app.id());
        let updated = from != to;
        if updated {
            self.publish(EventKind::AppUpdated {
                app: record.app.id().clone(),
                from,
                to,
                actor: actor.name.clone(),
            })
            .await;
        }
        if updated && !ungranted.is_empty() {
            if let Some(private) = &self.private {
                if let Err(error) = private
                    .ungranted(&record.app, &ungranted, self.clock.now_unix())
                    .await
                {
                    tracing::warn!(
                        app = %record.app.id(),
                        %error,
                        "the operators could not be told of the actions left without permission"
                    );
                }
            }
        }
        Ok(record.app)
    }

    /// Replaces what an app was granted, keeping its manifest: the grants
    /// must be ones the installed manifest asks for, and nothing else is
    /// checked or asked.
    async fn regrant(
        &self,
        actor: &Principal,
        current: AppRecord,
        grants: Grants,
    ) -> Result<InstalledApp, AppError> {
        let id = current.app.id().clone();
        let target = format!("{id} grants");
        let check = if grants == current.app.grants {
            Err(AppRefusal::new(
                AppRefusalKind::Conflict,
                format!("{id} has these grants already"),
            ))
        } else {
            grants
                .check(&current.app.manifest)
                .map_err(|error| invalid(&error))
        };
        if let Err(refusal) = check {
            return Err(self
                .refuse(
                    actor,
                    Refusal {
                        action: actions::UPDATE.into(),
                        target,
                        refusal,
                    },
                )
                .await);
        }
        self.requested(actor, actions::UPDATE, &target).await?;
        let ungranted = grants.ungranted(&current.app.manifest);
        let mut record = current.clone();
        record.app.grants = grants;
        record.app.ungranted = ungranted;
        record.app.updated_at = self.clock.now_unix();
        record.app.revision += 1;
        let written = self
            .store
            .put_app(record.clone(), Some(current.app.revision))
            .await;
        let outcome = match &written {
            Ok(true) => AuditOutcome::Succeeded,
            Ok(false) => AuditOutcome::Failed("another operator changed the app first".into()),
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        if let Err(error) = self.done(actor, actions::UPDATE, &target, outcome).await {
            if matches!(written, Ok(true)) {
                let undo = self.restore(&current, record.app.revision);
                return Err(self.undone(actions::UPDATE, error, undo).await);
            }
            return Err(error);
        }
        match written {
            Ok(true) => {
                self.forget(&id);
                Ok(record.app)
            }
            Ok(false) => Err(AppError::refused(
                AppRefusalKind::Conflict,
                "another operator changed the app first: ask again",
            )),
            Err(error) => Err(unavailable(error)),
        }
    }

    /// Drops what is remembered of an app's answers.
    fn forget(&self, id: &AppId) {
        lock(&self.screens).retain(|(app, ..), _| app != id);
        lock(&self.due).remove(id);
    }

    /// Removes an app and its manifests. Its events stay in the log.
    ///
    /// # Errors
    ///
    /// A refusal ([`AppRefusalKind::Forbidden`], [`AppRefusalKind::NotFound`],
    /// [`AppRefusalKind::Conflict`]), recorded; or [`AppError::Unavailable`].
    pub async fn remove(&self, actor: &Principal, id: &str) -> Result<(), AppError> {
        let target = clean_to(id, 64);
        self.admit(actor, actions::REMOVE, &target).await?;
        let current = match self.changeable(id, actor).await {
            Ok(record) => record,
            Err(AppError::Refused(refusal)) => {
                return Err(self
                    .refuse(
                        actor,
                        Refusal {
                            action: actions::REMOVE.into(),
                            target,
                            refusal,
                        },
                    )
                    .await)
            }
            Err(error) => return Err(error),
        };
        self.requested(actor, actions::REMOVE, &target).await?;
        let removed = self
            .store
            .remove_app(current.app.id(), current.app.revision)
            .await;
        let outcome = match &removed {
            Ok(true) => AuditOutcome::Succeeded,
            Ok(false) => AuditOutcome::Failed("another operator changed the app first".into()),
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        if let Err(error) = self.done(actor, actions::REMOVE, &target, outcome).await {
            if matches!(removed, Ok(true)) {
                let undo = self.store.put_app(current.clone(), None);
                return Err(self.undone(actions::REMOVE, error, undo).await);
            }
            return Err(error);
        }
        match removed {
            Ok(true) => {
                self.forget(current.app.id());
                if let Err(error) = self.forget_requests(current.app.id()).await {
                    tracing::warn!(app = %current.app.id(), %error, "the requests of a removed app are still kept");
                }
                if let Some(private) = &self.private {
                    if let Err(error) = private.forget(current.app.id()).await {
                        tracing::warn!(app = %current.app.id(), %error, "who chose the notices of a removed app is still kept");
                    }
                }
                self.publish(EventKind::AppRemoved {
                    app: current.app.id().clone(),
                    actor: actor.name.clone(),
                })
                .await;
                Ok(())
            }
            Ok(false) => Err(AppError::refused(
                AppRefusalKind::Conflict,
                "another operator changed the app first: ask again",
            )),
            Err(error) => Err(unavailable(error)),
        }
    }

    /// Enables or disables an app. A disabled app is kept but never
    /// contacted nor shown, and its events do not notify.
    ///
    /// # Errors
    ///
    /// As [`remove`](Apps::remove), and [`AppRefusalKind::Conflict`] when
    /// it already is so.
    pub async fn set_enabled(
        &self,
        actor: &Principal,
        id: &str,
        enabled: bool,
    ) -> Result<InstalledApp, AppError> {
        let action = if enabled {
            actions::ENABLE
        } else {
            actions::DISABLE
        };
        let target = clean_to(id, 64);
        self.admit(actor, action, &target).await?;
        let refused = |refusal| Refusal {
            action: action.into(),
            target: target.clone(),
            refusal,
        };
        let current = match self.changeable(id, actor).await {
            Ok(record) => record,
            Err(AppError::Refused(refusal)) => {
                return Err(self.refuse(actor, refused(refusal)).await)
            }
            Err(error) => return Err(error),
        };
        if current.app.enabled() == enabled {
            let refusal = AppRefusal::new(
                AppRefusalKind::Conflict,
                format!(
                    "{id} is {} already",
                    if enabled { "enabled" } else { "disabled" }
                ),
            );
            return Err(self.refuse(actor, refused(refusal)).await);
        }
        self.requested(actor, action, &target).await?;
        let mut record = current.clone();
        record.app.state = if enabled {
            AppState::Enabled
        } else {
            AppState::Disabled
        };
        record.app.updated_at = self.clock.now_unix();
        record.app.revision += 1;
        let written = self
            .store
            .put_app(record.clone(), Some(current.app.revision))
            .await;
        let outcome = match &written {
            Ok(true) => AuditOutcome::Succeeded,
            Ok(false) => AuditOutcome::Failed("another operator changed the app first".into()),
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        if let Err(error) = self.done(actor, action, &target, outcome).await {
            if matches!(written, Ok(true)) {
                let undo = self.restore(&current, record.app.revision);
                return Err(self.undone(action, error, undo).await);
            }
            return Err(error);
        }
        match written {
            Ok(true) => {
                self.forget(record.app.id());
                self.publish(EventKind::AppStateChanged {
                    app: record.app.id().clone(),
                    enabled,
                    actor: actor.name.clone(),
                })
                .await;
                Ok(record.app)
            }
            Ok(false) => Err(AppError::refused(
                AppRefusalKind::Conflict,
                "another operator changed the app first: ask again",
            )),
            Err(error) => Err(unavailable(error)),
        }
    }

    // ------------------------------------------------------------- screens

    /// An enabled `http` app and the call to make to it.
    fn usable(&self, record: &AppRecord) -> Result<(), AppRefusal> {
        if !record.app.enabled() {
            return Err(AppRefusal::new(
                AppRefusalKind::Disabled,
                format!("{} is disabled", record.app.id()),
            ));
        }
        if !self.settings.platform.enabled {
            return Err(AppRefusal::new(
                AppRefusalKind::Off,
                "apps are off: set [app_platform] enabled = true",
            ));
        }
        if record.app.endpoint.is_none() || !matches!(record.app.manifest.entry, Entry::Http { .. })
        {
            return Err(AppRefusal::new(
                AppRefusalKind::NotOffered,
                format!("{} is not served over HTTP", record.app.id()),
            ));
        }
        Ok(())
    }

    /// The key `app` is told for the person whose storage key is `owner`.
    async fn person_for(&self, app: &AppId, owner: &str) -> Result<String, ProviderError> {
        let salt = match self.salt.get() {
            Some(salt) => *salt,
            None => {
                let mut new = [0; 32];
                getrandom::fill(&mut new).map_err(|error| {
                    ProviderError::Unsupported(format!("no random numbers: {error}"))
                })?;
                let kept = self.store.person_salt(new).await?;
                *self.salt.get_or_init(|| kept)
            }
        };
        Ok(person_key(&salt, app, owner))
    }

    /// What reaches the app of `record`, when its address is still allowed,
    /// and the key it is told for the person whose storage key is `owner`.
    async fn reached(
        &self,
        record: &AppRecord,
        owner: Option<&str>,
    ) -> Result<(&Arc<dyn AppClient>, Option<String>), ProviderError> {
        let client = self.client.as_ref().ok_or_else(|| {
            ProviderError::Unsupported("this server has no client for apps served over HTTP".into())
        })?;
        // The allowed hosts are checked on every call, so an address that
        // was taken out of the list is not contacted any more.
        self.allowed(record.app.endpoint.as_deref().unwrap_or_default())
            .map_err(|refusal| ProviderError::Invalid(refusal.message))?;
        let person = match owner {
            Some(owner) => Some(self.person_for(record.app.id(), owner).await?),
            None => None,
        };
        Ok((client, person))
    }

    /// How the app of `record` is told of a call made for `actor`.
    fn call_of<'a>(
        record: &'a AppRecord,
        lang: &'a str,
        actor: Option<&'a Principal>,
        person: Option<&'a str>,
        request_id: &'a str,
    ) -> AppCall<'a> {
        AppCall {
            endpoint: record.app.endpoint.as_deref().unwrap_or_default(),
            secret: Some(&record.secret),
            lang,
            actor,
            person,
            request_id,
        }
    }

    /// Asks the app of `record` for `actor`, telling it the key of the person
    /// whose storage key is `owner`, when the call is made for one.
    async fn call(
        &self,
        record: &AppRecord,
        lang: &str,
        (actor, owner): (Option<&Principal>, Option<&str>),
        request_id: &str,
        request: AppRequest<'_>,
    ) -> Result<Vec<u8>, ProviderError> {
        let (client, person) = self.reached(record, owner).await?;
        let call = Self::call_of(record, lang, actor, person.as_deref(), request_id);
        tokio::time::timeout(self.settings.limit, client.ask(call, request))
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::Timeout(
                    "the app did not answer in time".into(),
                ))
            })
    }

    /// The cleaned title and blocks of one widget, about `item` when it is
    /// one of a list, reused for its `refresh_seconds` by who asked for them.
    async fn widget_answer(
        &self,
        record: &AppRecord,
        widget: &Widget,
        item: Option<&str>,
        tx: &Texts<'_>,
    ) -> Result<ScreenRead, AppError> {
        let asked_for = AskedFor::of(tx);
        let key = (
            record.app.id().clone(),
            widget.id.clone(),
            item.map(str::to_string),
            tx.lang.code().to_string(),
            asked_for.clone(),
            self.visible.app(record.app.id().as_str()),
        );
        if let Some((until, answer)) = lock(&self.screens).get(&key) {
            if *until > Instant::now() {
                return Ok(answer.clone());
            }
        }

        let bytes = self
            .call(
                record,
                tx.lang.code(),
                (tx.caller, asked_for.person()),
                &request_id(),
                AppRequest::Screen {
                    screen: widget.screen.as_str(),
                    item,
                },
            )
            .await
            .map_err(|error| {
                AppError::refused(
                    AppRefusalKind::Unreachable,
                    format!("{}: {}", record.app.id(), clean_to(error.message(), 300)),
                )
            })?;
        let may_run =
            |declared: &ActionDeclaration| self.may_run(tx.asker, record, declared).is_ok();
        let reader = Reader {
            app: &record.app,
            tx,
            may_run: &may_run,
            own_screen: widget.placement == Placement::Screen,
        };
        let read =
            screen_answer(&bytes, &widget.blocks, &reader).map_err(|Unreadable(message)| {
                AppError::refused(
                    AppRefusalKind::Unreachable,
                    format!("{}: {message}", record.app.id()),
                )
            })?;
        let blocks = if widget.placement == Placement::Overview {
            read.blocks.into_iter().take(1).collect()
        } else {
            read.blocks
        };
        let answer = ScreenRead {
            title: read.title,
            blocks,
        };
        let until = Instant::now() + Duration::from_secs(u64::from(widget.refresh()));
        let mut screens = lock(&self.screens);
        if screens.len() > 1024 {
            screens.clear();
        }
        screens.insert(key, (until, answer.clone()));
        Ok(answer)
    }

    fn module_of(&self, section: &str) -> Module {
        self.settings
            .sections
            .get(section)
            .and_then(|declaration| declaration.module)
            .unwrap_or(Module::Apps)
    }

    /// Whose screen the one of `widget` is, and the places of the app: the
    /// first block of a screen of an app's own (ADR 87). A detail is none of
    /// the places, so none is the current one then.
    fn places(&self, record: &AppRecord, widget: &Widget, lang: &str) -> Block {
        let manifest = &record.app.manifest;
        let info = &manifest.app;
        Block::Places {
            app: info.id.to_string(),
            name: info.names.pick(&info.name, lang).to_string(),
            icon: info.icon.as_str().to_string(),
            section: info.section.as_str().to_string(),
            places: info
                .places
                .iter()
                .filter_map(|id| manifest.place(id.as_str()))
                .map(|place| PlaceLink {
                    title: place.short_title(lang),
                    target: manifest.target_of(place, None),
                    current: place.id == widget.id,
                })
                .collect(),
        }
    }

    /// The actions of `record` waiting for an operator's permission, listed
    /// with one button that grants them all after one question.
    fn waiting_actions(&self, record: &AppRecord, tx: &Texts<'_>) -> Option<Block> {
        let ungranted = record.app.grants.ungranted(&record.app.manifest);
        if ungranted.is_empty() || !tx.caller.is_some_and(|caller| caller.role.may_act()) {
            return None;
        }
        let lang = tx.lang.code();
        let labels: Vec<String> = ungranted
            .iter()
            .filter_map(|id| {
                record
                    .app
                    .manifest
                    .action(id.as_str())
                    .map(|action| format!("{} ({id})", action.labels.pick(&action.label, lang)))
            })
            .collect();
        let ids: Vec<&str> = ungranted.iter().map(LocalId::as_str).collect();
        let ids = ids.join(", ");
        let info = &record.app.manifest.app;
        let name = info.names.pick(&info.name, lang);
        let mut grants = record.app.grants.clone();
        grants.actions = record
            .app
            .manifest
            .actions
            .iter()
            .map(|action| action.id.clone())
            .collect();
        let confirm = tx
            .t("apps.ungranted.confirm")
            .replace("{app}", name)
            .replace("{actions}", &ids);
        let command = Command::call(
            "app_update",
            serde_json::json!({ "id": record.app.id().as_str(), "grants": grants }),
        )
        .confirmed(confirm);
        Some(Block::Form {
            title: tx.t("apps.ungranted.title"),
            note: Some(
                tx.t("apps.ungranted.list")
                    .replace("{actions}", &labels.join(", ")),
            ),
            command,
            fields: Vec::new(),
            submit: tx.t("apps.ungranted.grant"),
            error: None,
        })
    }

    /// The screen `target` names, of an app the reader sees (ADR 87). To
    /// anybody else, of an app that is not there and of a widget that is no
    /// screen of its own, the answer is one and the same (ADR 22).
    ///
    /// # Errors
    ///
    /// As [`screen`](Self::screen).
    pub async fn place_screen(
        &self,
        (id, screen, item): (&str, &str, Option<&str>),
        tx: &Texts<'_>,
    ) -> Result<Screen, AppError> {
        let record = self.seen(id, tx.caller, Reach::Read).await?;
        if record.app.manifest.place(screen).is_none() {
            return Err(not_installed(id));
        }
        self.screen(id, screen, item, tx).await
    }

    /// One widget of an enabled app, as a screen: the app's answer, read as
    /// untrusted data. A screen of the app's own starts with whose it is
    /// ([`Block::Places`]). `item` says which thing of a list is meant; one
    /// that is not well formed is none.
    ///
    /// # Errors
    ///
    /// [`AppRefusalKind::NotFound`] for an unknown app or widget,
    /// [`AppRefusalKind::Disabled`], [`AppRefusalKind::NotOffered`] for an
    /// app not served over HTTP, [`AppRefusalKind::Unreachable`] when the
    /// app's answer could not be had or read.
    pub async fn screen(
        &self,
        id: &str,
        widget: &str,
        item: Option<&str>,
        tx: &Texts<'_>,
    ) -> Result<Screen, AppError> {
        // Not said to exist to who is not in its audience (ADR 22), nor
        // granted to read it by its rule (ADR 49).
        let record = self.seen(id, tx.caller, Reach::Read).await?;
        self.usable(&record).map_err(AppError::Refused)?;
        let Some(widget) = record.app.manifest.widget(widget) else {
            return Err(AppError::refused(
                AppRefusalKind::NotFound,
                format!("{id} declares no widget \"{}\"", clean_to(widget, 64)),
            ));
        };
        let item = item.and_then(paapeos_core::apps::item);
        let answer = self.widget_answer(&record, widget, item, tx).await?;
        let mut blocks = answer.blocks;
        if widget.placement == Placement::Screen {
            blocks.insert(0, self.places(&record, widget, tx.lang.code()));
        }
        if let Some(block) = self.waiting_actions(&record, tx) {
            blocks.push(block);
        }
        Ok(Screen {
            module: self.module_of(record.app.manifest.app.section.as_str()),
            title: answer.title.unwrap_or_else(|| {
                widget
                    .titles
                    .pick(&widget.title, tx.lang.code())
                    .to_string()
            }),
            blocks,
        })
    }

    /// The apps of a section, as a screen: a card per enabled app, then the
    /// blocks of every widget placed in the section. An app that fails says
    /// so in a notice; the others still show.
    ///
    /// # Errors
    ///
    /// [`AppRefusalKind::NotFound`] for an unknown section, or
    /// [`AppError::Unavailable`] when the store cannot be read.
    pub async fn section_screen(&self, section: &str, tx: &Texts<'_>) -> Result<Screen, AppError> {
        let Some(declaration) = self.settings.sections.get(section) else {
            return Err(no_section(section));
        };
        self.section_screen_led(declaration, tx, Vec::new()).await
    }

    /// Like [`section_screen`](Self::section_screen), with `lead` first: what
    /// the section shows of its own (ADR 26), such as the home in a section
    /// `home`. The section is empty only when both are. It is given whole,
    /// since the server adds some that no app can be placed in
    /// ([`paapeos_core::sections::IMPLICIT`]).
    ///
    /// # Errors
    ///
    /// As [`section_screen`](Self::section_screen).
    pub async fn section_screen_led(
        &self,
        declaration: &SectionDeclaration,
        tx: &Texts<'_>,
        lead: Vec<Block>,
    ) -> Result<Screen, AppError> {
        // A section the reader is not in the audience of is no section to
        // them: it is not said to exist (ADR 22).
        if !declaration.shown_to(tx.caller) {
            return Err(no_section(declaration.id.as_str()));
        }
        let lang = tx.lang.code();
        let mut blocks = lead;
        blocks.extend(self.section_blocks(declaration, tx).await?);
        if blocks.is_empty() {
            blocks.push(Block::Notice {
                title: String::new(),
                tone: Tone::Empty,
                text: tx.t("apps.section_empty"),
                detail: None,
                code: None,
            });
        }
        Ok(Screen {
            module: declaration.module.unwrap_or(Module::Apps),
            title: declaration.names.get(lang).to_string(),
            blocks,
        })
    }

    /// What installed apps add to the screen of the built-in `module`:
    /// nothing while the platform is off or no enabled app is placed in
    /// its section, so the module's screen is then what it was before
    /// apps; a notice when the apps cannot be read.
    pub async fn module_blocks(&self, module: Module, tx: &Texts<'_>) -> Vec<Block> {
        if !self.enabled() {
            return Vec::new();
        }
        let Some(declaration) = self
            .settings
            .sections
            .all()
            .iter()
            .find(|declaration| declaration.module == Some(module))
        else {
            return Vec::new();
        };
        match self.section_blocks(declaration, tx).await {
            Ok(blocks) => blocks,
            Err(error) => vec![Block::Notice {
                title: String::new(),
                tone: Tone::Failed,
                text: tx.t("apps.section_failed"),
                detail: Some(error.to_string()),
                code: None,
            }],
        }
    }

    /// Whether `caller` gets as far as `level` with the app `record`: by its
    /// rule when it has one (ADR 49); otherwise they are in its audience and
    /// in its section's (ADR 22). Anyone anonymous in open mode reads as a
    /// viewer. The role an action asks for is asked besides.
    fn shown(&self, record: &AppRecord, caller: Option<&Principal>, level: Reach) -> bool {
        let app = &record.app.manifest.app;
        if let Some(granted) = self.visible.app(app.id.as_str()) {
            return granted >= level;
        }
        app.audience.admits(caller)
            && self
                .settings
                .sections
                .get(app.section.as_str())
                .is_none_or(|section| section.shown_to(caller))
    }

    /// Whether `record` answers with screens the reader may open.
    fn served(&self, record: &AppRecord, tx: &Texts<'_>) -> bool {
        matches!(record.app.manifest.entry, Entry::Http { .. })
            && self.settings.platform.enabled
            && self.shown(record, tx.caller, Reach::Read)
    }

    /// A card per enabled app placed in `declaration`, which leads to the
    /// first of its places when it has any; the screens of theirs that are no
    /// place (ADR 87); then the blocks of every widget placed there. Empty
    /// when no enabled app is.
    ///
    /// # Errors
    ///
    /// [`AppError::Unavailable`] when the store cannot be read.
    pub async fn section_blocks(
        &self,
        declaration: &SectionDeclaration,
        tx: &Texts<'_>,
    ) -> Result<Vec<Block>, AppError> {
        let lang = tx.lang.code();
        let records: Vec<AppRecord> = self
            .records(tx.caller)
            .await?
            .into_iter()
            .filter(|record| {
                record.app.enabled() && record.app.manifest.app.section == declaration.id
            })
            .collect();
        let mut blocks = Vec::new();
        if !records.is_empty() {
            let cards = records
                .iter()
                .map(|record| {
                    let manifest = &record.app.manifest;
                    let info = &manifest.app;
                    let first = info
                        .places
                        .first()
                        .filter(|_| self.served(record, tx))
                        .and_then(|id| manifest.place(id.as_str()));
                    Card {
                        title: info.names.pick(&info.name, lang).to_string(),
                        subtitle: info
                            .summary
                            .as_deref()
                            .map(|summary| info.summaries.pick(summary, lang).to_string()),
                        status: record.app.health.map(|health| Status {
                            health,
                            label: tx.t(health.text_key()),
                        }),
                        // Its own screens come before its page elsewhere.
                        target: first.map(|place| manifest.target_of(place, None)),
                        url: match &manifest.entry {
                            Entry::Link { url } => Some(url.clone()).filter(|url| !url.is_empty()),
                            _ if first.is_some() => None,
                            _ => info.homepage.clone(),
                        },
                        ..Card::default()
                    }
                })
                .collect();
            blocks.push(Block::Cards {
                title: tx.t("apps.installed"),
                style: CardStyle::Panel,
                cards,
            });
        }
        let served: Vec<&AppRecord> = records
            .iter()
            .filter(|record| self.served(record, tx))
            .collect();
        let more: Vec<Card> = served
            .iter()
            .flat_map(|record| {
                let manifest = &record.app.manifest;
                let info = &manifest.app;
                let other = |widget: &&Widget| {
                    widget.placement == Placement::Screen && !info.places.contains(&widget.id)
                };
                manifest.widgets.iter().filter(other).map(|widget| Card {
                    title: widget.titles.pick(&widget.title, lang).to_string(),
                    subtitle: Some(info.names.pick(&info.name, lang).to_string()),
                    target: Some(manifest.target_of(widget, None)),
                    ..Card::default()
                })
            })
            .collect();
        if !more.is_empty() {
            blocks.push(Block::Cards {
                title: String::new(),
                style: CardStyle::Row,
                cards: more,
            });
        }
        if !served.is_empty() && approved_without_apps(tx.asker) {
            blocks.push(Block::Notice {
                title: String::new(),
                tone: Tone::NotConfigured,
                text: tx.t("apps.approve_again"),
                detail: None,
                code: None,
            });
            blocks.push(Block::Table {
                title: String::new(),
                note: None,
                columns: vec![Column::text(String::new())],
                rows: vec![vec![Cell::Link {
                    text: tx.t("device.approve_title"),
                    url: "/device".to_string(),
                }]],
            });
        }
        for record in served {
            for widget in record
                .app
                .manifest
                .widgets
                .iter()
                .filter(|widget| widget.placement == Placement::Section)
            {
                // On the heap: every screen of a module holds this one.
                match Box::pin(self.widget_answer(record, widget, None, tx)).await {
                    Ok(found) => blocks.extend(found.blocks),
                    Err(error) => blocks.push(Block::Notice {
                        title: widget.titles.pick(&widget.title, lang).to_string(),
                        tone: Tone::Failed,
                        text: tx.t("apps.widget_failed"),
                        detail: Some(error.to_string()),
                        code: None,
                    }),
                }
            }
        }
        Ok(blocks)
    }

    // ------------------------------------------------------------- actions

    /// Runs the action `action` of the app `id` for `actor`, who is `asker`
    /// and whom [`may_run`](Self::may_run) admits, with parameters that match
    /// their declaration. The app is told the person's key only when `asker`
    /// may open their apps. Audited as `app.<id>.<verb>`: `requested` before
    /// the app is called, then the outcome the app answered, or the reason it
    /// could not. A personal action is audited as `app.<id>.personal`, a
    /// refusal of it too, in words that do not say what it was, and is no
    /// event: what the app and the refusal say goes to the caller alone.
    ///
    /// # Errors
    ///
    /// A refusal, recorded: [`AppRefusalKind::Forbidden`],
    /// [`AppRefusalKind::NotFound`], [`AppRefusalKind::Disabled`],
    /// [`AppRefusalKind::NotGranted`], [`AppRefusalKind::Invalid`] (with
    /// the parameter), [`AppRefusalKind::TooMany`]; or
    /// [`AppError::Unavailable`] when the audit log cannot be written.
    pub async fn run_action(
        &self,
        asker: &Asker,
        actor: &Principal,
        id: &str,
        action: &str,
        params: Map<String, Value>,
        lang: &str,
    ) -> Result<ActionDone, AppError> {
        let record = match self.record(id).await {
            Ok(record) => Ok(record),
            Err(AppError::Refused(refusal)) => Err(refusal),
            Err(error) => return Err(error),
        };
        // Of the app as it is, seen by the caller or not: an attempt at a
        // personal action is never named, and neither is why.
        let personal = record
            .as_ref()
            .ok()
            .and_then(|record| record.app.manifest.action(action))
            .is_some_and(|declared| declared.personal);
        let run = self.run_known(asker, actor, record, (id, action), params, lang);
        match crate::audit::current().filter(|_| personal) {
            Some(context) => {
                let context = crate::audit::AuditContext {
                    reason: None,
                    ..context
                };
                crate::audit::within(context, run).await
            }
            None => run.await,
        }
    }

    async fn run_known(
        &self,
        asker: &Asker,
        actor: &Principal,
        record: Result<AppRecord, AppRefusal>,
        (id, action): (&str, &str),
        params: Map<String, Value>,
        lang: &str,
    ) -> Result<ActionDone, AppError> {
        let declared = record
            .as_ref()
            .ok()
            .and_then(|record| record.app.manifest.action(action))
            .cloned();
        let personal = declared.as_ref().is_some_and(|declared| declared.personal);
        let (fallback, about) = if personal {
            (acts::personal_verb(id), id.to_string())
        } else {
            let name = format!("app.{}.{}", clean_to(id, 32), clean_to(action, 32));
            (name.clone(), name)
        };
        // An app the caller does not see answers as one that is not there.
        let record = record.and_then(|record| {
            if self.shown(&record, Some(actor), Reach::Discover) {
                Ok(record)
            } else {
                Err(AppRefusal::new(
                    AppRefusalKind::NotFound,
                    not_installed(id).to_string(),
                ))
            }
        });
        if personal && record.is_ok() {
            let admission = self.admit_personal(asker, actor, id);
            self.admitted(admission, actor, &fallback, &about).await?;
        } else {
            self.throttled(actor, &fallback, &about).await?;
        }
        let granted = self
            .visible
            .app(id)
            .is_some_and(|level| level >= Reach::Operate);
        let for_members =
            record.is_ok() && declared.as_ref().is_some_and(|action| action.for_members());
        if !granted && !for_members {
            self.may_act(actor, &fallback, &about).await?;
        }
        let record = match record {
            Ok(record) => record,
            Err(refusal) => {
                return Err(self
                    .refuse(
                        actor,
                        Refusal {
                            action: fallback,
                            target: about,
                            refusal,
                        },
                    )
                    .await)
            }
        };
        let audit_name = match &declared {
            Some(declared) if !personal => format!("app.{id}.{}", declared.audit.verb),
            _ => fallback,
        };
        let refuse = |refusal: AppRefusal| {
            let kept = if personal {
                acts::unnamed(&refusal).to_string()
            } else {
                refusal.message.clone()
            };
            let refusal = Refusal {
                action: audit_name.clone(),
                target: id.to_string(),
                refusal,
            };
            self.refuse_saying(actor, refusal, kept)
        };
        if let Err(refusal) = self.usable(&record) {
            return Err(refuse(refusal).await);
        }
        let Some(declared) = declared else {
            let refusal = AppRefusal::new(
                AppRefusalKind::NotFound,
                format!("{id} declares no action \"{}\"", clean_to(action, 64)),
            );
            return Err(refuse(refusal).await);
        };
        if let Err(refusal) = self.admits(asker, actor, &record, &declared) {
            return Err(refuse(refusal).await);
        }
        let params = match check_params(&declared, params) {
            Ok(params) => params,
            Err(refusal) => return Err(refuse(refusal).await),
        };
        let target = audit_target(&declared, &params, id);
        self.requested(actor, &audit_name, &target).await?;
        let request = request_id();
        let body =
            serde_json::to_vec(&serde_json::json!({ "request_id": request, "params": params }))
                .map_err(unavailable)?;

        let answer = self
            .call(
                &record,
                lang,
                (Some(actor), asker.storage_owner(Own::Apps).as_deref()),
                &request,
                AppRequest::Action {
                    action: declared.id.as_str(),
                    body: &body,
                },
            )
            .await;
        let reached = answer.is_ok();
        let Said {
            outcome,
            message,
            param,
            answered,
        } = match answer {
            Ok(bytes) => read_outcome(&bytes, &declared),
            Err(error) => Said::nothing(clean_to(error.message(), 300)),
        };
        let (event, message) = if personal {
            let (outcome, message) = acts::unsaid(outcome, message, reached);
            let event = self.ended(actor, &audit_name, &target, outcome).await?;
            (event, message)
        } else {
            let event = self.done(actor, &audit_name, &target, outcome).await?;
            (event, message)
        };
        let done = ActionDone {
            event,
            message,
            param,
            answered,
        };
        lock(&self.screens).retain(|(app, ..), _| app != record.app.id());
        Ok(done)
    }

    // -------------------------------------------------------------- search

    /// Asks every enabled app that offers search for `query`, at most
    /// `max_results` results each, as each declares them.
    ///
    /// # Errors
    ///
    /// [`AppRefusalKind::Invalid`] for an empty or too long query, or
    /// [`AppError::Unavailable`] when the store cannot be read.
    pub async fn search(&self, query: &str, tx: &Texts<'_>) -> Result<SearchResults, AppError> {
        let query = query.trim();
        let length = query.chars().count();
        if length == 0 || length > 100 || query.chars().any(char::is_control) {
            return Err(AppError::Refused(AppRefusal {
                kind: AppRefusalKind::Invalid,
                message: "a search has from 1 to 100 characters".into(),
                field: Some("q".into()),
            }));
        }
        let mut results = SearchResults {
            hits: Vec::new(),
            failed: Vec::new(),
        };
        let owner = tx.asker.storage_owner(Own::Apps);
        for record in self.store.apps().await.map_err(unavailable)? {
            let Some(declared) = record.app.manifest.search.clone() else {
                continue;
            };
            if !self.shown(&record, tx.caller, Reach::Read) {
                // Never asked, so it cannot even answer (ADR 22).
                continue;
            }
            if self.usable(&record).is_err() || length < declared.min_query() as usize {
                continue;
            }
            match self
                .call(
                    &record,
                    tx.lang.code(),
                    (tx.caller, owner.as_deref()),
                    &request_id(),
                    AppRequest::Search {
                        query,
                        limit: declared.max_results(),
                    },
                )
                .await
            {
                Ok(bytes) => results
                    .hits
                    .extend(read_hits(&record.app, &bytes, &declared)),
                Err(error) => results.failed.push(SearchFailure {
                    app: record.app.id().clone(),
                    message: clean_to(error.message(), 300),
                }),
            }
        }
        Ok(results)
    }

    // ------------------------------------------------------------ app read

    /// Which app holds `secret`, when it may read `capability`: enabled,
    /// served over HTTP, and granted that capability.
    ///
    /// # Errors
    ///
    /// [`AppRefusalKind::Forbidden`] for a secret of no app (which app is
    /// not said), [`AppRefusalKind::Disabled`], or
    /// [`AppRefusalKind::NotGranted`].
    pub async fn authorize_read(
        &self,
        secret: &str,
        capability: Capability,
    ) -> Result<AppId, AppError> {
        let given = hash_secret(secret);
        let record = self
            .store
            .apps()
            .await
            .map_err(unavailable)?
            .into_iter()
            .find(|record| hash_secret(&record.secret) == given)
            .ok_or_else(|| AppError::refused(AppRefusalKind::Forbidden, "not an app's secret"))?;
        self.usable(&record).map_err(AppError::Refused)?;
        if !record.app.grants.may_read(capability) {
            return Err(AppError::refused(
                AppRefusalKind::NotGranted,
                format!(
                    "{} was not granted to read {}",
                    record.app.id(),
                    capability.slug()
                ),
            ));
        }
        Ok(record.app.id().clone())
    }

    // ---------------------------------------------------------------- time

    /// Checks the health of every enabled app that offers it, when due, and
    /// reads the events of every enabled app that declares them, at most
    /// once a minute. A change of health and every event read are
    /// published.
    ///
    /// # Errors
    ///
    /// [`AppError::Unavailable`] when the store cannot be read.
    pub async fn tick(&self) -> Result<AppsTick, AppError> {
        let mut report = AppsTick::default();
        if !self.settings.platform.enabled {
            return Ok(report);
        }
        let now = self.clock.now_unix();
        for record in self.store.apps().await.map_err(unavailable)? {
            if !record.app.enabled() {
                continue;
            }
            let (health_due, events_due) = lock(&self.due)
                .get(record.app.id())
                .copied()
                .unwrap_or((0, 0));
            if record.app.manifest.offers(Level::Health) && now >= health_due {
                let interval = record
                    .app
                    .manifest
                    .health
                    .as_ref()
                    .map_or(60, |h| h.interval());
                lock(&self.due)
                    .entry(record.app.id().clone())
                    .or_default()
                    .0 = now + u64::from(interval);
                report.checked += 1;
                if self.check_health(&record).await? {
                    report.changed += 1;
                }
            }
            if record.app.manifest.offers(Level::Notifications)
                && self.usable(&record).is_ok()
                && now >= events_due
            {
                lock(&self.due)
                    .entry(record.app.id().clone())
                    .or_default()
                    .1 = now + EVENTS_INTERVAL;
                let read = self.read_events(record.app.id()).await?;
                report.events += read.events;
                report.told += read.told;
                report.dropped += read.dropped;
            }
        }
        Ok(report)
    }

    /// Checks one app's health and keeps it; whether it changed.
    async fn check_health(&self, record: &AppRecord) -> Result<bool, AppError> {
        let Some(check) = &record.app.manifest.health else {
            return Ok(false);
        };
        let base = match &record.app.manifest.entry {
            Entry::Link { url } => url.trim_end_matches('/').to_string(),
            _ => record.app.endpoint.clone().unwrap_or_default(),
        };
        let url = format!("{base}{}", check.path.as_deref().unwrap_or(""));
        let health = match (&self.client, self.allowed(&url)) {
            (Some(client), Ok(())) => {
                let timeout = Duration::from_secs(u64::from(check.timeout()));
                match tokio::time::timeout(timeout, client.is_up(&url, check)).await {
                    Ok(Ok(true)) => Health::Up,
                    _ => Health::Down,
                }
            }
            _ => Health::Unknown,
        };
        let from = record.app.health.unwrap_or(Health::Unknown);
        if record.app.health == Some(health) {
            return Ok(false);
        }
        let id = record.app.id().clone();
        self.change(&id, |app| app.health = Some(health)).await?;
        self.publish(EventKind::HealthChanged {
            subject: format!("app:{id}"),
            from,
            to: health,
        })
        .await;
        Ok(true)
    }

    /// Changes an app's record by `change`, deciding again when another
    /// writer won. Returns the app as written, `None` when it is gone.
    async fn change(
        &self,
        id: &AppId,
        change: impl Fn(&mut InstalledApp),
    ) -> Result<Option<AppRecord>, AppError> {
        for _ in 0..RETRIES {
            let Some(current) = self.store.app(id).await.map_err(unavailable)? else {
                return Ok(None);
            };
            let mut record = current.clone();
            change(&mut record.app);
            record.app.revision += 1;
            if self
                .store
                .put_app(record.clone(), Some(current.app.revision))
                .await
                .map_err(unavailable)?
            {
                return Ok(Some(record));
            }
        }
        Err(AppError::Unavailable(format!(
            "{id} changed too often to be written"
        )))
    }

    /// Reads one page of an app's events, publishes those that are for
    /// everybody and tells each of the others to its person.
    async fn read_events(&self, id: &AppId) -> Result<AppsTick, AppError> {
        let mut read = AppsTick::default();
        let Some(record) = self.store.app(id).await.map_err(unavailable)? else {
            return Ok(read);
        };
        let after = record.app.events_cursor.clone().unwrap_or_default();
        let Ok(bytes) = self
            .call(
                &record,
                "en",
                (None, None),
                &request_id(),
                AppRequest::Events { after: &after },
            )
            .await
        else {
            return Ok(read);
        };
        let Some(page) = read_app_events(&record.app, &bytes) else {
            return Ok(read);
        };
        read.events = page.events.len();
        // The cursor moves first: an event is published at most once, and
        // a page that cannot be kept is asked again.
        if page.next != record.app.events_cursor {
            self.change(id, |app| app.events_cursor.clone_from(&page.next))
                .await?;
        }
        let now = self.clock.now_unix();
        if let Err(error) = self.remember_requests(&record, &page.attention, now).await {
            tracing::warn!(app = %id, %error, "the requests of an app were not kept");
        }
        for event in page.events {
            self.publish(event).await;
        }
        let given = self.tell_people(&record, &page.personal).await;
        (read.told, read.dropped) = (given.told, given.dropped);
        Ok(read)
    }
}

fn no_section(id: &str) -> AppError {
    AppError::refused(
        AppRefusalKind::NotFound,
        format!("no section \"{}\"", clean_to(id, 64)),
    )
}

fn not_installed(id: &str) -> AppError {
    AppError::refused(
        AppRefusalKind::NotFound,
        format!("no app \"{}\" is installed", clean_to(id, 64)),
    )
}

/// Takes the addresses out of `manifest`, for who only knows the app is
/// there.
fn withhold(manifest: &mut Manifest) {
    manifest.app.homepage = None;
    manifest.health = None;
    if let Entry::Link { url } = &mut manifest.entry {
        url.clear();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `host` or `host:port` of an address, lowercase.
fn authority(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// A random id for one call.
fn request_id() -> String {
    let mut bytes = [0u8; 16];
    // Without randomness the id is only less unique: it is for logs.
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A new app secret: the prefix and 256 random bits.
fn new_secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("the system gave no randomness: {error}"))?;
    Ok(format!(
        "{SECRET_PREFIX}{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

/// What is said to whoever asks for an action without the file it needs: MCP
/// and the catalog carry no bytes.
#[must_use]
pub(crate) fn file_not_given(name: &str) -> String {
    format!(
        "{name} is a file, which is sent from a form of paapeOS or with `paapeos actions run --file`: a program that only calls actions cannot send it"
    )
}

/// The parameters, checked against their declaration: no unknown name,
/// every required one, each of its type and within its bounds.
fn check_params(
    declared: &ActionDeclaration,
    given: Map<String, Value>,
) -> Result<Map<String, Value>, AppRefusal> {
    declared.check_params(given, Given::All).map_err(|problem| {
        let name = clean_to(problem.param(), 64);
        let is_file = declared
            .params
            .iter()
            .any(|param| param.kind.is_file() && param.name.as_str() == name);
        AppRefusal {
            kind: AppRefusalKind::Invalid,
            message: match problem {
                ParamProblem::Undeclared(_) => ParamProblem::Undeclared(name.clone()).to_string(),
                ParamProblem::Missing(_) if is_file => file_not_given(&name),
                known => known.to_string(),
            },
            field: Some(format!("params.{name}")),
        }
    })
}

/// The audit target: `audit.target` with every `{param}` filled, the
/// values that must not be stored left out.
///
/// Of a personal action nothing says what it was:
///
/// - its entry keeps who ran it, the verb `app.<id>.personal`, the app's id
///   as the target and how it ended; not its own verb nor a parameter,
///   whatever `audited` says, nor the reason the caller gave;
/// - nothing is published to the event log;
/// - when it failed the entry says so in a fixed sentence: the app's own
///   words go only to the caller, in the answer;
/// - its entries are read only by an operator and by who ran it
///   ([`Service::audit_for`](crate::Service::audit_for)).
fn audit_target(declared: &ActionDeclaration, params: &Map<String, Value>, id: &str) -> String {
    let Some(template) = declared
        .audit
        .target
        .as_ref()
        .filter(|_| !declared.personal)
    else {
        return id.to_string();
    };
    let mut target = template.clone();
    for param in &declared.params {
        let value = if param.is_audited() {
            match params.get(param.name.as_str()) {
                Some(Value::String(text)) => clean_to(text, 100),
                Some(other) => other.to_string(),
                None => String::new(),
            }
        } else {
            "(not recorded)".to_string()
        };
        target = target.replace(&format!("{{{}}}", param.name), &value);
    }
    target
}

#[derive(Deserialize)]
struct Outcome {
    outcome: String,
    #[serde(default)]
    message: Option<String>,
    /// Anything: what is no declared parameter is ignored.
    #[serde(default)]
    param: Value,
}

/// What an app said of an action it was asked to run.
struct Said {
    outcome: AuditOutcome,
    message: Option<String>,
    param: Option<LocalId>,
    /// Whether it said how it went.
    answered: bool,
}

impl Said {
    /// It said nothing that could be read, and `why`.
    fn nothing(why: String) -> Said {
        Said {
            outcome: AuditOutcome::Failed(why),
            message: None,
            param: None,
            answered: false,
        }
    }
}

/// The app's answer to the action `declared`, read as untrusted data.
fn read_outcome(bytes: &[u8], declared: &ActionDeclaration) -> Said {
    let unreadable = || Said::nothing("the app's answer could not be read".into());
    if bytes.len() > SMALL_ANSWER_MAX {
        return unreadable();
    }
    let Ok(answer) = serde_json::from_slice::<Outcome>(bytes) else {
        return unreadable();
    };
    let message = answer.message.as_deref().map(|m| clean_to(m, 500));
    match answer.outcome.as_str() {
        "succeeded" => Said {
            outcome: AuditOutcome::Succeeded,
            message,
            param: None,
            answered: true,
        },
        "failed" => Said {
            outcome: AuditOutcome::Failed(
                message
                    .clone()
                    .unwrap_or_else(|| "the app says it failed".into()),
            ),
            message,
            param: declared
                .params
                .iter()
                .map(|param| &param.name)
                .find(|name| answer.param == name.as_str())
                .cloned(),
            answered: true,
        },
        _ => unreadable(),
    }
}

#[derive(Deserialize)]
struct Hits {
    results: Vec<Value>,
}

#[derive(Deserialize)]
struct Hit {
    kind: LocalId,
    title: String,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    screen: Option<LocalId>,
    #[serde(default)]
    item: Option<String>,
}

/// An app's search results, read as untrusted data: declared kinds only,
/// at most `max_results`, an address only when `http` or `https`, a screen
/// only when the app declares it, and where it opens when that is a screen of
/// the app's own (ADR 87).
fn read_hits(
    app: &InstalledApp,
    bytes: &[u8],
    declared: &paapeos_core::apps::SearchDeclaration,
) -> Vec<SearchHit> {
    if bytes.len() > SMALL_ANSWER_MAX {
        return Vec::new();
    }
    let Ok(hits) = serde_json::from_slice::<Hits>(bytes) else {
        return Vec::new();
    };
    hits.results
        .into_iter()
        .filter_map(|value| serde_json::from_value::<Hit>(value).ok())
        .filter(|hit| declared.kinds.contains(&hit.kind))
        .take(declared.max_results() as usize)
        .map(|hit| SearchHit {
            target: hit.screen.as_ref().and_then(|screen| {
                let own = |widget: &&Widget| {
                    widget.placement == Placement::Screen && widget.screen == *screen
                };
                let widget = app.manifest.widgets.iter().find(own)?;
                Some(app.manifest.target_of(widget, hit.item.as_deref()))
            }),
            app: app.id().clone(),
            kind: hit.kind,
            title: clean_to(&hit.title, 200),
            subtitle: hit.subtitle.as_deref().map(|s| clean_to(s, 200)),
            url: hit.url.filter(|url| is_web_url(url)),
            screen: hit
                .screen
                .filter(|screen| app.manifest.widgets.iter().any(|w| &w.screen == screen)),
        })
        .collect()
}

#[derive(Deserialize)]
struct AppEvents {
    events: Vec<Value>,
    #[serde(default)]
    next: Option<String>,
}

#[derive(Clone, Deserialize)]
struct AppEventIn {
    id: LocalId,
    key: String,
    text: String,
    #[serde(default)]
    at: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    resolved: bool,
    /// The key of the one person it is for. An event that has the member at
    /// all, also as `null`, is for one person: it is never published.
    #[serde(default, deserialize_with = "of_a_person")]
    person: Option<String>,
    /// The widget with `placement = "screen"` it leads to.
    #[serde(default)]
    screen: Option<String>,
    /// Which thing of that screen.
    #[serde(default)]
    item: Option<String>,
}

fn of_a_person<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(value).map(|key: Option<String>| Some(key.unwrap_or_default()))
}

/// What a page of an app's events holds.
struct EventsRead {
    /// Those for everybody who may see the app.
    events: Vec<EventKind>,
    /// Those for one person, as they came.
    personal: Vec<AppEventIn>,
    /// Those whose declaration says an unresolved event needs attention, as
    /// they came: the requests that wait for people.
    attention: Vec<AppEventIn>,
    /// The cursor to ask with next.
    next: Option<String>,
}

/// An app's events page, read as untrusted data: declared ids only, at
/// most [`EVENTS_PER_CALL`], texts cut, addresses only when `http` or
/// `https`, and the next cursor when it is short printable text. One that
/// names a person is kept apart.
fn read_app_events(app: &InstalledApp, bytes: &[u8]) -> Option<EventsRead> {
    if bytes.len() > SMALL_ANSWER_MAX {
        return None;
    }
    let page: AppEvents = serde_json::from_slice(bytes).ok()?;
    let next = page
        .next
        .filter(|next| next.len() <= CURSOR_MAX && !next.chars().any(char::is_control));
    let (personal, events): (Vec<AppEventIn>, Vec<AppEventIn>) = page
        .events
        .into_iter()
        .take(EVENTS_PER_CALL)
        .filter_map(|value| serde_json::from_value::<AppEventIn>(value).ok())
        .partition(|event| event.person.is_some());
    let mut attention: Vec<AppEventIn> = Vec::new();
    let events: Vec<EventKind> = events
        .into_iter()
        .filter_map(|event| {
            let declared = app.manifest.event(event.id.as_str())?;
            if declared.attention {
                attention.push(event.clone());
            }
            Some(EventKind::AppEvent {
                app: app.id().clone(),
                event: event.id,
                key: clean_to(&event.key, 128),
                text: clean_to(&event.text, 500),
                severity: declared.severity,
                resolved: event.resolved,
                url: event.url.filter(|url| is_web_url(url)),
            })
        })
        .collect();
    for event in &personal {
        if app
            .manifest
            .event(event.id.as_str())
            .is_some_and(|declared| declared.attention)
        {
            attention.push(event.clone());
        }
    }
    // Events come with a cursor that moves past them; without one, the same
    // page would be read, and published, again every minute.
    let some = !events.is_empty() || !personal.is_empty();
    if some && (next.is_none() || next == app.events_cursor) {
        return None;
    }
    Some(EventsRead {
        events,
        personal,
        attention,
        next: next.or_else(|| app.events_cursor.clone()),
    })
}
