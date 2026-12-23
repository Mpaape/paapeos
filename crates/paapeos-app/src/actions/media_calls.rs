//! Asking for a title and for a subtitle, turned into their use cases (ADR
//! 23, 62). The use cases check who may, limit and audit; this adds no audit
//! of its own. What an operation says of them is a sentence for a person, in
//! the caller's language.

use super::{read, Operations, Ran, Refused};
use crate::access::Decision;
use crate::media_requests::RequestError;
use crate::Service;
use paapeos_core::api::actions::{ErrorBody, ErrorKind, Operation, OperationState};
use paapeos_core::media_requests::{Availability, Kind, Selection};
use paapeos_core::media_subtitles::{Asked, Selection as Subtitle};
use paapeos_core::model::{time, Principal};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::service::Capability;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

/// Longest title put in a sentence.
const TITLE_MAX: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TitleArguments {
    source: String,
    kind: Kind,
    id: u64,
    all_seasons: Option<bool>,
    seasons: Option<Vec<u32>>,
    subtitle: Option<String>,
    confirm: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelArguments {
    request: String,
    confirm: Option<bool>,
}

/// The texts the answers of actions are written from.
pub(super) static TEXTS: LazyLock<Option<I18n>> = LazyLock::new(|| I18n::load().ok());

/// The sentence `key` of `locales/`, in the language of the tag `lang`, with
/// each `{name}` filled.
pub(super) fn say(lang: &str, key: &str, values: &[(&str, &str)]) -> String {
    let lang = Lang::parse(lang).unwrap_or(Lang::En);
    let mut text = match TEXTS.as_ref() {
        Some(texts) => texts.t(lang, key).to_string(),
        None => key.to_string(),
    };
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// The name of the language `code` in `lang`, or the code itself.
fn language(lang: &str, code: &str) -> String {
    let key = format!("media.language.{code}");
    let name = say(lang, &key, &[]);
    if name == key {
        code.to_uppercase()
    } else {
        name
    }
}

/// How the search of a subtitle that ended is told, and its sentence.
fn ended(lang: &str, state: Option<Asked>) -> (OperationState, String) {
    let (state, key) = match state {
        Some(Asked::Found) => (OperationState::Succeeded, "media.subtitle_ask.found"),
        Some(Asked::NotFound) => (OperationState::Failed, "media.subtitle_ask.not_found"),
        Some(Asked::Failed) => (OperationState::Failed, "media.subtitle_ask.failed"),
        Some(Asked::Searching) | None => (OperationState::Uncertain, "media.subtitle_ask.unseen"),
    };
    (state, say(lang, key, &[]))
}

impl Service {
    /// Asks a request manager for a title (`media_request`), with no device:
    /// only who may by their role or by a rule asks through the catalog.
    pub(super) async fn run_media_request(
        &self,
        actor: &Principal,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        let asked: TitleArguments = read(&arguments)?;
        let selection = Selection {
            id: asked.id,
            kind: asked.kind,
            confirm: asked.confirm.unwrap_or(false),
            all_seasons: asked.all_seasons.unwrap_or(false),
            seasons: asked.seasons,
            subtitle: asked.subtitle,
        };
        let done = self
            .request_media(actor, None, &asked.source, &selection)
            .await
            .map_err(|why| {
                let (kind, needs, key) = match why {
                    RequestError::Forbidden => (
                        ErrorKind::Forbidden,
                        self.wanting(actor, &asked.source, Capability::Requests),
                        "media.ask.not_granted",
                    ),
                    RequestError::Invalid if !selection.confirm => {
                        (ErrorKind::Invalid, "confirm", "media.ask.unconfirmed")
                    }
                    RequestError::Invalid => {
                        (ErrorKind::Invalid, "all_seasons", "media.ask.seasons")
                    }
                    RequestError::Missing => {
                        (ErrorKind::NotFound, "source", "media.ask.unknown_source")
                    }
                    RequestError::Language => {
                        (ErrorKind::Invalid, "subtitle", "media.ask.language")
                    }
                    RequestError::Upstream | RequestError::Finished => {
                        (ErrorKind::Failed, "", "media.ask.unanswered")
                    }
                    RequestError::Action(error) => return self.ask_stopped(error, lang),
                };
                refusal(kind, needs, say(lang, key, &[]))
            })?;
        let name = self.asked_name(&asked.source, &selection).await;
        let key = match done.state {
            Availability::Missing | Availability::Requested => "media.ask.requested",
            Availability::Partial => "media.ask.partial",
            Availability::Available => "media.ask.available",
        };
        let mut detail = match name {
            Some(name) => say(lang, key, &[("title", &name)]),
            None => say(lang, &format!("{key}_unnamed"), &[]),
        };
        if let Some(code) = &done.subtitle {
            let name = language(lang, code);
            detail.push(' ');
            detail.push_str(&say(
                lang,
                "media.ask.with_subtitle",
                &[("language", &name)],
            ));
        }
        let mut result = json!(done);
        result["id"] = selection.id.into();
        Ok(Ran {
            state: OperationState::Succeeded,
            detail: Some(detail),
            result: Some(result),
        })
    }

    /// Takes a request back (`media_request_cancel`).
    pub(super) async fn run_media_request_cancel(
        &self,
        actor: &Principal,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        let asked: CancelArguments = read(&arguments)?;
        // As the requests give it: `<source>/<request id>`. Without a slash it
        // is no request, and is answered as one that does not exist.
        let (source, request) = asked.request.split_once('/').unwrap_or_default();
        self.cancel_media_request(actor, source, request, asked.confirm.unwrap_or(false))
            .await
            .map_err(|why| {
                let (kind, needs, key) = match why {
                    RequestError::Invalid => {
                        (ErrorKind::Invalid, "confirm", "media.cancel.unconfirmed")
                    }
                    RequestError::Missing | RequestError::Forbidden | RequestError::Language => {
                        (ErrorKind::NotFound, "request", "media.cancel.unknown")
                    }
                    RequestError::Finished => (ErrorKind::Conflict, "", "media.cancel.finished"),
                    RequestError::Upstream => (ErrorKind::Failed, "", "media.cancel.unanswered"),
                    RequestError::Action(error) => return self.ask_stopped(error, lang),
                };
                refusal(kind, needs, say(lang, key, &[]))
            })?;
        Ok(Ran {
            state: OperationState::Succeeded,
            detail: Some(say(lang, "media.cancel.done", &[])),
            result: Some(json!({ "request": asked.request })),
        })
    }

    /// What `actor` lacks to ask `source`: another rule, or the role.
    fn wanting(&self, actor: &Principal, source: &str, capability: Capability) -> &'static str {
        match self.may_act_on(actor, source, Some(capability)) {
            Decision::ByRule => "[access]",
            _ => "role operator",
        }
    }

    /// The title's name, when its manager still tells it.
    async fn asked_name(&self, source: &str, selection: &Selection) -> Option<String> {
        let provider = self
            .providers
            .requests
            .iter()
            .find(|provider| provider.request_id() == Some(source))?;
        let answer = provider.title_name(selection.kind, selection.id);
        let name = tokio::time::timeout(self.limit, answer).await.ok()?.ok()?;
        let name: String = name
            .chars()
            .filter(|c| !c.is_control())
            .take(TITLE_MAX)
            .collect();
        (!name.trim().is_empty()).then_some(name)
    }

    /// An ask that was throttled, or that the audit log stopped.
    fn ask_stopped(&self, error: crate::ActionError, lang: &str) -> Refused {
        let mut body = self.not_carried_out(error);
        let seconds = body.retry_after.unwrap_or_default().to_string();
        body.message = match body.kind {
            ErrorKind::TooMany => say(lang, "media.ask.too_many", &[("seconds", &seconds)]),
            ErrorKind::NotConfigured => say(lang, "media.ask.no_audit", &[]),
            _ => say(lang, "media.ask.audit_failed", &[]),
        };
        body.into()
    }

    /// Asks a subtitle manager for a subtitle (`media_subtitle`), with no
    /// device. The search goes on: see [`Service::follow_subtitle`].
    pub(super) async fn run_media_subtitle(
        &self,
        actor: &Principal,
        mut arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        let source = text(arguments.remove("source"));
        let selection: Subtitle = read(&arguments)?;
        let asked = self
            .ask_subtitle(actor, None, &source, &selection)
            .await
            .map_err(|why| {
                let (kind, needs, key) = match why {
                    RequestError::Forbidden => (
                        ErrorKind::Forbidden,
                        self.wanting(actor, &source, Capability::Subtitles),
                        "media.subtitle_ask.not_granted",
                    ),
                    RequestError::Invalid if !selection.confirm => (
                        ErrorKind::Invalid,
                        "confirm",
                        "media.subtitle_ask.unconfirmed",
                    ),
                    RequestError::Invalid => (
                        ErrorKind::Invalid,
                        if selection.work.is_valid() {
                            "language"
                        } else {
                            "tmdb, tvdb or imdb, and season and episode"
                        },
                        "media.subtitle_ask.invalid",
                    ),
                    RequestError::Missing => (
                        ErrorKind::NotFound,
                        "source",
                        "media.subtitle_ask.unknown_source",
                    ),
                    RequestError::Upstream | RequestError::Language | RequestError::Finished => {
                        (ErrorKind::Failed, "", "media.subtitle_ask.failed")
                    }
                    RequestError::Action(error) => return self.ask_stopped(error, lang),
                };
                refusal(kind, needs, say(lang, key, &[]))
            })?;
        let (state, detail) = if asked == Asked::Searching {
            let name = language(lang, &selection.language.to_ascii_lowercase());
            let detail = say(lang, "media.subtitle_ask.searching", &[("language", &name)]);
            (OperationState::Running, detail)
        } else {
            ended(lang, Some(asked))
        };
        Ok(Ran {
            state,
            detail: Some(detail),
            result: Some(json!({ "state": asked })),
        })
    }

    /// Follows the search `operation` started, with the arguments it was
    /// started with, until it ends.
    pub(super) fn follow_subtitle(
        &self,
        operation: &Operation,
        mut arguments: Map<String, Value>,
        lang: &str,
    ) {
        let source = text(arguments.remove("source"));
        let Ok(selection) = read::<Subtitle>(&arguments) else {
            return;
        };
        let wanted = selection.language.to_ascii_lowercase();
        let (asks, every) = (self.subtitle_asks.clone(), self.follow.interval);
        let operations: Arc<Operations> = self.operations.clone();
        let operation = operation.id.clone();
        let lang = lang.to_string();
        // The end is audited by the search itself.
        tokio::spawn(async move {
            let found = loop {
                tokio::time::sleep(every).await;
                let state = asks
                    .of(&source, &selection.work, Instant::now())
                    .into_iter()
                    .find(|ask| ask.code == wanted)
                    .map(|ask| ask.state);
                if state != Some(Asked::Searching) {
                    break state;
                }
            };
            let (state, detail) = ended(&lang, found);
            operations.set(
                &operation,
                state,
                Some(detail),
                found.map(|found| json!({ "state": found })),
                time::now_unix(),
            );
        });
    }
}

fn text(value: Option<Value>) -> String {
    match value {
        Some(Value::String(text)) => text,
        _ => String::new(),
    }
}

fn refusal(kind: ErrorKind, needs: &str, message: String) -> Refused {
    let body = ErrorBody::new(kind, message);
    if needs.is_empty() {
        body.into()
    } else {
        body.needs(needs).into()
    }
}
