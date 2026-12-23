//! Who runs an app's action, whether a person is asked first, and what is
//! kept of a personal one. Every front end asks here: an app decides none of
//! it.

use super::{Apps, Reach};
use crate::actions::catalog::app_action;
use crate::screens::Texts;
use crate::{ActionLimit, Admission};
use paapeos_core::api::actions::ActionSpec;
use paapeos_core::api::apps::{AppRefusal, AppRefusalKind};
use paapeos_core::apps::{ActionDeclaration, AppRecord, Grants, Translations};
use paapeos_core::model::{AuditEvent, AuditOutcome, Principal};
use paapeos_core::people::Asker;
use std::time::Instant;

/// What takes the place of the verb of a personal action.
const PERSONAL: &str = "personal";

/// The audit name of any personal action of the app `id`.
pub(super) fn personal_verb(id: &str) -> String {
    format!("app.{id}.{PERSONAL}")
}

/// Whether `event` is about a personal action of an app: only an operator
/// and who ran it read that it happened.
#[must_use]
pub fn is_personal(event: &AuditEvent) -> bool {
    event
        .action
        .strip_prefix("app.")
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(_, verb)| verb == PERSONAL)
}

/// Why a personal action was refused, without saying which it was.
pub(super) fn unnamed(refusal: &AppRefusal) -> &'static str {
    match refusal.kind {
        AppRefusalKind::Forbidden => "it is not theirs to run",
        AppRefusalKind::NotGranted => "the app was not granted it",
        AppRefusalKind::Invalid => "its parameters are not valid",
        _ => "the app cannot run it now",
    }
}

/// How a personal action ended: what is kept, in fixed sentences, and what
/// the caller alone is told. `answered` is whether the app did.
pub(super) fn unsaid(
    outcome: AuditOutcome,
    message: Option<String>,
    answered: bool,
) -> (AuditOutcome, Option<String>) {
    let failed = |why: &str| AuditOutcome::Failed(why.to_string());
    match outcome {
        // Why may hold the address asked, which names the action.
        AuditOutcome::Failed(why) if !answered => (failed("the app could not be asked"), Some(why)),
        AuditOutcome::Failed(_) if message.is_some() => (failed("the app says it failed"), message),
        // Without words of the app's, the sentence is paapeOS's own.
        other => (other, message),
    }
}

/// The person `asker` acts for in an app: themselves, or whose apps a
/// program was granted (ADR 52). A program that was granted none acts for
/// nobody, whatever its role.
fn acts_for(asker: &Asker) -> Option<&str> {
    // MERGE(O-app-person): this line becomes `asker.owner(Own::Apps)`.
    asker
        .principal()
        .filter(|_| asker.is_person())
        .map(|person| person.name.as_str())
}

/// What a person answers before an action runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question<'a> {
    /// The one the app declared, with `{param}` placeholders.
    Declared {
        /// In English.
        text: &'a str,
        /// In the other languages.
        translations: &'a Translations,
    },
    /// The app declared none: paapeOS writes it, from the action's label.
    Label {
        /// In English.
        text: &'a str,
        /// In the other languages.
        translations: &'a Translations,
    },
}

impl Question<'_> {
    /// The question in the reader's language.
    #[must_use]
    pub fn text(&self, tx: &Texts<'_>) -> String {
        let lang = tx.lang.code();
        match self {
            Question::Declared { text, translations } => translations.pick(text, lang).to_string(),
            Question::Label { text, translations } => tx
                .t("apps.ask_label")
                .replace("{label}", translations.pick(text, lang)),
        }
    }

    /// The question in English, for the catalog.
    #[must_use]
    pub fn english(&self) -> String {
        match self {
            Question::Declared { text, .. } => (*text).to_string(),
            Question::Label { text, .. } => format!("Run \"{text}\"?"),
        }
    }
}

/// The question a person answers before `declared` runs, of an app that was
/// granted `grants`; `None` when it runs at one tap.
///
/// Only an action for members about the caller's own data runs at one tap,
/// and only when what takes it back was granted too and it is not declared
/// dangerous. An operator who lets another action run without a question will
/// say so in `grants`.
#[must_use]
pub fn asks<'a>(declared: &'a ActionDeclaration, grants: &Grants) -> Option<Question<'a>> {
    let taken_back = declared
        .undo
        .as_ref()
        .is_some_and(|undo| grants.may_run(undo.as_str()));
    if declared.for_members() && declared.personal && taken_back && !declared.danger {
        return None;
    }
    Some(if declared.confirm.is_empty() {
        Question::Label {
            text: &declared.label,
            translations: &declared.labels,
        }
    } else {
        Question::Declared {
            text: &declared.confirm,
            translations: &declared.confirms,
        }
    })
}

impl Apps {
    /// Whether `asker` may run `declared`, an action of the app `record`. The
    /// one answer to that, for a button that is drawn and for an action that
    /// runs:
    ///
    /// 1. the app is usable and an operator granted it the action;
    /// 2. a rule of `[access]` that names the app for the caller decides
    ///    alone: `operate` allows it, anything less refuses it (ADR 49);
    /// 3. an operator may;
    /// 4. whoever else may when the action is declared for members, the app's
    ///    audience and the action's admit them (ADR 22), and they are a
    ///    person or a program that person granted their apps (ADR 52).
    ///
    /// # Errors
    ///
    /// The refusal: [`AppRefusalKind::NotGranted`],
    /// [`AppRefusalKind::Forbidden`], or why the app is not usable.
    pub fn may_run(
        &self,
        asker: &Asker,
        record: &AppRecord,
        declared: &ActionDeclaration,
    ) -> Result<(), AppRefusal> {
        let Some(actor) = asker.principal() else {
            return Err(AppRefusal::new(
                AppRefusalKind::Forbidden,
                "sign in to run an action",
            ));
        };
        self.admits(asker, actor, record, declared)
    }

    /// [`may_run`](Self::may_run), for the `actor` who `asker` is.
    pub(super) fn admits(
        &self,
        asker: &Asker,
        actor: &Principal,
        record: &AppRecord,
        declared: &ActionDeclaration,
    ) -> Result<(), AppRefusal> {
        let id = record.app.id();
        let action = &declared.id;
        let forbidden = |why: String| Err(AppRefusal::new(AppRefusalKind::Forbidden, why));
        self.usable(record)?;
        if !record.app.grants.may_run(action.as_str()) {
            return Err(AppRefusal::new(
                AppRefusalKind::NotGranted,
                format!("{id} was not granted the action \"{action}\": update it with that grant"),
            ));
        }
        if let Some(level) = self.visible.app(id.as_str()) {
            return if level >= Reach::Operate {
                Ok(())
            } else {
                forbidden(format!("the actions of {id} are not granted to you"))
            };
        }
        if actor.role.may_act() {
            return Ok(());
        }
        if !declared.for_members() {
            return forbidden(format!(
                "only an operator runs the action \"{action}\" of {id}"
            ));
        }
        if !declared.audience.admits(Some(actor))
            || !self.shown(record, Some(actor), Reach::Operate)
        {
            return forbidden(format!(
                "the action \"{action}\" of {id} is not shown to a {}",
                actor.role.slug()
            ));
        }
        if asker.principal() != Some(actor) || acts_for(asker).is_none() {
            return forbidden(format!(
                "a program runs the actions of {id} only for a person who let it open their apps"
            ));
        }
        Ok(())
    }

    /// Counts one more personal action of the person `asker` acts for in the
    /// app `id`.
    pub(super) fn admit_personal(&self, asker: &Asker, actor: &Principal, id: &str) -> Admission {
        let person = acts_for(asker).unwrap_or(&actor.name);
        self.personal.admit(
            &format!("{person}\n{id}"),
            ActionLimit::PERSONAL,
            Instant::now(),
        )
    }

    /// The granted actions of the enabled apps, as the catalog lists them, by
    /// app; for `asker`, without those declared for members that they may not
    /// run. Empty when the store cannot be read.
    pub(crate) async fn action_specs(&self, asker: Option<&Asker>) -> Vec<ActionSpec> {
        let mut records = self.operable().await.unwrap_or_default();
        records.retain(|record| record.app.enabled());
        records.sort_by(|a, b| a.app.id().cmp(b.app.id()));
        let mut specs = Vec::new();
        for record in &records {
            for declared in &record.app.manifest.actions {
                let listed = record.app.grants.may_run(declared.id.as_str())
                    && asker.is_none_or(|asker| {
                        !declared.for_members() || self.may_run(asker, record, declared).is_ok()
                    });
                if listed {
                    specs.push(app_action(&record.app, declared));
                }
            }
        }
        specs
    }
}
