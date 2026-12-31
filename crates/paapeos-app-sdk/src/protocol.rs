//! The app protocol's types: what the core sends and what an app answers.
//! The core reads every answer as untrusted data; these types write what it
//! reads (see `docs/reference/app-manifest.md`).

use paapeos_core::apps::exact::{self, Date, Decimal};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::Block;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The protocol this crate speaks.
pub const PROTOCOL: &str = paapeos_core::apps::PROTOCOL;

/// The core's version, on every call.
pub const HEADER_VERSION: &str = "x-paapeos-version";
/// A unique id of the call. Every press of a button is a call of its own.
pub const HEADER_REQUEST: &str = "x-paapeos-request";
/// The person a call is made for, for the app's own records.
pub const HEADER_ACTOR: &str = "x-paapeos-actor";
/// That person's role.
pub const HEADER_ROLE: &str = "x-paapeos-role";
/// An opaque key of the person a call is made for, for this app.
pub const HEADER_PERSON: &str = "x-paapeos-person";

/// The paths of the protocol, relative to the app's address.
pub mod paths {
    /// The manifest, as JSON; served without the secret.
    pub const MANIFEST: &str = "/.well-known/paapeos/manifest";
    /// A screen; `{screen}` is a widget's `screen`.
    pub const SCREEN: &str = "/paapeos/v1/screens/{screen}";
    /// An action; `{id}` is an action's `id`.
    pub const ACTION: &str = "/paapeos/v1/actions/{id}";
    /// A file a person sends for a parameter of an action, as the body.
    pub const FILE: &str = "/paapeos/v1/files/{action}/{param}";
    /// A picture the app shows; `{id}` is what a card calls it.
    pub const PICTURE: &str = "/paapeos/v1/pictures/{id}";
    /// The events after a cursor (`?after=`).
    pub const EVENTS: &str = "/paapeos/v1/events";
    /// Search (`?q=&limit=`).
    pub const SEARCH: &str = "/paapeos/v1/search";
}

/// Who a call is made for, as the core told the app. For the app's own
/// records only: the core already decided what is allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    /// The reader's language.
    pub lang: Lang,
    /// The name the caller signs in with, when it has one: of a person
    /// (`ana`) or of a program of theirs (`ana/phone`). For the app's records
    /// only; it is not a person, and nothing is kept under it.
    pub actor: Option<String>,
    /// The person the call is made for, as an opaque key that is this app's
    /// alone: the same on every device of theirs, and another once they are
    /// removed and added again. Keep a person's data by it, and show nothing
    /// personal when it is `None`.
    pub person: Option<String>,
    /// Their role: `viewer`, `member` or `operator`.
    pub role: Option<String>,
    /// The call's id.
    pub request: Option<String>,
    /// The core's version.
    pub core_version: Option<String>,
}

impl Default for Caller {
    fn default() -> Caller {
        Caller {
            lang: Lang::En,
            actor: None,
            person: None,
            role: None,
            request: None,
            core_version: None,
        }
    }
}

impl Caller {
    /// Reads a caller from the headers of a call, given as a lookup by
    /// lower-case name. A language other than `es` or `pt` is English.
    pub fn from_headers<'a>(header: impl Fn(&str) -> Option<&'a str>) -> Caller {
        let text = |name: &str| header(name).map(|value| value.chars().take(256).collect());
        Caller {
            lang: header("accept-language")
                .and_then(|value| value.split([',', ';', '-']).next())
                .and_then(|code| Lang::parse(code.trim()))
                .unwrap_or(Lang::En),
            actor: text(HEADER_ACTOR),
            person: text(HEADER_PERSON),
            role: text(HEADER_ROLE),
            request: text(HEADER_REQUEST),
            core_version: text(HEADER_VERSION),
        }
    }
}

/// The answer to `GET /paapeos/v1/screens/{screen}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenAnswer {
    /// The screen's own title, in place of the widget's manifest title; the
    /// core cleans it and keeps at most 120 characters. Older servers ignore
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The blocks, top to bottom. The core keeps only the types the widget
    /// declares, and drops anything that is neither data nor a
    /// [`button`](crate::button()) the reader may press.
    pub blocks: Vec<Block>,
}

impl ScreenAnswer {
    /// A screen of `blocks`.
    #[must_use]
    pub fn new(blocks: Vec<Block>) -> ScreenAnswer {
        ScreenAnswer {
            title: None,
            blocks,
        }
    }

    /// The same screen, with a title of its own in place of the widget's
    /// manifest title.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> ScreenAnswer {
        self.title = Some(title.into());
        self
    }
}

/// The body of `POST /paapeos/v1/actions/{id}`: already checked against
/// the action's declaration and audited by the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRequest {
    /// The request's id. Carry out one id at most once. Two presses of one
    /// button have two ids: what must happen once carries a token of its own
    /// in the parameters.
    pub request_id: String,
    /// The parameters, by name.
    #[serde(default)]
    pub params: Map<String, Value>,
}

impl ActionRequest {
    /// A text parameter.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<&str> {
        self.params.get(name).and_then(Value::as_str)
    }

    /// A whole-number parameter.
    #[must_use]
    pub fn integer(&self, name: &str) -> Option<i64> {
        self.params.get(name).and_then(Value::as_i64)
    }

    /// A yes-or-no parameter.
    #[must_use]
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.params.get(name).and_then(Value::as_bool)
    }

    /// A `date` parameter: a day of the calendar, without an hour or a zone.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_app_sdk::{serde_json, ActionRequest};
    ///
    /// let request: ActionRequest = serde_json::from_str(
    ///     r#"{"request_id": "r", "params": {"read_by": "2027-01-31", "price": "12.50"}}"#,
    /// )?;
    /// assert_eq!(request.date("read_by").unwrap().to_string(), "2027-01-31");
    /// assert_eq!(request.decimal("price").unwrap().as_str(), "12.50");
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    #[must_use]
    pub fn date(&self, name: &str) -> Option<Date> {
        self.text(name).and_then(exact::date)
    }

    /// A `decimal` or an `amount` parameter, exact. The core checked it
    /// against its declaration.
    #[must_use]
    pub fn decimal(&self, name: &str) -> Option<Decimal> {
        self.text(name)
            .and_then(|text| Decimal::read(text, exact::PLACES_MAX))
    }

    /// The app's own name for what it was sent for a `photo` or a `file`
    /// parameter. Its form was checked and nothing else: that it is there,
    /// and the caller's, is for the app to say.
    #[must_use]
    pub fn file(&self, name: &str) -> Option<&str> {
        self.text(name)
    }
}

/// How an action ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It was carried out.
    Succeeded,
    /// It was not; the message says why.
    Failed,
}

/// The answer to an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAnswer {
    /// How it ended.
    pub outcome: Outcome,
    /// A sentence for people; the core keeps 500 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The declared parameter a failure is about: in a form, the message
    /// stands under its field. One that is not declared is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
}

impl ActionAnswer {
    /// Carried out, with a sentence.
    #[must_use]
    pub fn succeeded(message: impl Into<String>) -> ActionAnswer {
        ActionAnswer {
            outcome: Outcome::Succeeded,
            message: Some(message.into()),
            param: None,
        }
    }

    /// Not carried out, and why.
    #[must_use]
    pub fn failed(message: impl Into<String>) -> ActionAnswer {
        ActionAnswer {
            outcome: Outcome::Failed,
            message: Some(message.into()),
            param: None,
        }
    }

    /// Not carried out because of what the parameter `param` was given, and
    /// why.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_app_sdk::ActionAnswer;
    ///
    /// let answer = ActionAnswer::failed_at("url", "It must start with https://.");
    /// assert_eq!(answer.param.as_deref(), Some("url"));
    /// ```
    #[must_use]
    pub fn failed_at(param: impl Into<String>, message: impl Into<String>) -> ActionAnswer {
        ActionAnswer {
            param: Some(param.into()),
            ..ActionAnswer::failed(message)
        }
    }
}

/// One event of an app, built with [`AppEvent::new`]. What it does not say is
/// absent.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::AppEvent;
///
/// // For everybody who follows the app.
/// let added = AppEvent::new("added", "docs", "A bookmark was added: Docs.");
/// assert_eq!(added.person, None);
///
/// // For one person, by the key their call carried (`Caller::person`).
/// let due = AppEvent::new("due", "docs", "Docs is still to be read.")
///     .for_person("4f1c")
///     .opens("one", Some("docs"));
/// assert_eq!(due.person.as_deref(), Some("4f1c"));
/// assert_eq!(due.screen.as_deref(), Some("one"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppEvent {
    /// The event's id, as the manifest declares it under `[[events]]`.
    pub id: String,
    /// What it is about, so a later event can resolve it (at most 128
    /// bytes are kept).
    pub key: String,
    /// A sentence for people (500 characters are kept).
    pub text: String,
    /// An `http` or `https` address with more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Whether this ends an earlier event with the same key.
    #[serde(default)]
    pub resolved: bool,
    /// The one person it is for, by the key the app was given for them
    /// ([`Caller::person`]). They read it, and nobody else does, when they
    /// said yes to this app's notices; the app is never told whether they
    /// did. Only a server of 0.17.0 or newer is sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// The widget with `placement = "screen"` it leads to; read when it is
    /// for one person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// Which thing of that screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

impl AppEvent {
    /// An event of the declaration `id`, about `key`, that says `text`: for
    /// everybody who follows the app.
    #[must_use]
    pub fn new(id: impl Into<String>, key: impl Into<String>, text: impl Into<String>) -> AppEvent {
        AppEvent {
            id: id.into(),
            key: key.into(),
            text: text.into(),
            ..AppEvent::default()
        }
    }

    /// The same, for the person whose key is `person` and for nobody else.
    #[must_use]
    pub fn for_person(mut self, person: impl Into<String>) -> AppEvent {
        self.person = Some(person.into());
        self
    }

    /// The same, leading to the app's screen `screen`, and to `item` of it.
    #[must_use]
    pub fn opens(mut self, screen: impl Into<String>, item: Option<&str>) -> AppEvent {
        self.screen = Some(screen.into());
        self.item = item.map(ToString::to_string);
        self
    }
}

/// The answer to `GET /paapeos/v1/events?after=`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsAnswer {
    /// The events after the cursor, oldest first, at most 100.
    pub events: Vec<AppEvent>,
    /// The cursor to ask with next: printable, at most 512 bytes, and
    /// different from `after` when there are events.
    pub next: String,
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    /// The kind, one the manifest's `[search] kinds` declares.
    pub kind: String,
    /// What was found.
    pub title: String,
    /// A second line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// An `http` or `https` address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A screen of the app that shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
}

/// The answer to `GET /paapeos/v1/search?q=&limit=`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchAnswer {
    /// The results, best first.
    pub results: Vec<SearchResult>,
}

/// Why an app could not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    /// No such screen, action or route (`404`).
    NotFound,
    /// The request is not one the app can read (`400`), and why.
    BadRequest(String),
    /// The app failed (`500`), and why, as a sentence for people.
    Failed(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::NotFound => f.write_str("not found"),
            AppError::BadRequest(why) | AppError::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for AppError {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_written_as_the_core_reads_them() {
        let answer = ScreenAnswer::new(Vec::new());
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({ "blocks": [] })
        );
        let answer = ScreenAnswer::new(Vec::new()).title("Add account");
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({ "title": "Add account", "blocks": [] })
        );
        let back: ScreenAnswer = serde_json::from_value(json!({ "blocks": [] })).unwrap();
        assert_eq!(back, ScreenAnswer::new(Vec::new()));
        let answer = ActionAnswer::succeeded("Saved.");
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({ "outcome": "succeeded", "message": "Saved." })
        );
        let answer = ActionAnswer::failed_at("url", "No.");
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({ "outcome": "failed", "message": "No.", "param": "url" })
        );
        let events = EventsAnswer {
            events: vec![AppEvent::new("added", "1", "A bookmark was added.")],
            next: "1".into(),
        };
        assert_eq!(
            serde_json::to_value(&events).unwrap(),
            json!({ "events": [{ "id": "added", "key": "1", "text": "A bookmark was added.", "resolved": false }], "next": "1" })
        );
    }

    #[test]
    fn a_request_reads_its_parameters() {
        let request: ActionRequest = serde_json::from_value(
            json!({ "request_id": "r-1", "params": { "title": "Docs", "stars": 3, "pinned": true } }),
        )
        .unwrap();
        assert_eq!(request.text("title"), Some("Docs"));
        assert_eq!(request.integer("stars"), Some(3));
        assert_eq!(request.flag("pinned"), Some(true));
        assert_eq!(request.text("stars"), None);
    }

    #[test]
    fn the_caller_comes_from_the_headers() {
        let headers = [
            ("accept-language", "pt-BR,pt;q=0.9"),
            (HEADER_ACTOR, "ana"),
            (HEADER_ROLE, "operator"),
            (HEADER_PERSON, "4f1c"),
        ];
        let caller = Caller::from_headers(|name| {
            headers
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        });
        assert_eq!(caller.lang, Lang::Pt);
        assert_eq!(caller.actor.as_deref(), Some("ana"));
        assert_eq!(caller.person.as_deref(), Some("4f1c"));
        assert_eq!(Caller::from_headers(|_| None).lang, Lang::En);
        assert_eq!(Caller::from_headers(|_| None).person, None);
    }
}
