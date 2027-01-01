//! The app manifest, version 1 (ADR 13): what an app is, where it shows,
//! how the core reaches it, what it asks for and what it offers.
//!
//! The file form is TOML (`paapeos-app.toml`); the wire form, served by an
//! app at `/.well-known/paapeos/manifest`, is the same structure in JSON.
//! Both are read by [`Manifest::from_toml`] and [`Manifest::from_json`],
//! which parse and then [validate](Manifest::validate): every table is
//! closed, every list and text is bounded, and a refusal is a
//! [`ManifestError`] that names the field and the rule.
//!
//! What depends on the installation (the core's version, the sections, the
//! adapters of this build) is checked by [`Manifest::check_against`].

use super::{exact, AppId, LocalId, Requirement, Version, PLACES_MAX};
use crate::model::Audience;
use crate::presentation::ui::FileKind;
use crate::sections::{check_text, IconName, SectionCatalog, SectionId, SectionRule};
use crate::service::{AdapterInfo, Capability};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The manifest formats this build reads.
pub const MANIFEST_VERSIONS: [u32; 1] = [1];
/// The protocol an `http` entry speaks.
pub const PROTOCOL: &str = "paapeos-app/1";
/// The largest manifest read, in bytes.
pub const MANIFEST_MAX_BYTES: usize = 64 * 1024;

/// Most widgets in a manifest.
pub const WIDGETS_MAX: usize = 16;
/// Most actions in a manifest.
pub const ACTIONS_MAX: usize = 32;
/// Most events in a manifest.
pub const EVENTS_MAX: usize = 32;
/// Most parameters of an action.
pub const PARAMS_MAX: usize = 8;
/// Most choices of a `choice` or a `many` parameter.
pub const CHOICES_MAX: usize = 32;
/// Most authors.
pub const AUTHORS_MAX: usize = 16;
/// Most capabilities in `provides` or `reads`.
pub const CAPABILITIES_MAX: usize = 16;

/// A text in English with optional Spanish and Portuguese translations.
/// The reader's language is used when present, English otherwise.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Translations {
    /// Spanish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub es: Option<String>,
    /// Portuguese.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pt: Option<String>,
}

impl Translations {
    /// The text in the language `code` (`en`, `es`, `pt` or a longer tag),
    /// `english` when it has no translation.
    #[must_use]
    pub fn pick<'a>(&'a self, english: &'a str, code: &str) -> &'a str {
        let translated = match code.get(..2) {
            Some("es") => self.es.as_deref(),
            Some("pt") => self.pt.as_deref(),
            _ => None,
        };
        translated.unwrap_or(english)
    }

    fn is_empty(&self) -> bool {
        self.es.is_none() && self.pt.is_none()
    }

    fn check(&self, field: &str, min: usize, max: usize) -> Result<(), ManifestError> {
        for (code, text) in [("es", &self.es), ("pt", &self.pt)] {
            if let Some(text) = text {
                text_rule(&format!("{field}.{code}"), text, min, max)?;
            }
        }
        Ok(())
    }
}

/// What an app offers. Each level needs its declaration (see
/// [`Manifest::validate`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// A tile with the icon and the name in the section.
    Shortcut,
    /// Up or down, from the app's health check.
    Health,
    /// A widget for the overview.
    Overview,
    /// Blocks in the section's screen, or screens of its own.
    Screen,
    /// Actions a person can ask for, confirmed and audited.
    Actions,
    /// Events that may become notifications.
    Notifications,
    /// Results in the search.
    Search,
    /// One this build does not know, read from a newer server; refused in
    /// a manifest.
    #[serde(other)]
    Unknown,
}

impl Level {
    /// The level's name in manifests and in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Level::Shortcut => "shortcut",
            Level::Health => "health",
            Level::Overview => "overview",
            Level::Screen => "screen",
            Level::Actions => "actions",
            Level::Notifications => "notifications",
            Level::Search => "search",
            Level::Unknown => "unknown",
        }
    }
}

/// `[app]`: identity and placement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    /// Unique in an installation, never reused for another app.
    pub id: AppId,
    /// The app's own version.
    pub version: Version,
    /// Its name in English, 1 to 120 characters.
    pub name: String,
    /// Its name in other languages.
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    pub names: Translations,
    /// One sentence in English, at most 200 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The summary in other languages.
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    pub summaries: Translations,
    /// The section it shows in.
    pub section: SectionId,
    /// Its icon, a name from the front end's set.
    pub icon: IconName,
    /// What it offers.
    pub levels: Vec<Level>,
    /// The core versions it works with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paapeos: Option<Requirement>,
    /// Its home page, `http` or `https`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Its licence, an SPDX expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Its authors' names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    /// Who sees it (ADR 22): `viewer` when absent. An app for the
    /// household says `member`; who is not in its audience finds it in no
    /// section, no search and no screen.
    #[serde(default)]
    pub audience: Audience,
    /// Its places, in the order of its bar, the first where it opens
    /// (ADR 87): the ids of widgets with `placement = "screen"`, from one to
    /// four; none when absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<LocalId>,
}

/// `[entry]`: how the core reaches the app — the service it talks to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entry {
    /// An adapter compiled into paapeOS. Its data shows in the built-in
    /// modules; the manifest places it and names it.
    Native {
        /// The adapter's name, as `paaped --adapters` lists it.
        adapter: String,
    },
    /// A program that speaks the paapeOS app protocol over HTTP. The owner
    /// gives its address when installing it, never the manifest.
    Http {
        /// Always [`PROTOCOL`].
        protocol: String,
    },
    /// A tile that opens an address.
    Link {
        /// The address, `http` or `https`.
        url: String,
    },
    /// A kind this build does not know, read from a newer server; refused
    /// in a manifest.
    #[serde(other)]
    Unknown,
}

impl Entry {
    /// `native`, `http` or `link`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Entry::Native { .. } => "native",
            Entry::Http { .. } => "http",
            Entry::Link { .. } => "link",
            Entry::Unknown => "unknown",
        }
    }
}

/// `[permissions]`: what the app asks for. Nothing is granted unless the
/// operator grants it at install.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    /// Capabilities a `native` app fills: exactly its adapter's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<Capability>,
    /// Capabilities of the core an `http` app asks to read back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<Capability>,
    /// Whether its events may become notifications.
    #[serde(default)]
    pub notify: bool,
}

/// `[health]`: how the core checks the app answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthCheck {
    /// The path asked, starting with `/`; the address itself when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The answers that mean up, as the app protocol's transport numbers
    /// them; what the transport takes for success when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_status: Vec<u16>,
    /// Seconds between checks, 15 to 3600; 60 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_seconds: Option<u32>,
    /// Seconds a check may take, 1 to 30; 5 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u32>,
}

impl HealthCheck {
    /// Seconds between checks.
    #[must_use]
    pub fn interval(&self) -> u32 {
        self.interval_seconds.unwrap_or(60)
    }

    /// Seconds a check may take.
    #[must_use]
    pub fn timeout(&self) -> u32 {
        self.timeout_seconds.unwrap_or(5)
    }
}

/// Where a widget shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// The overview: one block, `cards` or `notice`.
    Overview,
    /// The section's screen, after its own blocks.
    Section,
    /// A screen of its own, listed under the section.
    Screen,
    /// One this build does not know, read from a newer server; refused in
    /// a manifest.
    #[serde(other)]
    Unknown,
}

/// The kinds of screen block a widget may return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    /// A headline with a state and a few numbers.
    Hero,
    /// Rows and columns.
    Table,
    /// Cards.
    Cards,
    /// A sentence with a tone.
    Notice,
    /// Values over time.
    Chart,
    /// Values a person is asked for, for one of the app's actions (ADR 65).
    Form,
    /// Days, each done, of rest or without a record (ADR 87).
    Days,
    /// A countdown to a moment, with what can be done once it ends.
    Countdown,
    /// Running text to read, with a reading over a word and where it opens.
    Reading,
    /// One this build does not know, read from a newer server; refused in
    /// a manifest.
    #[serde(other)]
    Unknown,
}

/// `[[widgets]]`: one thing the app shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Widget {
    /// Unique among the widgets.
    pub id: LocalId,
    /// Where it shows.
    pub placement: Placement,
    /// Its title in English.
    pub title: String,
    /// Its title in other languages.
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    pub titles: Translations,
    /// Every block kind it may return; the core drops any other.
    pub blocks: Vec<BlockKind>,
    /// The screen the app serves for it, at `/paapeos/v1/screens/{screen}`.
    pub screen: LocalId,
    /// Seconds the core reuses an answer, 10 to 86 400; 30 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_seconds: Option<u32>,
}

impl Widget {
    /// Seconds the core reuses an answer.
    #[must_use]
    pub fn refresh(&self) -> u32 {
        self.refresh_seconds.unwrap_or(30)
    }
}

/// The type of an action's parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    /// Text, at most `max_length` characters.
    String,
    /// A whole number between `minimum` and `maximum`.
    Integer,
    /// `true` or `false`.
    Boolean,
    /// One of `choices`, or of the values the app offers when it fills the
    /// form (`options = "app"`).
    Choice,
    /// Several of `choices`: one text, the chosen ones in the declared order
    /// with a comma between them.
    Many,
    /// A calendar day, `YYYY-MM-DD`, from `from` to `to`.
    Date,
    /// An exact number, written as text with a dot, from `from` to `to`.
    Decimal,
    /// An exact number of the currency `currency`, written as text.
    Amount,
    /// A photograph: the app's own handle for a picture it was sent.
    Photo,
    /// A file: the app's own handle for one it was sent, of one of `kinds`.
    File,
    /// A JSON object, described by its schema. Only the native actions of
    /// the catalog take one (ADR 23); refused in a manifest.
    Object,
    /// One this build does not know, read from a newer server; refused in
    /// a manifest.
    #[serde(other)]
    Unknown,
}

impl ParamKind {
    /// Whether it is an exact number: a `decimal` or an `amount`.
    #[must_use]
    pub fn is_exact(self) -> bool {
        matches!(self, ParamKind::Decimal | ParamKind::Amount)
    }

    /// Whether its value stands for bytes the app was sent: a `photo` or a
    /// `file`.
    #[must_use]
    pub fn is_file(self) -> bool {
        matches!(self, ParamKind::Photo | ParamKind::File)
    }
}

/// Who says what a `choice` may be, when the manifest does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionsFrom {
    /// The app, in the form it sends.
    App,
    /// One this build does not know, read from a newer server; refused in a
    /// manifest.
    #[serde(other)]
    Unknown,
}

/// `when` of a parameter: the field that asks for it is shown, and its value
/// is sent to the app, only while another parameter has one of some values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamWhen {
    /// The name of a `choice` parameter of the same action, declared before
    /// this one, with `choices` and without a `when` of its own.
    pub param: LocalId,
    /// The choices of that parameter this one is asked for with.
    pub is: Vec<LocalId>,
}

impl ParamWhen {
    /// Whether it holds with `value` as what the parameter it names has.
    #[must_use]
    pub fn holds(&self, value: &serde_json::Value) -> bool {
        value
            .as_str()
            .is_some_and(|value| self.is.iter().any(|one| one.as_str() == value))
    }
}

/// `[[actions.params]]`: one parameter of an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    /// Its name, unique in the action.
    pub name: LocalId,
    /// Its type.
    #[serde(rename = "type")]
    pub kind: ParamKind,
    /// What a form shows, in English.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The label in other languages.
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    pub labels: Translations,
    /// Whether it must be given; `true` when absent.
    #[serde(default = "yes")]
    pub required: bool,
    /// For `string`: most characters, 1 to 1024; 256 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    /// For `integer`: the smallest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<i64>,
    /// For `integer`: the largest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<i64>,
    /// For `choice` and `many`: the allowed values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<LocalId>,
    /// For `choice`, in place of `choices`: the app offers the values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<OptionsFrom>,
    /// For `date`, `decimal` and `amount`: the smallest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// For `date`, `decimal` and `amount`: the largest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// For `decimal` and `amount`: the most digits after the decimal mark, 0
    /// to 6; 2 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<u8>,
    /// For `decimal`: the distance between two values, counted from `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// For `decimal`: what it is measured in, 1 to 16 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// For `amount`: its currency, three capital letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// For `file`: what it may be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<FileKind>,
    /// For `photo` and `file`: the most megabytes, 1 to 16; 8 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_megabytes: Option<u32>,
    /// Whether the value goes into the audit log; `true` when absent.
    #[serde(default = "yes")]
    pub audited: bool,
    /// When it is asked for; always when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<ParamWhen>,
}

fn yes() -> bool {
    true
}

impl Param {
    /// Most characters of a `string` value.
    #[must_use]
    pub fn max_length(&self) -> u32 {
        self.max_length.unwrap_or(256)
    }

    /// The most digits after the decimal mark of a `decimal` or an `amount`.
    #[must_use]
    pub fn places(&self) -> u8 {
        self.places.unwrap_or(2)
    }

    /// The most megabytes of a `photo` or a `file`.
    #[must_use]
    pub fn max_megabytes(&self) -> u32 {
        self.max_megabytes.unwrap_or(8)
    }

    /// The most bytes of a `photo` or a `file`.
    #[must_use]
    pub fn max_bytes(&self) -> u64 {
        u64::from(self.max_megabytes()) * 1024 * 1024
    }

    /// What a `photo` or a `file` may be, by its bytes; empty for another
    /// type.
    #[must_use]
    pub fn takes(&self) -> &[FileKind] {
        match self.kind {
            ParamKind::Photo => &[FileKind::Image],
            ParamKind::File => &self.kinds,
            _ => &[],
        }
    }

    /// Whether the app offers its values when it fills the form.
    #[must_use]
    pub fn offers_options(&self) -> bool {
        self.kind == ParamKind::Choice && self.options == Some(OptionsFrom::App)
    }

    /// Whether its value is a name of the app's own, which says nothing to a
    /// person: never part of a question or of an audited target.
    #[must_use]
    pub fn is_handle(&self) -> bool {
        self.kind.is_file() || self.offers_options()
    }

    /// Whether its value goes into the audit log: as it declares, and never
    /// for the handle of a file.
    #[must_use]
    pub fn is_audited(&self) -> bool {
        self.audited && !self.kind.is_file()
    }
}

/// Most megabytes of a file an app may be sent.
pub const FILE_MEGABYTES_MAX: u32 = 16;

/// How an action is recorded in the audit log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditName {
    /// A dotted verb, such as `bill.mark_paid`. The audit log records
    /// `app.<app id>.<verb>`.
    pub verb: String,
    /// What it acts on, with `{param}` placeholders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// The names of parameters the web's forms use for themselves.
const FORM_NAMES: [&str; 3] = ["command", "csrf", "dry_run"];

/// `[[actions]]`: what a person can ask the app to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "WrittenAction")]
pub struct ActionDeclaration {
    /// Unique among the actions; the route is `POST /paapeos/v1/actions/{id}`.
    pub id: LocalId,
    /// The button's text in English.
    pub label: String,
    /// The label in other languages.
    #[serde(skip_serializing_if = "Translations::is_empty")]
    pub labels: Translations,
    /// The role that may ask for it: `operator`, or `member` for an action
    /// of the household. It is a request: nothing runs that the operator did
    /// not grant.
    pub role: String,
    /// The question a person answers first, with `{param}` placeholders;
    /// empty for an action that names its [`undo`](Self::undo) and asks none.
    pub confirm: String,
    /// The question in other languages.
    #[serde(skip_serializing_if = "Translations::is_empty")]
    pub confirms: Translations,
    /// How it is recorded.
    pub audit: AuditName,
    /// Whether it is drawn as a destructive button.
    pub danger: bool,
    /// The action of this manifest that takes it back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<LocalId>,
    /// Whether it is about the caller's own data: what it was is then
    /// written nowhere.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub personal: bool,
    /// Its parameters.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
    /// Who sees it (ADR 22): who its role is for, when absent. It only
    /// narrows: an action is only ever carried out for whom its
    /// [`role`](Self::role) admits, or for whom a rule lets operate the app
    /// (ADR 49), whatever this says.
    pub audience: Audience,
}

impl ActionDeclaration {
    /// Whether it is for the household: `role = "member"`.
    #[must_use]
    pub fn for_members(&self) -> bool {
        self.role == "member"
    }
}

/// An action as a manifest writes it: what an absent `audience` means
/// depends on the role.
#[derive(Deserialize)]
#[serde(rename = "ActionDeclaration")]
struct WrittenAction {
    id: LocalId,
    label: String,
    #[serde(default)]
    labels: Translations,
    role: String,
    #[serde(default)]
    confirm: String,
    #[serde(default)]
    confirms: Translations,
    audit: AuditName,
    #[serde(default)]
    danger: bool,
    #[serde(default)]
    undo: Option<LocalId>,
    #[serde(default)]
    personal: bool,
    #[serde(default)]
    params: Vec<Param>,
    #[serde(default)]
    audience: Option<Audience>,
}

impl From<WrittenAction> for ActionDeclaration {
    fn from(written: WrittenAction) -> ActionDeclaration {
        let follows = if written.role == "member" {
            Audience::Member
        } else {
            Audience::Operator
        };
        ActionDeclaration {
            id: written.id,
            label: written.label,
            labels: written.labels,
            role: written.role,
            confirm: written.confirm,
            confirms: written.confirms,
            audit: written.audit,
            danger: written.danger,
            undo: written.undo,
            personal: written.personal,
            params: written.params,
            audience: written.audience.unwrap_or(follows),
        }
    }
}

/// How serious an event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth knowing.
    Info,
    /// Needs a look.
    Warning,
    /// Needs action.
    Critical,
    /// One this build does not know, read from a newer server; refused in
    /// a manifest.
    #[serde(other)]
    Unknown,
}

/// Whether an event may become a notification.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyMode {
    /// Recorded only.
    #[default]
    Off,
    /// A person may subscribe to it.
    OptIn,
    /// One this build does not know, read from a newer server; refused in
    /// a manifest.
    #[serde(other)]
    Unknown,
}

/// `[[events]]`: what the app reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDeclaration {
    /// Unique among the events.
    pub id: LocalId,
    /// What the event is, in English.
    pub title: String,
    /// The title in other languages.
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    pub titles: Translations,
    /// How serious it is.
    pub severity: Severity,
    /// Whether it may become a notification.
    #[serde(default)]
    pub notify: NotifyMode,
    /// Whether an unresolved event needs attention.
    #[serde(default)]
    pub attention: bool,
}

/// `[search]`: what the app answers in search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchDeclaration {
    /// The kinds of result, such as `bill`.
    pub kinds: Vec<LocalId>,
    /// The shortest query sent, 1 to 16; 2 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_query: Option<u32>,
    /// Most results, 1 to 50; 10 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u32>,
}

impl SearchDeclaration {
    /// The shortest query sent.
    #[must_use]
    pub fn min_query(&self) -> u32 {
        self.min_query.unwrap_or(2)
    }

    /// Most results.
    #[must_use]
    pub fn max_results(&self) -> u32 {
        self.max_results.unwrap_or(10)
    }
}

/// One app's manifest.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::Manifest;
///
/// let manifest = Manifest::from_toml(r#"
///     manifest_version = 1
///     [app]
///     id = "wiki"
///     version = "1.0.0"
///     name = "Wiki"
///     section = "apps"
///     icon = "apps"
///     levels = ["shortcut", "health"]
///     [entry]
///     kind = "link"
///     url = "https://wiki.example.com"
///     [health]
///     path = "/healthz"
/// "#)?;
/// assert_eq!(manifest.app.id.as_str(), "wiki");
/// assert!(Manifest::from_toml("manifest_version = 2").is_err());
/// # Ok::<(), paapeos_core::apps::ManifestError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The manifest format: only `1`.
    pub manifest_version: u32,
    /// Identity and placement.
    pub app: AppInfo,
    /// How the core reaches the app.
    pub entry: Entry,
    /// What it asks for.
    #[serde(default)]
    pub permissions: Permissions,
    /// How its health is checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthCheck>,
    /// What it shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<Widget>,
    /// What a person can ask it to do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionDeclaration>,
    /// What it reports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<EventDeclaration>,
    /// What it answers in search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchDeclaration>,
}

/// The rule a manifest broke.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestRule {
    /// Not TOML or JSON of the right shape: a syntax error, an unknown key,
    /// a missing key or a value of the wrong type. The text is the parser's.
    Syntax(String),
    /// A key this format does not have; the field is its path.
    UnknownKey,
    /// Larger than [`MANIFEST_MAX_BYTES`].
    TooLarge,
    /// A `manifest_version` this build does not read.
    UnsupportedVersion {
        /// The version found.
        found: u32,
    },
    /// A text is empty, blank or too long.
    Length {
        /// Fewest characters.
        min: usize,
        /// Most characters.
        max: usize,
    },
    /// A text holds a control character.
    Control,
    /// A list holds more than allowed.
    TooMany {
        /// Most items.
        max: usize,
    },
    /// A list must not be empty.
    Empty,
    /// The same value is in a list twice, or an id is used twice.
    Duplicate,
    /// A number is out of its range.
    Range {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
    },
    /// Not an `http://` or `https://` address with a host, without a user
    /// name or a password.
    Url,
    /// Not a path that starts with `/`, without `..`, `//`, `?`, `#` or `\`.
    Path,
    /// A value outside the allowed set; the text says which are allowed.
    OneOf(&'static str),
    /// It comes before the value it must follow, which the text is.
    Before(String),
    /// A key that may be left out is missing where it may not; the text says
    /// why.
    Missing(&'static str),
    /// A parameter has a name the forms of paapeOS use for themselves.
    FormName,
    /// The level is declared but what it needs is missing; the text says
    /// what.
    LevelNeeds(&'static str),
    /// The field is set but its level is not in `app.levels`.
    LevelMissing(Level),
    /// The field is not allowed for this entry kind.
    NotForEntry(&'static str),
    /// The field only applies to another parameter type.
    NotForType,
    /// It is not possible here; the text says why.
    NotHere(&'static str),
    /// A `{placeholder}` names no parameter, or braces do not match.
    Placeholder,
    /// The section is not in this installation's catalog.
    UnknownSection,
    /// No adapter of this name in this build.
    UnknownAdapter,
    /// `provides` is not exactly the adapter's capabilities.
    ProvidesMismatch,
    /// The app does not work with this core's version.
    IncompatibleCore {
        /// The core's version.
        core: String,
    },
}

impl fmt::Display for ManifestRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestRule::Syntax(message) => write!(f, "is not valid: {message}"),
            ManifestRule::UnknownKey => f.write_str("is not a key of the manifest"),
            ManifestRule::TooLarge => {
                write!(f, "is larger than {MANIFEST_MAX_BYTES} bytes")
            }
            ManifestRule::UnsupportedVersion { found } => write!(
                f,
                "is {found}, and this paapeOS reads manifest versions {MANIFEST_VERSIONS:?}"
            ),
            ManifestRule::Length { min, max } => {
                write!(
                    f,
                    "must have from {min} to {max} characters, not only blanks"
                )
            }
            ManifestRule::Control => {
                f.write_str("must not contain control or invisible direction characters")
            }
            ManifestRule::TooMany { max } => write!(f, "must have at most {max} items"),
            ManifestRule::Empty => f.write_str("must not be empty"),
            ManifestRule::Duplicate => f.write_str("is repeated"),
            ManifestRule::Range { min, max } => write!(f, "must be from {min} to {max}"),
            ManifestRule::Url => f.write_str(
                "must be an http:// or https:// address with a host and without credentials",
            ),
            ManifestRule::Path => f.write_str(
                "must be a path that starts with / and has no .., //, ?, # or backslash",
            ),
            ManifestRule::OneOf(allowed) => write!(f, "must be one of {allowed}"),
            ManifestRule::Before(first) => write!(f, "must not be before {first}"),
            ManifestRule::Missing(why) => write!(f, "is missing: {why}"),
            ManifestRule::FormName => {
                f.write_str("is a name the forms of paapeOS use for themselves: choose another")
            }
            ManifestRule::LevelNeeds(what) => write!(f, "needs {what}"),
            ManifestRule::LevelMissing(level) => {
                write!(f, "needs \"{}\" in app.levels", level.slug())
            }
            ManifestRule::NotForEntry(kind) => {
                write!(f, "is not allowed for an entry of kind \"{kind}\"")
            }
            ManifestRule::NotForType => f.write_str("does not apply to this parameter type"),
            ManifestRule::NotHere(why) => write!(f, "is not possible here: {why}"),
            ManifestRule::Placeholder => {
                f.write_str("has a {placeholder} that names no parameter, or unmatched braces")
            }
            ManifestRule::UnknownSection => {
                f.write_str("is not a section of this installation that takes apps: it does once it is declared in [[sections]], as do \"updates\" and \"projects\", which the server adds by itself (see GET /api/v1/sections)")
            }
            ManifestRule::UnknownAdapter => {
                f.write_str("is not an adapter of this build (see paaped --adapters)")
            }
            ManifestRule::ProvidesMismatch => {
                f.write_str("must list exactly the capabilities of the entry's adapter")
            }
            ManifestRule::IncompatibleCore { core } => {
                write!(f, "does not accept this paapeOS ({core})")
            }
        }
    }
}

/// Why a manifest was refused: the field (`app.section`,
/// `actions[1].params[0].choices`...) and the rule it broke.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("manifest field {field} {rule}")]
pub struct ManifestError {
    /// The field, as a path into the manifest; `manifest` for the whole.
    pub field: String,
    /// The rule it broke.
    pub rule: ManifestRule,
}

impl ManifestError {
    /// An error about `field`.
    #[must_use]
    pub fn new(field: impl Into<String>, rule: ManifestRule) -> ManifestError {
        ManifestError {
            field: field.into(),
            rule,
        }
    }
}

fn strict_error(error: crate::strict::StrictError) -> ManifestError {
    match error {
        crate::strict::StrictError::Syntax(message) => {
            ManifestError::new("manifest", ManifestRule::Syntax(message))
        }
        crate::strict::StrictError::UnknownKey(path) => {
            ManifestError::new(path, ManifestRule::UnknownKey)
        }
    }
}

fn text_rule(field: &str, text: &str, min: usize, max: usize) -> Result<(), ManifestError> {
    check_text(text, min, max).map_err(|rule| {
        ManifestError::new(
            field,
            match rule {
                SectionRule::Control => ManifestRule::Control,
                _ => ManifestRule::Length { min, max },
            },
        )
    })
}

fn count_rule<T>(field: &str, items: &[T], max: usize) -> Result<(), ManifestError> {
    if items.len() > max {
        Err(ManifestError::new(field, ManifestRule::TooMany { max }))
    } else {
        Ok(())
    }
}

fn unique<T: PartialEq>(field: &str, items: &[T]) -> Result<(), ManifestError> {
    for (index, item) in items.iter().enumerate() {
        if items[..index].contains(item) {
            return Err(ManifestError::new(
                format!("{field}[{index}]"),
                ManifestRule::Duplicate,
            ));
        }
    }
    Ok(())
}

fn range_rule(field: &str, value: i64, min: i64, max: i64) -> Result<(), ManifestError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(ManifestError::new(field, ManifestRule::Range { min, max }))
    }
}

/// Whether `url` is an `http` or `https` address with a host and no
/// credentials, at most 2048 bytes, without control characters or spaces.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::is_web_url;
///
/// assert!(is_web_url("https://wiki.example.com/start"));
/// assert!(!is_web_url("javascript:alert(1)"));
/// assert!(!is_web_url("https://user:secret@example.com/"));
/// assert!(!is_web_url("https:///nohost"));
/// ```
#[must_use]
pub fn is_web_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    url.len() <= 2048
        && !authority.is_empty()
        && !authority.contains('@')
        && !authority.starts_with(':')
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}

/// Whether `path` starts with `/`, has at most 200 bytes and no `..`, `//`,
/// `?`, `#`, `\`, space or control character.
fn is_plain_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 200
        && !path.contains("..")
        && !path.contains("//")
        && !path
            .chars()
            .any(|c| matches!(c, '?' | '#' | '\\') || c.is_control() || c.is_whitespace())
}

/// Checks that every `{name}` in `text` names one of `params` whose value is
/// words to a person, and braces match.
fn placeholders(field: &str, text: &str, params: &[Param]) -> Result<(), ManifestError> {
    let mut rest = text;
    loop {
        let open = rest.find('{');
        let close = rest.find('}');
        match (open, close) {
            (None, None) => return Ok(()),
            (Some(start), Some(end)) if start < end => {
                let name = &rest[start + 1..end];
                let named = params.iter().find(|p| p.name.as_str() == name);
                let Some(named) = named.filter(|_| !name.contains('{')) else {
                    return Err(ManifestError::new(field, ManifestRule::Placeholder));
                };
                if named.is_handle() {
                    return Err(ManifestError::new(
                        field,
                        ManifestRule::NotHere(
                            "a {placeholder} names a parameter whose value is an id of the app's and not words",
                        ),
                    ));
                }
                rest = &rest[end + 1..];
            }
            _ => return Err(ManifestError::new(field, ManifestRule::Placeholder)),
        }
    }
}

/// Whether `verb` is dotted lowercase words (`bill.mark_paid`), at most 64
/// bytes.
fn is_verb(verb: &str) -> bool {
    verb.len() <= 64
        && verb.split('.').all(|word| {
            let bytes = word.as_bytes();
            !bytes.is_empty()
                && bytes[0].is_ascii_lowercase()
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
        })
}

/// What [`Manifest::check_against`] compares a manifest with.
#[derive(Debug, Clone, Copy)]
pub struct Installation<'a> {
    /// The core's version.
    pub core: &'a Version,
    /// The sections of this installation.
    pub sections: &'a SectionCatalog,
    /// The adapters of this build.
    pub adapters: &'a [AdapterInfo],
}

impl Manifest {
    /// Parses and validates a manifest file.
    ///
    /// # Errors
    ///
    /// A [`ManifestError`]: [`ManifestRule::TooLarge`],
    /// [`ManifestRule::UnknownKey`] at the path of a key the format does not
    /// have, [`ManifestRule::Syntax`] (with the parser's message, which names
    /// a missing key or a wrong type), or the first rule of
    /// [`validate`](Manifest::validate) broken.
    pub fn from_toml(text: &str) -> Result<Manifest, ManifestError> {
        Manifest::size(text.len())?;
        let manifest: Manifest = crate::strict::toml_text(text).map_err(strict_error)?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Parses and validates a manifest as an app serves it, in JSON.
    ///
    /// # Errors
    ///
    /// As [`from_toml`](Manifest::from_toml).
    pub fn from_json(bytes: &[u8]) -> Result<Manifest, ManifestError> {
        Manifest::size(bytes.len())?;
        let manifest: Manifest = crate::strict::json(bytes).map_err(strict_error)?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn size(bytes: usize) -> Result<(), ManifestError> {
        if bytes > MANIFEST_MAX_BYTES {
            Err(ManifestError::new("manifest", ManifestRule::TooLarge))
        } else {
            Ok(())
        }
    }

    /// Whether the app offers `level`.
    #[must_use]
    pub fn offers(&self, level: Level) -> bool {
        self.app.levels.contains(&level)
    }

    /// The widget with this id.
    #[must_use]
    pub fn widget(&self, id: &str) -> Option<&Widget> {
        self.widgets.iter().find(|widget| widget.id.as_str() == id)
    }

    /// The action with this id.
    #[must_use]
    pub fn action(&self, id: &str) -> Option<&ActionDeclaration> {
        self.actions.iter().find(|action| action.id.as_str() == id)
    }

    /// The event with this id.
    #[must_use]
    pub fn event(&self, id: &str) -> Option<&EventDeclaration> {
        self.events.iter().find(|event| event.id.as_str() == id)
    }

    /// Checks every rule that does not depend on the installation, in the
    /// order of the manifest, and stops at the first one broken.
    ///
    /// # Errors
    ///
    /// The first [`ManifestError`] found.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if !MANIFEST_VERSIONS.contains(&self.manifest_version) {
            return Err(ManifestError::new(
                "manifest_version",
                ManifestRule::UnsupportedVersion {
                    found: self.manifest_version,
                },
            ));
        }
        self.validate_known()?;
        self.validate_app()?;
        self.validate_entry()?;
        self.validate_permissions()?;
        self.validate_health()?;
        self.validate_widgets()?;
        self.validate_actions()?;
        self.validate_events()?;
        self.validate_search()?;
        self.validate_levels()
    }

    /// Refuses a value this build reads only to stay compatible with a
    /// newer server: an unknown level, entry kind, placement, block,
    /// parameter type, severity or notification mode.
    fn validate_known(&self) -> Result<(), ManifestError> {
        let unknown = |field: String| {
            Err(ManifestError::new(
                field,
                ManifestRule::OneOf("a value this paapeOS knows"),
            ))
        };
        if let Some(index) = self.app.levels.iter().position(|l| *l == Level::Unknown) {
            return unknown(format!("app.levels[{index}]"));
        }
        if self.entry == Entry::Unknown {
            return unknown("entry.kind".into());
        }
        for (index, widget) in self.widgets.iter().enumerate() {
            if widget.placement == Placement::Unknown {
                return unknown(format!("widgets[{index}].placement"));
            }
            if let Some(block) = widget.blocks.iter().position(|b| *b == BlockKind::Unknown) {
                return unknown(format!("widgets[{index}].blocks[{block}]"));
            }
        }
        for (index, action) in self.actions.iter().enumerate() {
            for (at, param) in action.params.iter().enumerate() {
                let field = |name: &str| format!("actions[{index}].params[{at}].{name}");
                if matches!(param.kind, ParamKind::Unknown | ParamKind::Object) {
                    return unknown(field("type"));
                }
                if param.options == Some(OptionsFrom::Unknown) {
                    return unknown(field("options"));
                }
                if let Some(kind) = param.kinds.iter().position(|k| *k == FileKind::Unknown) {
                    return unknown(field(&format!("kinds[{kind}]")));
                }
            }
        }
        for (index, event) in self.events.iter().enumerate() {
            if event.severity == Severity::Unknown {
                return unknown(format!("events[{index}].severity"));
            }
            if event.notify == NotifyMode::Unknown {
                return unknown(format!("events[{index}].notify"));
            }
        }
        Ok(())
    }

    fn validate_app(&self) -> Result<(), ManifestError> {
        let app = &self.app;
        text_rule("app.name", &app.name, 1, 120)?;
        app.names.check("app.names", 1, 120)?;
        if let Some(summary) = &app.summary {
            text_rule("app.summary", summary, 1, 200)?;
        }
        app.summaries.check("app.summaries", 1, 200)?;
        if app.levels.is_empty() {
            return Err(ManifestError::new("app.levels", ManifestRule::Empty));
        }
        unique("app.levels", &app.levels)?;
        if let Some(homepage) = &app.homepage {
            if !is_web_url(homepage) {
                return Err(ManifestError::new("app.homepage", ManifestRule::Url));
            }
        }
        if let Some(license) = &app.license {
            text_rule("app.license", license, 1, 64)?;
            if !license
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " .+-()".contains(c))
            {
                return Err(ManifestError::new(
                    "app.license",
                    ManifestRule::OneOf(
                        "an SPDX expression: letters, digits, spaces and . + - ( )",
                    ),
                ));
            }
        }
        count_rule("app.authors", &app.authors, AUTHORS_MAX)?;
        for (index, author) in app.authors.iter().enumerate() {
            text_rule(&format!("app.authors[{index}]"), author, 1, 120)?;
        }
        Ok(())
    }

    fn validate_entry(&self) -> Result<(), ManifestError> {
        match &self.entry {
            // Refused by `validate_known` already.
            Entry::Unknown => {}
            Entry::Native { adapter } => {
                text_rule("entry.adapter", adapter, 1, 64)?;
                let kind = "native";
                if !self.widgets.is_empty() {
                    return Err(ManifestError::new(
                        "widgets",
                        ManifestRule::NotForEntry(kind),
                    ));
                }
                if !self.actions.is_empty() {
                    return Err(ManifestError::new(
                        "actions",
                        ManifestRule::NotForEntry(kind),
                    ));
                }
                if !self.events.is_empty() {
                    return Err(ManifestError::new(
                        "events",
                        ManifestRule::NotForEntry(kind),
                    ));
                }
                if self.search.is_some() {
                    return Err(ManifestError::new(
                        "search",
                        ManifestRule::NotForEntry(kind),
                    ));
                }
                if self.health.is_some() {
                    return Err(ManifestError::new(
                        "health",
                        ManifestRule::NotForEntry(kind),
                    ));
                }
                for (index, level) in self.app.levels.iter().enumerate() {
                    if *level != Level::Shortcut {
                        return Err(ManifestError::new(
                            format!("app.levels[{index}]"),
                            ManifestRule::NotForEntry(kind),
                        ));
                    }
                }
            }
            Entry::Http { protocol } => {
                if protocol != PROTOCOL {
                    return Err(ManifestError::new(
                        "entry.protocol",
                        ManifestRule::OneOf("\"paapeos-app/1\""),
                    ));
                }
            }
            Entry::Link { url } => {
                if !is_web_url(url) {
                    return Err(ManifestError::new("entry.url", ManifestRule::Url));
                }
                let kind = "link";
                for (field, present) in [
                    ("widgets", !self.widgets.is_empty()),
                    ("actions", !self.actions.is_empty()),
                    ("events", !self.events.is_empty()),
                    ("search", self.search.is_some()),
                ] {
                    if present {
                        return Err(ManifestError::new(field, ManifestRule::NotForEntry(kind)));
                    }
                }
                for (index, level) in self.app.levels.iter().enumerate() {
                    if !matches!(level, Level::Shortcut | Level::Health) {
                        return Err(ManifestError::new(
                            format!("app.levels[{index}]"),
                            ManifestRule::NotForEntry(kind),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_permissions(&self) -> Result<(), ManifestError> {
        let permissions = &self.permissions;
        count_rule(
            "permissions.provides",
            &permissions.provides,
            CAPABILITIES_MAX,
        )?;
        count_rule("permissions.reads", &permissions.reads, CAPABILITIES_MAX)?;
        unique("permissions.provides", &permissions.provides)?;
        unique("permissions.reads", &permissions.reads)?;
        for (field, list) in [
            ("permissions.provides", &permissions.provides),
            ("permissions.reads", &permissions.reads),
        ] {
            if let Some(index) = list.iter().position(|c| *c == Capability::Unknown) {
                return Err(ManifestError::new(
                    format!("{field}[{index}]"),
                    ManifestRule::OneOf("a capability of this build (see GET /api/v1/adapters)"),
                ));
            }
        }
        if let Some(index) = permissions.reads.iter().position(|c| !c.grantable()) {
            return Err(ManifestError::new(
                format!("permissions.reads[{index}]"),
                ManifestRule::OneOf("a capability an app may read; a person's photos are theirs"),
            ));
        }
        let kind = self.entry.kind();
        if !matches!(self.entry, Entry::Native { .. }) && !permissions.provides.is_empty() {
            return Err(ManifestError::new(
                "permissions.provides",
                ManifestRule::NotForEntry(kind),
            ));
        }
        if !matches!(self.entry, Entry::Http { .. }) {
            if !permissions.reads.is_empty() {
                return Err(ManifestError::new(
                    "permissions.reads",
                    ManifestRule::NotForEntry(kind),
                ));
            }
            if permissions.notify {
                return Err(ManifestError::new(
                    "permissions.notify",
                    ManifestRule::NotForEntry(kind),
                ));
            }
        }
        Ok(())
    }

    fn validate_health(&self) -> Result<(), ManifestError> {
        let Some(health) = &self.health else {
            return Ok(());
        };
        if let Some(path) = &health.path {
            if !is_plain_path(path) {
                return Err(ManifestError::new("health.path", ManifestRule::Path));
            }
        }
        count_rule("health.expect_status", &health.expect_status, 16)?;
        unique("health.expect_status", &health.expect_status)?;
        for (index, status) in health.expect_status.iter().enumerate() {
            range_rule(
                &format!("health.expect_status[{index}]"),
                i64::from(*status),
                100,
                599,
            )?;
        }
        if let Some(interval) = health.interval_seconds {
            range_rule("health.interval_seconds", i64::from(interval), 15, 3600)?;
        }
        if let Some(timeout) = health.timeout_seconds {
            range_rule("health.timeout_seconds", i64::from(timeout), 1, 30)?;
        }
        Ok(())
    }

    fn validate_widgets(&self) -> Result<(), ManifestError> {
        count_rule("widgets", &self.widgets, WIDGETS_MAX)?;
        let ids: Vec<&LocalId> = self.widgets.iter().map(|w| &w.id).collect();
        unique("widgets.id", &ids)?;
        for (index, widget) in self.widgets.iter().enumerate() {
            let at = |field: &str| format!("widgets[{index}].{field}");
            text_rule(&at("title"), &widget.title, 1, 120)?;
            widget.titles.check(&at("titles"), 1, 120)?;
            if widget.blocks.is_empty() {
                return Err(ManifestError::new(at("blocks"), ManifestRule::Empty));
            }
            unique(&at("blocks"), &widget.blocks)?;
            if widget.placement == Placement::Overview
                && (widget.blocks.len() != 1
                    || !matches!(widget.blocks[0], BlockKind::Cards | BlockKind::Notice))
            {
                return Err(ManifestError::new(
                    at("blocks"),
                    ManifestRule::OneOf("[\"cards\"] or [\"notice\"] for the overview"),
                ));
            }
            if let Some(refresh) = widget.refresh_seconds {
                range_rule(&at("refresh_seconds"), i64::from(refresh), 10, 86_400)?;
            }
            let level = match widget.placement {
                Placement::Overview => Level::Overview,
                Placement::Section | Placement::Screen | Placement::Unknown => Level::Screen,
            };
            if !self.offers(level) {
                return Err(ManifestError::new(
                    at("placement"),
                    ManifestRule::LevelMissing(level),
                ));
            }
        }
        self.validate_places()
    }

    /// The places are screens of the app's own, each once.
    fn validate_places(&self) -> Result<(), ManifestError> {
        let places = &self.app.places;
        count_rule("app.places", places, PLACES_MAX)?;
        unique("app.places", places)?;
        match places
            .iter()
            .position(|id| self.place(id.as_str()).is_none())
        {
            Some(index) => Err(ManifestError::new(
                format!("app.places[{index}]"),
                ManifestRule::OneOf("the ids of the widgets with placement = \"screen\""),
            )),
            None => Ok(()),
        }
    }

    fn validate_actions(&self) -> Result<(), ManifestError> {
        count_rule("actions", &self.actions, ACTIONS_MAX)?;
        let ids: Vec<&LocalId> = self.actions.iter().map(|a| &a.id).collect();
        unique("actions.id", &ids)?;
        if !self.actions.is_empty() && !self.offers(Level::Actions) {
            return Err(ManifestError::new(
                "actions",
                ManifestRule::LevelMissing(Level::Actions),
            ));
        }
        for (index, action) in self.actions.iter().enumerate() {
            let at = |field: &str| format!("actions[{index}].{field}");
            text_rule(&at("label"), &action.label, 1, 60)?;
            action.labels.check(&at("labels"), 1, 60)?;
            if !action.for_members() && action.role != "operator" {
                return Err(ManifestError::new(
                    at("role"),
                    ManifestRule::OneOf("\"member\" or \"operator\""),
                ));
            }
            if action.for_members() && action.audience != Audience::Member {
                return Err(ManifestError::new(
                    at("audience"),
                    ManifestRule::OneOf("\"member\": the role of the action is for all users"),
                ));
            }
            if action.personal && !action.for_members() {
                return Err(ManifestError::new(
                    at("personal"),
                    ManifestRule::LevelNeeds("role = \"member\""),
                ));
            }
            self.validate_question(&at, action)?;
            action.confirms.check(&at("confirms"), 1, 200)?;
            if !is_verb(&action.audit.verb) {
                return Err(ManifestError::new(
                    at("audit.verb"),
                    ManifestRule::OneOf("dotted lowercase words, such as bill.mark_paid"),
                ));
            }
            if let Some(target) = &action.audit.target {
                text_rule(&at("audit.target"), target, 1, 200)?;
            }
            count_rule(&at("params"), &action.params, PARAMS_MAX)?;
            let names: Vec<&LocalId> = action.params.iter().map(|p| &p.name).collect();
            unique(&at("params.name"), &names)?;
            for (param_index, param) in action.params.iter().enumerate() {
                if FORM_NAMES.contains(&param.name.as_str()) {
                    return Err(ManifestError::new(
                        at(&format!("params[{param_index}].name")),
                        ManifestRule::FormName,
                    ));
                }
                validate_param(&at(&format!("params[{param_index}]")), param)?;
                if let Some(when) = &param.when {
                    let at = at(&format!("params[{param_index}].when"));
                    validate_when(&at, when, &action.params[..param_index])?;
                }
            }
            let mut files = (0..action.params.len()).filter(|i| action.params[*i].kind.is_file());
            let refused = match (files.next(), files.next()) {
                (Some(_), Some(second)) => Some((second, "an action receives one file at most")),
                (Some(first), None) if action.danger => {
                    Some((first, "an action with danger = true receives no file"))
                }
                _ => None,
            };
            if let Some((param, why)) = refused {
                return Err(ManifestError::new(
                    at(&format!("params[{param}].type")),
                    ManifestRule::NotHere(why),
                ));
            }
            placeholders(&at("confirm"), &action.confirm, &action.params)?;
            for (code, text) in [("es", &action.confirms.es), ("pt", &action.confirms.pt)] {
                if let Some(text) = text {
                    placeholders(&at(&format!("confirms.{code}")), text, &action.params)?;
                }
            }
            if let Some(target) = &action.audit.target {
                placeholders(&at("audit.target"), target, &action.params)?;
            }
        }
        Ok(())
    }

    /// An action asks a question, or names the action that takes it back; a
    /// dangerous one always asks.
    fn validate_question(
        &self,
        at: &impl Fn(&str) -> String,
        action: &ActionDeclaration,
    ) -> Result<(), ManifestError> {
        if let Some(undo) = &action.undo {
            let other = self
                .action(undo.as_str())
                .filter(|other| other.id != action.id);
            let Some(other) = other else {
                return Err(ManifestError::new(
                    at("undo"),
                    ManifestRule::OneOf("the ids of the manifest's other [[actions]]"),
                ));
            };
            if action.for_members() && !other.for_members() {
                return Err(ManifestError::new(
                    at("undo"),
                    ManifestRule::OneOf(
                        "the ids of the actions with role = \"member\": who ran it must be able to take it back",
                    ),
                ));
            }
        }
        if action.confirm.is_empty() {
            let why = if action.danger {
                "an action with danger = true always asks first"
            } else if action.undo.is_none() {
                "write the question a person answers first, or name in undo the action that takes it back"
            } else if action.confirms.is_empty() {
                return Ok(());
            } else {
                "confirms translates it"
            };
            return Err(ManifestError::new(
                at("confirm"),
                ManifestRule::Missing(why),
            ));
        }
        text_rule(&at("confirm"), &action.confirm, 1, 200)
    }

    fn validate_events(&self) -> Result<(), ManifestError> {
        count_rule("events", &self.events, EVENTS_MAX)?;
        let ids: Vec<&LocalId> = self.events.iter().map(|e| &e.id).collect();
        unique("events.id", &ids)?;
        if !self.events.is_empty() && !self.offers(Level::Notifications) {
            return Err(ManifestError::new(
                "events",
                ManifestRule::LevelMissing(Level::Notifications),
            ));
        }
        for (index, event) in self.events.iter().enumerate() {
            let at = |field: &str| format!("events[{index}].{field}");
            text_rule(&at("title"), &event.title, 1, 120)?;
            event.titles.check(&at("titles"), 1, 120)?;
            if event.notify == NotifyMode::OptIn && !self.permissions.notify {
                return Err(ManifestError::new(
                    at("notify"),
                    ManifestRule::LevelNeeds("permissions.notify = true"),
                ));
            }
        }
        Ok(())
    }

    fn validate_search(&self) -> Result<(), ManifestError> {
        let Some(search) = &self.search else {
            return Ok(());
        };
        if !self.offers(Level::Search) {
            return Err(ManifestError::new(
                "search",
                ManifestRule::LevelMissing(Level::Search),
            ));
        }
        if search.kinds.is_empty() {
            return Err(ManifestError::new("search.kinds", ManifestRule::Empty));
        }
        count_rule("search.kinds", &search.kinds, 8)?;
        unique("search.kinds", &search.kinds)?;
        if let Some(min) = search.min_query {
            range_rule("search.min_query", i64::from(min), 1, 16)?;
        }
        if let Some(max) = search.max_results {
            range_rule("search.max_results", i64::from(max), 1, 50)?;
        }
        Ok(())
    }

    fn validate_levels(&self) -> Result<(), ManifestError> {
        for (index, level) in self.app.levels.iter().enumerate() {
            let field = format!("app.levels[{index}]");
            let missing = match level {
                Level::Shortcut => None,
                Level::Health => self.health.is_none().then_some("a [health] table"),
                Level::Overview => (!self
                    .widgets
                    .iter()
                    .any(|w| w.placement == Placement::Overview))
                .then_some("a widget with placement = \"overview\""),
                Level::Screen => (!self
                    .widgets
                    .iter()
                    .any(|w| w.placement != Placement::Overview))
                .then_some("a widget with placement = \"section\" or \"screen\""),
                Level::Actions => self.actions.is_empty().then_some("an [[actions]] entry"),
                Level::Notifications => self.events.is_empty().then_some("an [[events]] entry"),
                Level::Search => self.search.is_none().then_some("a [search] table"),
                Level::Unknown => None,
            };
            if let Some(what) = missing {
                return Err(ManifestError::new(field, ManifestRule::LevelNeeds(what)));
            }
        }
        if self.health.is_some() && !self.offers(Level::Health) {
            return Err(ManifestError::new(
                "health",
                ManifestRule::LevelMissing(Level::Health),
            ));
        }
        Ok(())
    }

    /// Checks the rules that depend on the installation: the core's
    /// version meets `app.paapeos`, `app.section` is in the catalog, and a
    /// `native` entry names an adapter of this build whose capabilities are
    /// exactly `permissions.provides`.
    ///
    /// # Errors
    ///
    /// The first [`ManifestError`] found.
    pub fn check_against(&self, installation: Installation<'_>) -> Result<(), ManifestError> {
        if let Some(requirement) = &self.app.paapeos {
            if !requirement.matches(installation.core) {
                return Err(ManifestError::new(
                    "app.paapeos",
                    ManifestRule::IncompatibleCore {
                        core: installation.core.to_string(),
                    },
                ));
            }
        }
        if installation
            .sections
            .get(self.app.section.as_str())
            .is_none()
        {
            return Err(ManifestError::new(
                "app.section",
                ManifestRule::UnknownSection,
            ));
        }
        if let Entry::Native { adapter } = &self.entry {
            let Some(info) = installation
                .adapters
                .iter()
                .find(|info| &info.name == adapter)
            else {
                return Err(ManifestError::new(
                    "entry.adapter",
                    ManifestRule::UnknownAdapter,
                ));
            };
            let provides = &self.permissions.provides;
            let same = provides.len() == info.capabilities.len()
                && provides.iter().all(|c| info.capabilities.contains(c));
            if !same {
                return Err(ManifestError::new(
                    "permissions.provides",
                    ManifestRule::ProvidesMismatch,
                ));
            }
        }
        Ok(())
    }
}

fn validate_param(at: &str, param: &Param) -> Result<(), ManifestError> {
    let field = |name: &str| format!("{at}.{name}");
    if let Some(label) = &param.label {
        text_rule(&field("label"), label, 1, 60)?;
    }
    param.labels.check(&field("labels"), 1, 60)?;
    let string = param.kind == ParamKind::String;
    let integer = param.kind == ParamKind::Integer;
    let choice = param.kind == ParamKind::Choice;
    let many = param.kind == ParamKind::Many;
    if param.max_length.is_some() && !string {
        return Err(ManifestError::new(
            field("max_length"),
            ManifestRule::NotForType,
        ));
    }
    if (param.minimum.is_some() || param.maximum.is_some()) && !integer {
        let name = if param.minimum.is_some() {
            "minimum"
        } else {
            "maximum"
        };
        return Err(ManifestError::new(field(name), ManifestRule::NotForType));
    }
    if !param.choices.is_empty() && !choice && !many {
        return Err(ManifestError::new(
            field("choices"),
            ManifestRule::NotForType,
        ));
    }
    if let Some(max) = param.max_length {
        range_rule(&field("max_length"), i64::from(max), 1, 1024)?;
    }
    if let (Some(min), Some(max)) = (param.minimum, param.maximum) {
        if min > max {
            return Err(ManifestError::new(
                field("maximum"),
                ManifestRule::Range { min, max: i64::MAX },
            ));
        }
    }
    let (exact, date) = (param.kind.is_exact(), param.kind == ParamKind::Date);
    let decimal = param.kind == ParamKind::Decimal;
    for (name, given, applies) in [
        ("options", param.options.is_some(), choice),
        ("from", param.from.is_some(), exact || date),
        ("to", param.to.is_some(), exact || date),
        ("places", param.places.is_some(), exact),
        ("step", param.step.is_some(), decimal),
        ("unit", param.unit.is_some(), decimal),
        (
            "currency",
            param.currency.is_some(),
            param.kind == ParamKind::Amount,
        ),
        (
            "kinds",
            !param.kinds.is_empty(),
            param.kind == ParamKind::File,
        ),
        (
            "max_megabytes",
            param.max_megabytes.is_some(),
            param.kind.is_file(),
        ),
    ] {
        if given && !applies {
            return Err(ManifestError::new(field(name), ManifestRule::NotForType));
        }
    }
    if exact || date {
        validate_exact(&field, param)?;
    }
    if param.kind == ParamKind::File {
        if param.kinds.is_empty() {
            return Err(ManifestError::new(field("kinds"), ManifestRule::Empty));
        }
        unique(&field("kinds"), &param.kinds)?;
    }
    if let Some(max) = param.max_megabytes {
        let most = i64::from(FILE_MEGABYTES_MAX);
        range_rule(&field("max_megabytes"), i64::from(max), 1, most)?;
    }
    if param.options.is_some() {
        if !param.choices.is_empty() {
            return Err(ManifestError::new(
                field("choices"),
                ManifestRule::NotHere("options says that the app offers the values"),
            ));
        }
    } else if choice || many {
        if param.choices.is_empty() {
            return Err(ManifestError::new(field("choices"), ManifestRule::Empty));
        }
        count_rule(&field("choices"), &param.choices, CHOICES_MAX)?;
        unique(&field("choices"), &param.choices)?;
    }
    Ok(())
}

/// `when` of a parameter, among the parameters declared `before` it: it names
/// a `choice` with `choices` and without a `when`, and some of its choices.
fn validate_when(at: &str, when: &ParamWhen, before: &[Param]) -> Result<(), ManifestError> {
    let field = |name: &str| format!("{at}.{name}");
    let other = before
        .iter()
        .find(|other| other.name == when.param)
        .filter(|other| other.kind == ParamKind::Choice && !other.choices.is_empty());
    let Some(other) = other else {
        return Err(ManifestError::new(
            field("param"),
            ManifestRule::OneOf(
                "the parameters of type choice with choices that the action declares before this one",
            ),
        ));
    };
    if other.when.is_some() {
        return Err(ManifestError::new(
            field("param"),
            ManifestRule::NotHere("the parameter it names has a when of its own"),
        ));
    }
    if when.is.is_empty() {
        return Err(ManifestError::new(field("is"), ManifestRule::Empty));
    }
    unique(&field("is"), &when.is)?;
    match when.is.iter().position(|one| !other.choices.contains(one)) {
        Some(index) => Err(ManifestError::new(
            format!("{}[{index}]", field("is")),
            ManifestRule::OneOf("the choices of the parameter it names"),
        )),
        None => Ok(()),
    }
}

/// The keys of a `date`, a `decimal` and an `amount`.
fn validate_exact(field: &impl Fn(&str) -> String, param: &Param) -> Result<(), ManifestError> {
    let refused = |name: &str, rule| Err(ManifestError::new(field(name), rule));
    if let Some(places) = param.places {
        let most = i64::from(exact::PLACES_MAX);
        range_rule(&field("places"), i64::from(places), 0, most)?;
    }
    let after = |from: &str| {
        // Said by the field that comes second, as for `maximum`.
        ManifestError::new(field("to"), ManifestRule::Before(from.to_string()))
    };
    if param.kind == ParamKind::Date {
        let mut bounds = [None, None];
        for (at, (name, text)) in [("from", &param.from), ("to", &param.to)]
            .into_iter()
            .enumerate()
        {
            let Some(text) = text else { continue };
            bounds[at] = exact::date(text);
            if bounds[at].is_none() {
                return refused(
                    name,
                    ManifestRule::OneOf("the days that exist, as 2027-01-31"),
                );
            }
        }
        if let [Some(from), Some(to)] = bounds {
            if from > to {
                return Err(after(&from.to_string()));
            }
        }
        return Ok(());
    }
    let mut read = [None, None, None];
    for (at, (name, text)) in [
        ("from", &param.from),
        ("to", &param.to),
        ("step", &param.step),
    ]
    .into_iter()
    .enumerate()
    {
        let Some(text) = text else { continue };
        read[at] = exact::Decimal::read(text, param.places());
        if read[at].is_none() {
            return refused(
                name,
                ManifestRule::OneOf(
                    "the numbers written as text with a dot, such as \"0.5\", with at most 12 digits before it and as many after it as places says",
                ),
            );
        }
    }
    let [from, to, step] = read;
    if let (Some(from), Some(to)) = (&from, &to) {
        if from > to {
            return Err(after(from.as_str()));
        }
    }
    if step.is_some_and(|step| !step.is_positive()) {
        return refused("step", ManifestRule::OneOf("the numbers above zero"));
    }
    if let Some(unit) = &param.unit {
        text_rule(&field("unit"), unit, 1, 16)?;
    }
    if param.kind == ParamKind::Amount {
        const CODES: &str = "the codes of a currency, three capital letters, such as \"EUR\"";
        match &param.currency {
            None => return refused("currency", ManifestRule::Missing("an amount has one")),
            Some(code) if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) => {
                return refused("currency", ManifestRule::OneOf(CODES));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
