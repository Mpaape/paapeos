//! Bytes between a person and an app (ADR 87): a photograph or a file on its
//! way to it, and a picture it shows. They pass through and stay nowhere: not
//! in a store, a cache, a log or a temporary file, and neither does a name or
//! a handle. What is said of a file is who sent it, to which action, its kind,
//! its size and how it ended.

use super::sanitize::clean_to;
use super::{acts, lock, request_id, AppError, Apps, Reach, Refusal, SMALL_ANSWER_MAX};
use crate::screens::Texts;
use crate::{ActionLimit, Admission};
use paapeos_core::api::apps::{AppRefusal, AppRefusalKind};
use paapeos_core::apps::{
    is_app_action, is_own_id, ActionDeclaration, AppRecord, Param, FIELD_PREFIX, HANDLE_MAX,
    OPTION_MAX,
};
use paapeos_core::files::{sent_kind, SNIFF_LEN};
use paapeos_core::model::{AuditOutcome, Principal};
use paapeos_core::people::Own;
use paapeos_core::ports::{FileGoing, Pieces, ProviderError, ProviderResult};
use paapeos_core::presentation::ui::FileKind;
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// The most bytes of a file held at a time for one sending.
pub const PIECE_MAX: usize = 256 * 1024;
/// The most files on their way at a time, whoever sends them.
pub const FILES_AT_A_TIME: usize = 4;
/// The most bytes of a picture an app shows.
pub const PICTURE_MAX: usize = 2 * 1024 * 1024;
/// The most pictures read from apps at a time.
const PICTURES_AT_A_TIME: usize = 8;
/// The longest a file may take.
const FILE_TIME: Duration = Duration::from_secs(120);
/// The files of one person in one app.
const FILES_AN_HOUR: ActionLimit = ActionLimit {
    burst: 30,
    window: Duration::from_secs(60 * 60),
};
/// What takes the place of the verb when a file is sent.
const FILE: &str = "file";

/// What is on its way between people and apps now.
#[derive(Clone)]
pub(super) struct Passing {
    /// Who is sending a file.
    sending: Arc<Mutex<HashSet<String>>>,
    /// The places for a picture.
    pictures: Arc<Semaphore>,
}

#[cfg(test)]
impl Passing {
    pub(super) fn on_their_way(&self) -> usize {
        lock(&self.sending).len()
    }
}

impl Default for Passing {
    fn default() -> Passing {
        Passing {
            sending: Arc::default(),
            pictures: Arc::new(Semaphore::new(PICTURES_AT_A_TIME)),
        }
    }
}

/// The one file `person` is sending; its place is free again when dropped.
struct Place {
    sending: Arc<Mutex<HashSet<String>>>,
    person: String,
}

impl Place {
    fn take(sending: &Arc<Mutex<HashSet<String>>>, person: &str) -> Option<Place> {
        let mut now = lock(sending);
        if now.len() >= FILES_AT_A_TIME || !now.insert(person.to_string()) {
            return None;
        }
        Some(Place {
            sending: sending.clone(),
            person: person.to_string(),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        lock(&self.sending).remove(&self.person);
    }
}

/// Which parameter of which action a file is for.
///
/// # Examples
///
/// ```
/// use paapeos_app::apps::FileFor;
///
/// let cover = FileFor::field("app.bookmarks.cover", "p.picture").unwrap();
/// assert_eq!((cover.app, cover.action, cover.param), ("bookmarks", "cover", "picture"));
/// assert!(FileFor::field("restart_workload", "p.picture").is_none());
/// assert!(FileFor::field("app.bookmarks.cover", "csrf").is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFor<'a> {
    /// The app's id.
    pub app: &'a str,
    /// The action's id in the app.
    pub action: &'a str,
    /// The parameter's name.
    pub param: &'a str,
}

impl<'a> FileFor<'a> {
    /// The parameter a form's field named `field` asks for, of the action
    /// whose catalog id is `action`; `None` when no form of an app has it.
    #[must_use]
    pub fn field(action: &'a str, field: &'a str) -> Option<FileFor<'a>> {
        let (app, action) = action
            .strip_prefix("app.")
            .filter(|_| is_app_action(action))?
            .split_once('.')?;
        let param = field.strip_prefix(FIELD_PREFIX)?;
        Some(FileFor { app, action, param })
    }
}

/// A picture of an app, as it is served.
#[derive(Clone, PartialEq, Eq)]
pub struct AppPicture {
    /// The media type its bytes say.
    pub content_type: &'static str,
    /// The picture.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for AppPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppPicture")
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

/// Why a file was not sent, for who sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    /// Another file is on its way.
    Busy,
    /// Too many in the last hour.
    TooMany,
    /// It is larger than the action takes.
    TooLarge,
    /// It is of a kind the action does not take.
    Kind,
    /// It did not arrive, or the app did not say it has it.
    NotSent,
}

impl Problem {
    fn kind(self) -> AppRefusalKind {
        match self {
            Problem::Busy | Problem::TooMany => AppRefusalKind::TooMany,
            Problem::TooLarge => AppRefusalKind::TooLarge,
            Problem::Kind => AppRefusalKind::NotAccepted,
            Problem::NotSent => AppRefusalKind::Unreachable,
        }
    }

    /// What is kept of it, in the audit log's own words.
    fn kept(self, param: &Param) -> String {
        match self {
            Problem::Busy => "another file is being sent".into(),
            Problem::TooMany => format!(
                "more than {} files in an hour: further ones are refused without being recorded",
                FILES_AN_HOUR.burst
            ),
            Problem::TooLarge => format!("larger than {} MB", param.max_megabytes()),
            Problem::Kind => format!("{} does not take a file of this kind", param.name),
            Problem::NotSent => "the file did not arrive whole".into(),
        }
    }

    /// What the person is told, in their language.
    fn told(self, param: &Param, tx: &Texts<'_>) -> String {
        match self {
            Problem::Busy => tx.t("form.file_busy"),
            Problem::TooMany => tx
                .t("form.file_too_many")
                .replace("{max}", &FILES_AN_HOUR.burst.to_string()),
            Problem::TooLarge => tx
                .t("form.file_too_large")
                .replace("{max}", &param.max_megabytes().to_string()),
            Problem::Kind => {
                let kinds: Vec<String> = param
                    .takes()
                    .iter()
                    .filter_map(|kind| kind_slug(*kind))
                    .map(|kind| tx.t(&format!("file.kind.{kind}")))
                    .collect();
                tx.t("form.file_kind").replace("{kinds}", &kinds.join(", "))
            }
            Problem::NotSent => tx.t("form.file_failed"),
        }
    }

    fn refusal(self, param: &Param, tx: &Texts<'_>) -> AppRefusal {
        AppRefusal {
            kind: self.kind(),
            message: self.told(param, tx),
            field: Some(format!("{FIELD_PREFIX}{}", param.name)),
        }
    }
}

/// A kind of file as one word; `None` for one this build does not know.
pub(super) fn kind_slug(kind: FileKind) -> Option<&'static str> {
    match kind {
        FileKind::Image => Some("image"),
        FileKind::Pdf => Some("pdf"),
        FileKind::Text => Some("text"),
        _ => None,
    }
}

/// The pieces of a file as the app gets them: none above [`PIECE_MAX`], none
/// past `most` bytes, and of a text none with a NUL byte.
struct Counted<'a> {
    from: &'a mut dyn Pieces,
    /// What was read and not handed on yet.
    held: Vec<u8>,
    ended: bool,
    most: u64,
    text: bool,
    passed: u64,
    problem: Option<Problem>,
}

impl<'a> Counted<'a> {
    fn new(from: &'a mut dyn Pieces, most: u64) -> Counted<'a> {
        Counted {
            from,
            held: Vec::new(),
            ended: false,
            most,
            text: false,
            passed: 0,
            problem: None,
        }
    }

    /// The first bytes, enough to tell what the file is or all of it.
    async fn head(&mut self) -> Result<&[u8], Problem> {
        while self.held.len() < SNIFF_LEN && !self.ended {
            match self.from.next().await {
                Ok(Some(piece)) => self.held.extend_from_slice(&piece),
                Ok(None) => self.ended = true,
                Err(_) => return Err(Problem::NotSent),
            }
        }
        Ok(&self.held[..self.held.len().min(SNIFF_LEN)])
    }

    fn stop(&mut self, problem: Problem) -> ProviderError {
        self.problem = Some(problem);
        ProviderError::Invalid("the file was refused on its way".into())
    }
}

#[paapeos_core::async_trait]
impl Pieces for Counted<'_> {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        while self.held.is_empty() {
            if self.ended {
                return Ok(None);
            }
            match self.from.next().await {
                Ok(Some(piece)) => self.held = piece,
                Ok(None) => self.ended = true,
                Err(_) => return Err(self.stop(Problem::NotSent)),
            }
        }
        let rest = self.held.split_off(self.held.len().min(PIECE_MAX));
        let piece = std::mem::replace(&mut self.held, rest);
        self.passed += piece.len() as u64;
        if self.passed > self.most {
            return Err(self.stop(Problem::TooLarge));
        }
        if self.text && piece.contains(&0) {
            return Err(self.stop(Problem::Kind));
        }
        Ok(Some(piece))
    }
}

/// What an app answers to a file.
#[derive(Deserialize)]
struct Received {
    file: String,
}

/// The one answer about a picture that is not there for who asks: of an app
/// nobody knows and of one that has no such picture alike.
fn no_picture() -> AppError {
    AppError::Refused(AppRefusal::new(
        AppRefusalKind::NotFound,
        "there is no such picture",
    ))
}

impl Apps {
    /// Sends a file to an app for one of the fields of a form, and returns
    /// the handle the app gave it: the value of that field when the form is
    /// sent. `length` is what the device says its size is.
    ///
    /// Only for a person whom the action admits, as its button; what the file
    /// is, is told by its first bytes. Audited as `app.<id>.file`, and for a
    /// personal action as every other thing of it.
    ///
    /// # Errors
    ///
    /// A refusal, recorded, in the reader's language where it is about the
    /// file: [`AppRefusalKind::NotFound`], [`AppRefusalKind::Forbidden`],
    /// [`AppRefusalKind::NotGranted`], [`AppRefusalKind::TooMany`],
    /// [`AppRefusalKind::TooLarge`], [`AppRefusalKind::NotAccepted`], or
    /// [`AppRefusalKind::Unreachable`] when the app did not take it; or
    /// [`AppError::Unavailable`] when the audit log cannot be written.
    pub async fn send_file(
        &self,
        to: FileFor<'_>,
        length: Option<u64>,
        pieces: &mut dyn Pieces,
        tx: &Texts<'_>,
    ) -> Result<String, AppError> {
        let Some(actor) = tx.asker.principal() else {
            return Err(AppError::refused(
                AppRefusalKind::Forbidden,
                "sign in to send a file",
            ));
        };
        let record = match self.record(to.app).await {
            Ok(record) => Ok(record),
            Err(AppError::Refused(refusal)) => Err(refusal),
            Err(error) => return Err(error),
        };
        let personal = is_personal(record.as_ref().ok(), to);
        let sending = self.send_known(record, actor, to, length, pieces, tx);
        match crate::audit::current().filter(|_| personal) {
            Some(context) => {
                let context = crate::audit::AuditContext {
                    reason: None,
                    ..context
                };
                crate::audit::within(context, sending).await
            }
            None => sending.await,
        }
    }

    async fn send_known(
        &self,
        record: Result<AppRecord, AppRefusal>,
        actor: &Principal,
        to: FileFor<'_>,
        length: Option<u64>,
        pieces: &mut dyn Pieces,
        tx: &Texts<'_>,
    ) -> Result<String, AppError> {
        let personal = is_personal(record.as_ref().ok(), to);
        // Of an app that is there, its id; of any other, what was asked for.
        let id = record.as_ref().map_or_else(
            |_| clean_to(to.app, 32),
            |record| record.app.id().to_string(),
        );
        let verb = if personal {
            acts::personal_verb(&id)
        } else {
            format!("app.{id}.{FILE}")
        };
        // An app the caller does not see answers as one that is not there.
        let record = record.and_then(|record| {
            if self.shown(&record, Some(actor), Reach::Discover) {
                Ok(record)
            } else {
                Err(AppRefusal::new(
                    AppRefusalKind::NotFound,
                    super::not_installed(to.app).to_string(),
                ))
            }
        });
        if personal && record.is_ok() {
            let admission = self.admit_personal(tx.asker, actor, &id);
            self.admitted(admission, actor, &verb, &id).await?;
        } else {
            self.throttled(actor, &verb, &id).await?;
        }
        let refuse = |refusal: AppRefusal, kept: Option<String>| {
            let kept = if personal {
                acts::unnamed(&refusal).to_string()
            } else {
                kept.unwrap_or_else(|| refusal.message.clone())
            };
            let refusal = Refusal {
                action: verb.clone(),
                target: id.clone(),
                refusal,
            };
            self.refuse_saying(actor, refusal, kept)
        };
        let record = match record {
            Ok(record) => record,
            Err(refusal) => return Err(refuse(refusal, None).await),
        };
        let (declared, param) = match self.takes_file(&record, actor, to, tx) {
            Ok(found) => found,
            Err(refusal) => return Err(refuse(refusal, None).await),
        };
        let about =
            |problem: Problem| refuse(problem.refusal(param, tx), Some(problem.kept(param)));
        let Some(owner) = tx.asker.storage_owner(Own::Apps) else {
            let refusal = AppRefusal::new(
                AppRefusalKind::Forbidden,
                "only a person sends a file to an app, or a program they let open their apps",
            );
            return Err(refuse(refusal, None).await);
        };
        let Some(_place) = Place::take(&self.passing.sending, &owner) else {
            return Err(about(Problem::Busy).await);
        };
        let admission = self.personal.admit(
            &format!("{owner}\n{id}\n{FILE}"),
            FILES_AN_HOUR,
            Instant::now(),
        );
        match admission {
            Admission::Allowed => {}
            Admission::FirstOver(_) => return Err(about(Problem::TooMany).await),
            Admission::Over(_) => {
                return Err(AppError::Refused(Problem::TooMany.refusal(param, tx)));
            }
        }
        if length.is_some_and(|length| length > param.max_bytes()) {
            return Err(about(Problem::TooLarge).await);
        }
        let mut counted = Counted::new(pieces, param.max_bytes());
        // A device that sends nothing holds a place no longer than a file may.
        let head = tokio::time::timeout(FILE_TIME, counted.head());
        let kind = match head.await.unwrap_or(Err(Problem::NotSent)) {
            Ok(head) => sent_kind(head).filter(|(kind, _)| param.takes().contains(kind)),
            Err(problem) => return Err(about(problem).await),
        };
        let Some((kind, content_type)) = kind else {
            return Err(about(Problem::Kind).await);
        };
        counted.text = kind == FileKind::Text;

        let told = |size: Option<u64>| {
            if personal {
                return id.clone();
            }
            let kind = kind_slug(kind).unwrap_or_default();
            let size = size.map_or_else(String::new, |size| format!(", {size} bytes"));
            format!("{}: {kind}{size}", declared.id)
        };
        self.requested(actor, &verb, &told(length)).await?;
        let going = FileGoing {
            action: declared.id.as_str(),
            param: param.name.as_str(),
            content_type,
            length,
        };
        let answer = self
            .hand_over(&record, (actor, &owner), going, &mut counted, tx)
            .await;
        let (outcome, sent) = match (counted.problem, answer) {
            (Some(problem), _) => (AuditOutcome::Failed(problem.kept(param)), Err(problem)),
            (None, Err(error)) => {
                let why = clean_to(error.message(), 300);
                (AuditOutcome::Failed(why), Err(Problem::NotSent))
            }
            (None, Ok(answer)) => match handle_of(&answer) {
                Some(handle) => (AuditOutcome::Succeeded, Ok(handle)),
                None => (
                    AuditOutcome::Failed("the app's answer could not be read".into()),
                    Err(Problem::NotSent),
                ),
            },
        };
        let outcome = if personal {
            acts::unsaid(outcome, None, false).0
        } else {
            outcome
        };
        let size = Some(counted.passed);
        self.ended(actor, &verb, &told(size), outcome).await?;
        sent.map_err(|problem| AppError::Refused(problem.refusal(param, tx)))
    }

    /// The parameter `to` names, when it is a photograph or a file of a
    /// granted action that `actor` may run.
    fn takes_file<'r>(
        &self,
        record: &'r AppRecord,
        actor: &Principal,
        to: FileFor<'_>,
        tx: &Texts<'_>,
    ) -> Result<(&'r ActionDeclaration, &'r Param), AppRefusal> {
        self.usable(record)?;
        let missing = |what: &str, name: &str| {
            AppRefusal::new(
                AppRefusalKind::NotFound,
                format!(
                    "{} declares no {what} \"{}\"",
                    record.app.id(),
                    clean_to(name, 64)
                ),
            )
        };
        let declared = record
            .app
            .manifest
            .action(to.action)
            .ok_or_else(|| missing("action", to.action))?;
        self.admits(tx.asker, actor, record, declared)?;
        let param = declared
            .params
            .iter()
            .find(|param| param.kind.is_file() && param.name.as_str() == to.param)
            .ok_or_else(|| missing("file", to.param))?;
        Ok((declared, param))
    }

    /// The app's answer to the file, unread.
    async fn hand_over(
        &self,
        record: &AppRecord,
        (actor, owner): (&Principal, &str),
        file: FileGoing<'_>,
        pieces: &mut dyn Pieces,
        tx: &Texts<'_>,
    ) -> Result<Vec<u8>, ProviderError> {
        let request = request_id();
        let (client, person) = self.reached(record, Some(owner)).await?;
        let call = Self::call_of(
            record,
            tx.lang.code(),
            Some(actor),
            person.as_deref(),
            &request,
        );
        tokio::time::timeout(FILE_TIME, client.send_file(call, file, pieces))
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::Timeout(
                    "the app did not take the file in time".into(),
                ))
            })
    }

    /// The picture `picture` of the app `id`, asked of the app anew for the
    /// person who looks and kept for nobody. Neither audited nor logged: a
    /// picture looked at is a reading.
    ///
    /// # Errors
    ///
    /// [`AppRefusalKind::NotFound`], in the same words whatever the reason:
    /// an app that is not there or not shown to them, an id of another form,
    /// an app that does not answer, or an answer that is no JPEG, PNG or WebP
    /// of at most [`PICTURE_MAX`] bytes.
    pub async fn picture(
        &self,
        id: &str,
        picture: &str,
        tx: &Texts<'_>,
    ) -> Result<AppPicture, AppError> {
        let owner = tx.asker.storage_owner(Own::Apps).ok_or_else(no_picture)?;
        if !is_own_id(picture, OPTION_MAX) {
            return Err(no_picture());
        }
        let record = self
            .seen(id, tx.caller, Reach::Read)
            .await
            .map_err(|error| match error {
                AppError::Refused(_) => no_picture(),
                unavailable => unavailable,
            })?;
        self.usable(&record).map_err(|_| no_picture())?;
        let request = request_id();
        let asked = async {
            let _place = self.passing.pictures.acquire().await.ok()?;
            let (client, person) = self.reached(&record, Some(&owner)).await.ok()?;
            let call = Self::call_of(
                &record,
                tx.lang.code(),
                tx.caller,
                person.as_deref(),
                &request,
            );
            let bytes = client.picture(call, picture, PICTURE_MAX);
            tokio::time::timeout(self.settings.limit, bytes)
                .await
                .ok()?
                .ok()
        };
        let bytes = asked.await.filter(|bytes| bytes.len() <= PICTURE_MAX);
        let bytes = bytes.ok_or_else(no_picture)?;
        match sent_kind(&bytes) {
            Some((FileKind::Image, content_type)) => Ok(AppPicture {
                content_type,
                bytes,
            }),
            _ => Err(no_picture()),
        }
    }
}

/// Whether the file is for an action about the caller's own data.
fn is_personal(record: Option<&AppRecord>, to: FileFor<'_>) -> bool {
    record
        .and_then(|record| record.app.manifest.action(to.action))
        .is_some_and(|declared| declared.personal)
}

/// The handle the app gave, when its answer has one of the right form.
fn handle_of(answer: &[u8]) -> Option<String> {
    if answer.len() > SMALL_ANSWER_MAX {
        return None;
    }
    serde_json::from_slice::<Received>(answer)
        .ok()
        .map(|received| received.file)
        .filter(|handle| is_own_id(handle, HANDLE_MAX))
}

/// What a card's picture may be called; `None` for another form.
pub(super) fn picture_path(app: &str, id: &str) -> Option<String> {
    is_own_id(id, OPTION_MAX).then(|| format!("/api/v1/apps/installed/{app}/pictures/{id}"))
}
