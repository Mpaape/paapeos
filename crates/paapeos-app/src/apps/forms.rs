//! A form of an app's own action (ADR 65). The app says which action and
//! which values; the fields, their names, kinds and bounds, the words of the
//! button and the question are the core's, from what the operator saw at
//! install.

use super::sanitize::{clean, clean_to, label_of, marked, own_call, Reader};
use super::Apps;
use crate::screens::Texts;
use paapeos_core::apps::{ActionDeclaration, Given, Param, ParamKind, FIELD_PREFIX};
use paapeos_core::presentation::forms::Values;
use paapeos_core::presentation::ui::{Block, Command, Field, FieldKind, Screen};
use serde_json::{Map, Value};

/// The most bytes of a field's hint.
const HINT_MAX: usize = 200;
/// The most bytes of an app's own words for a choice.
const CHOICE_MAX: usize = 60;

/// A form as an app sends it: what is read of it.
pub(super) struct Sent<'a> {
    pub title: &'a str,
    pub note: Option<&'a str>,
    pub command: &'a Command,
    pub fields: &'a [Field],
}

/// The form `sent` as the core draws it for `reader`, or `None` when it is
/// not for an action they may run, or for a dangerous one, or when a value
/// that must be given can be asked by no field.
pub(super) fn form(sent: &Sent<'_>, reader: &Reader<'_>) -> Option<Block> {
    let (declared, command) = own_call(sent.command, Given::Fixed, reader)?;
    let mut fields = asked(declared, &command, reader.tx)?;
    for (param, field) in &mut fields {
        let Some(own) = sent
            .fields
            .iter()
            .find(|own| param.name.as_str() == own.name)
        else {
            continue;
        };
        field.value = offered(param, &own.value);
        field.hint = own
            .hint
            .as_deref()
            .map(|hint| clean_to(hint, HINT_MAX))
            .filter(|hint| !hint.trim().is_empty());
        if param.kind == ParamKind::Choice {
            relabel(&mut field.kind, &own.kind);
        }
    }
    Some(Block::Form {
        title: marked(&clean(sent.title), reader),
        note: sent.note.map(clean),
        command,
        fields: named(fields),
        submit: label_of(declared, reader),
        error: None,
    })
}

/// The parameters of `declared` that `command` does not fix, each with its
/// field, in the declared order. `None` for an action that has no form: a
/// dangerous one, or one that must be given what no field asks for.
fn asked<'a>(
    declared: &'a ActionDeclaration,
    command: &Command,
    tx: &Texts<'_>,
) -> Option<Vec<(&'a Param, Field)>> {
    let Command::Call { arguments, .. } = command else {
        return None;
    };
    if declared.danger {
        return None;
    }
    let (yes, no) = (tx.t("common.yes"), tx.t("common.no"));
    let mut fields = Vec::new();
    for param in &declared.params {
        if arguments.contains_key(param.name.as_str()) {
            continue;
        }
        match param.field(tx.lang.code(), [&yes, &no]) {
            Some(field) => fields.push((param, field)),
            None if param.required => return None,
            None => {}
        }
    }
    Some(fields)
}

/// The fields under the names they are sent with.
fn named(fields: Vec<(&Param, Field)>) -> Vec<Field> {
    fields
        .into_iter()
        .map(|(param, field)| Field {
            name: format!("{FIELD_PREFIX}{}", param.name),
            ..field
        })
        .collect()
}

/// The value an app fills a field with; empty when the parameter does not
/// take it.
fn offered(param: &Param, value: &str) -> String {
    if param.kind == ParamKind::String {
        // Without the mark of a cut text: it would be part of the value.
        return clean_to(value, usize::MAX)
            .chars()
            .take(param.max_length() as usize)
            .collect();
    }
    let value = value.trim();
    let typed = match param.kind {
        ParamKind::Integer => value.parse::<i64>().ok().map(Value::from),
        ParamKind::Boolean => value.parse::<bool>().ok().map(Value::from),
        _ => Some(Value::from(value)),
    };
    if typed.is_some_and(|typed| param.accepts(&typed)) {
        value.to_string()
    } else {
        String::new()
    }
}

/// The app's own words for the choices it declared; one it says nothing of
/// shows its id, and one it did not declare is left out.
fn relabel(kind: &mut FieldKind, sent: &FieldKind) {
    let (FieldKind::Choice { options }, FieldKind::Choice { options: own }) = (kind, sent) else {
        return;
    };
    for option in options {
        let label = own
            .iter()
            .find(|own| own.value == option.value)
            .map(|own| clean_to(&own.label, CHOICE_MAX));
        if let Some(label) = label.filter(|label| !label.trim().is_empty()) {
            option.label = label;
        }
    }
}

/// What is wrong with what a field was sent with, in the reader's language.
fn problem(param: &Param, value: Option<&Value>, tx: &Texts<'_>) -> Option<String> {
    let Some(value) = value else {
        return param.required.then(|| tx.t("form.required"));
    };
    if param.accepts(value) {
        return None;
    }
    Some(match (param.kind, param.minimum, param.maximum) {
        (ParamKind::String, ..) => tx
            .t("form.text")
            .replace("{max}", &param.max_length().to_string()),
        (ParamKind::Integer, Some(min), Some(max)) if value.is_i64() => tx
            .t("form.range")
            .replace("{min}", &min.to_string())
            .replace("{max}", &max.to_string()),
        (ParamKind::Integer, ..) if !value.is_i64() => tx.t("form.whole_number"),
        (ParamKind::Choice | ParamKind::Boolean, ..) => tx.t("form.choice"),
        _ => tx.t("form.invalid"),
    })
}

/// The values of a sent form of an app, by the name of the parameter each is
/// for: the one place a field's name is read back.
///
/// # Errors
///
/// The name of a field that no form of an app has: it is of no parameter.
///
/// # Examples
///
/// ```
/// use paapeos_app::apps::sent_values;
/// use paapeos_core::presentation::forms::Values;
///
/// let sent = Values::from([("p.title".to_string(), "Docs".to_string())]);
/// assert_eq!(sent_values(sent).unwrap()["title"], "Docs");
/// let bare = Values::from([("title".to_string(), "Docs".to_string())]);
/// assert_eq!(sent_values(bare).unwrap_err(), "title");
/// ```
pub fn sent_values(sent: Values) -> Result<Values, String> {
    sent.into_iter()
        .map(|(name, value)| match name.strip_prefix(FIELD_PREFIX) {
            Some(param) => Ok((param.to_string(), value)),
            None => Err(name),
        })
        .collect()
}

/// A form of an app that a person sent.
#[derive(Debug, Clone, Copy)]
pub struct Filled<'a> {
    /// Its command, with the arguments it fixes.
    pub command: &'a Command,
    /// What was written, by parameter ([`sent_values`]).
    pub values: &'a Values,
    /// The arguments it came to: the fixed ones and each value read by the
    /// type of its parameter.
    pub arguments: &'a Map<String, Value>,
}

impl Apps {
    /// The form again, as the reader sent it, with what is wrong beside each
    /// field; `None` when it is not theirs to send, or when no field of it is
    /// wrong.
    pub async fn form_again(&self, sent: Filled<'_>, tx: &Texts<'_>) -> Option<Screen> {
        let Command::Call { action, .. } = sent.command else {
            return None;
        };
        let (app, _) = action.strip_prefix("app.")?.rsplit_once('.')?;
        let record = self.record(app).await.ok()?;
        let may_run =
            |declared: &ActionDeclaration| self.may_run(tx.asker, &record, declared).is_ok();
        let reader = Reader {
            app: &record.app,
            tx,
            may_run: &may_run,
        };
        let (declared, command) = own_call(sent.command, Given::Fixed, &reader)?;
        let mut fields = asked(declared, &command, tx)?;
        for (param, field) in &mut fields {
            let name = param.name.as_str();
            field.value = sent.values.get(name).cloned().unwrap_or_default();
            field.error = problem(param, sent.arguments.get(name), tx);
        }
        if fields.iter().all(|(_, field)| field.error.is_none()) {
            return None;
        }
        let label = label_of(declared, &reader);
        Some(Screen {
            module: self.module_of(record.app.manifest.app.section.as_str()),
            title: reader.name().to_string(),
            blocks: vec![Block::Form {
                title: marked(&label, &reader),
                note: None,
                command,
                fields: named(fields),
                submit: label,
                error: Some(tx.t("pool.form_errors")),
            }],
        })
    }
}
