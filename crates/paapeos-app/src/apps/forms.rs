//! A form of an app's own action (ADR 65). The app says which action and
//! which values; the fields, their names, kinds and bounds, the words of the
//! button and the question are the core's, from what the operator saw at
//! install.

use super::sanitize::{
    clean, clean_to, label_of, marked, own_call, own_call_state, OwnCall, Reader,
};
use super::{lock, Apps, AskedFor, Reach};
use crate::screens::Texts;
use paapeos_core::api::apps::ActionDone;
use paapeos_core::apps::exact::written;
use paapeos_core::apps::{
    is_own_id, ActionDeclaration, AppRecord, BlockKind, ExactProblem, Given, Param, ParamKind,
    FIELD_PREFIX, OPTIONS_MAX, OPTION_MAX,
};
use paapeos_core::presentation::forms::Values;
use paapeos_core::presentation::ui::{
    Block, Choice, Command, Field, FieldKind, FieldWhen, Screen, Target,
};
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

/// Why a form is not drawn.
pub(super) enum Refused<'a> {
    /// The manifest declares the action, but the app was not granted it.
    NeedsGrant(&'a ActionDeclaration),
    /// It is not for an action the reader may run, or for a dangerous one,
    /// or a value that must be given can be asked by no field, or is one of
    /// the app's own things and it offers none.
    Dropped,
}

/// The form `sent` as the core draws it for `reader`.
pub(super) fn form<'a>(sent: &Sent<'_>, reader: &Reader<'a>) -> Result<Block, Refused<'a>> {
    let (declared, command) = match own_call_state(sent.command, Given::Fixed, reader) {
        OwnCall::Ready(declared, command) => (declared, command),
        OwnCall::NeedsGrant(declared) => return Err(Refused::NeedsGrant(declared)),
        OwnCall::Dropped => return Err(Refused::Dropped),
    };
    let mut fields = asked(declared, &command, reader.tx).ok_or(Refused::Dropped)?;
    for (param, field) in &mut fields {
        let own = sent
            .fields
            .iter()
            .find(|own| param.name.as_str() == own.name);
        if param.offers_options() {
            let options = options(own.map(|own| &own.kind));
            if options.is_empty() && param.required {
                return Err(Refused::Dropped);
            }
            field.kind = FieldKind::Choice { options };
        }
        let Some(own) = own else {
            continue;
        };
        field.value = offered(param, &own.value);
        field.hint = own
            .hint
            .as_deref()
            .map(|hint| clean_to(hint, HINT_MAX))
            .filter(|hint| !hint.trim().is_empty());
        if matches!(param.kind, ParamKind::Choice | ParamKind::Many) && !param.offers_options() {
            relabel(&mut field.kind, &own.kind);
        }
    }
    Ok(Block::Form {
        title: marked(&clean(sent.title), reader),
        note: sent.note.map(clean),
        command,
        fields: named(fields),
        submit: label_of(declared, reader),
        error: None,
    })
}

/// The main button that opens `target`, a screen of the app: a form without
/// fields, which says that screen's title (ADR 87), and whose it is among the
/// core's own blocks. `None` for any other place.
pub(super) fn opens(target: &Target, reader: &Reader<'_>) -> Option<Block> {
    let (widget, target) = reader.app.manifest.own_place(target).ok()?;
    let lang = reader.tx.lang.code();
    Some(Block::Form {
        title: marked("", reader),
        note: None,
        command: Command::Open {
            target: Box::new(target),
        },
        fields: Vec::new(),
        submit: widget.titles.pick(&widget.title, lang).to_string(),
        error: None,
    })
}

/// The parameters of `declared` that `command` does not fix, each with its
/// field, in the declared order. One that is asked for only with a value the
/// command fixes is always asked for, or never. `None` for an action that has
/// no form: a dangerous one, or one that must be given what no field asks
/// for.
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
        if !param.asked_with(arguments, Given::Fixed) {
            continue;
        }
        let decided = param
            .when
            .as_ref()
            .is_some_and(|when| arguments.contains_key(when.param.as_str()));
        match param.field(tx.lang.code(), [&yes, &no]) {
            Some(mut field) => {
                if decided {
                    field.when = None;
                }
                fields.push((param, field));
            }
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
            when: field.when.clone().map(|when| FieldWhen {
                field: format!("{FIELD_PREFIX}{}", when.field),
                ..when
            }),
            ..field
        })
        .collect()
}

/// The value an app fills a field with; empty when the parameter does not
/// take it.
fn offered(param: &Param, value: &str) -> String {
    // A file is what a person sends, never what the app says they sent.
    if param.kind.is_file() {
        return String::new();
    }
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

/// The choices the app offers, each with a value of the form of an id, no two
/// alike: at most [`OPTIONS_MAX`]. One without words shows its value.
fn options(sent: Option<&FieldKind>) -> Vec<Choice> {
    let Some(FieldKind::Choice { options }) = sent else {
        return Vec::new();
    };
    let mut kept: Vec<Choice> = Vec::new();
    for option in options {
        if kept.len() == OPTIONS_MAX {
            break;
        }
        let twice = kept.iter().any(|before| before.value == option.value);
        if twice || !is_own_id(&option.value, OPTION_MAX) {
            continue;
        }
        let label = clean_to(&option.label, CHOICE_MAX);
        let label = if label.trim().is_empty() {
            option.value.clone()
        } else {
            label
        };
        kept.push(Choice::new(&option.value, label));
    }
    kept
}

/// The app's own words for the choices it declared, of one or of several;
/// one it says nothing of shows its id, and one it did not declare is left
/// out.
fn relabel(kind: &mut FieldKind, sent: &FieldKind) {
    let ((FieldKind::Choice { options }, FieldKind::Choice { options: own })
    | (FieldKind::Many { options }, FieldKind::Many { options: own })) = (kind, sent)
    else {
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
    if let Some(problem) = value
        .as_str()
        .and_then(|text| exact_problem(param, text, tx))
    {
        return Some(problem);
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

/// What is wrong with a day, a number or an amount; `None` for any other
/// type.
fn exact_problem(param: &Param, text: &str, tx: &Texts<'_>) -> Option<String> {
    let problem = param.exact_problem(text)?;
    let day = param.kind == ParamKind::Date;
    // A bound is said with the reader's own mark; a day is written as sent.
    let said = |bound: &Option<String>| {
        let bound = bound.clone().unwrap_or_default();
        if day {
            bound
        } else {
            bound.replace('.', &tx.t("number.mark"))
        }
    };
    Some(match problem {
        ExactProblem::Form if day => tx.t("form.date"),
        ExactProblem::Form if written(text).is_err() => tx.t("form.grouped"),
        ExactProblem::Form if param.places() == 0 => tx.t("form.whole_number"),
        ExactProblem::Form => tx
            .t("form.decimal")
            .replace("{places}", &param.places().to_string()),
        ExactProblem::Step => tx.t("form.step").replace("{step}", &said(&param.step)),
        ExactProblem::Outside => {
            let key = match (&param.from, &param.to, day) {
                (Some(_), None, true) => "form.date_from",
                (None, _, true) => "form.date_to",
                (Some(_), Some(_), true) => "form.date_range",
                (Some(_), None, false) => "form.least",
                (None, _, false) => "form.most",
                (Some(_), Some(_), false) => "form.range",
            };
            tx.t(key)
                .replace("{from}", &said(&param.from))
                .replace("{to}", &said(&param.to))
                .replace("{min}", &said(&param.from))
                .replace("{max}", &said(&param.to))
        }
    })
}

/// What a person typed in a field of a day, a number or an amount, as an app
/// is sent it: a comma or a dot is the decimal mark. What cannot be read stays
/// as it was typed, for [`Apps::form_again`] to say what is wrong with it.
/// The one place a sent form's text becomes an exact number.
///
/// # Examples
///
/// ```
/// use paapeos_app::apps::exact_text;
///
/// assert_eq!(exact_text(" 1,5 "), "1.5");
/// assert_eq!(exact_text("1.234,5"), "1.234,5");
/// ```
#[must_use]
pub fn exact_text(typed: &str) -> String {
    written(typed).unwrap_or_else(|_| typed.trim().to_string())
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
    /// The form as it was drawn, when it is still known
    /// ([`Apps::form_kept`]).
    pub before: Option<&'a Block>,
    /// What the app answered, when it was asked and said that it failed;
    /// `None` when what was written was refused before that.
    pub answer: Option<&'a ActionDone>,
    /// The parameter whose file was not sent, and why, in the reader's words:
    /// nothing else of the form was looked at.
    pub unsent: Option<(&'a str, &'a str)>,
}

/// Whether `block` is the form that sends `command`.
fn sends(block: &Block, command: &Command) -> bool {
    let (
        Block::Form {
            command: Command::Call {
                action, arguments, ..
            },
            ..
        },
        Command::Call {
            action: sent,
            arguments: given,
            ..
        },
    ) = (block, command)
    else {
        return false;
    };
    action == sent && arguments == given
}

impl Apps {
    /// The form of `command` as the reader was last shown it, with the app's
    /// own words. The app is not asked: a press may forget what is kept of
    /// it, so this is read before the action runs. Of one that is both among
    /// the core's blocks and on a screen of the app's own, the one that says
    /// whose it is.
    #[must_use]
    pub fn form_kept(&self, command: &Command, tx: &Texts<'_>) -> Option<Block> {
        let Command::Call { action, .. } = command else {
            return None;
        };
        let (app, _) = action.strip_prefix("app.")?.rsplit_once('.')?;
        let (reader, ruled) = (AskedFor::of(tx), self.visible.app(app));
        lock(&self.screens)
            .iter()
            .filter(|((of, _, _, lang, who, rule), _)| {
                of.as_str() == app && lang == tx.lang.code() && *who == reader && *rule == ruled
            })
            .flat_map(|(_, (_, answer))| &answer.blocks)
            .filter(|block| sends(block, command))
            .max_by_key(|block| match block {
                Block::Form { title, .. } => title.len(),
                _ => 0,
            })
            .cloned()
    }

    /// The form of `command` as the app gives it to the reader now, when one
    /// of its screens still has it.
    async fn form_asked(
        &self,
        record: &AppRecord,
        command: &Command,
        tx: &Texts<'_>,
    ) -> Option<Block> {
        if !self.shown(record, tx.caller, Reach::Read) {
            return None;
        }
        for widget in &record.app.manifest.widgets {
            if !widget.blocks.contains(&BlockKind::Form) {
                continue;
            }
            // One that does not answer is not asked for its other screens.
            let answer = self.widget_answer(record, widget, None, tx).await.ok()?;
            if let Some(form) = answer
                .blocks
                .into_iter()
                .find(|block| sends(block, command))
            {
                return Some(form);
            }
        }
        None
    }

    /// The form again, as the reader sent it: the same words, what was
    /// written, and what is wrong beside each field, or what the app said
    /// beside the field it is about, or of the form. `None` when it is not
    /// theirs to send, or when nothing is wrong with it.
    pub async fn form_again(&self, sent: Filled<'_>, tx: &Texts<'_>) -> Option<Screen> {
        let Command::Call { action, .. } = sent.command else {
            return None;
        };
        let (app, _) = action.strip_prefix("app.")?.rsplit_once('.')?;
        let record = self.record(app).await.ok()?;
        let as_drawn = match sent.before {
            Some(before) => Some(before.clone()),
            None => self.form_asked(&record, sent.command, tx).await,
        };
        let may_run =
            |declared: &ActionDeclaration| self.may_run(tx.asker, &record, declared).is_ok();
        let reader = Reader {
            app: &record.app,
            tx,
            may_run: &may_run,
            // Where it was sent from is only known from the form as drawn.
            own_screen: false,
        };
        let (declared, command) = own_call(sent.command, Given::Fixed, &reader)?;
        let fields = named(asked(declared, &command, tx)?);
        let mut form = as_drawn.unwrap_or_else(|| {
            let label = label_of(declared, &reader);
            Block::Form {
                title: marked(&label, &reader),
                note: None,
                command,
                fields,
                submit: label,
                error: None,
            }
        });
        let Block::Form { fields, error, .. } = &mut form else {
            return None;
        };
        let said = sent.answer.map(|answer| {
            let words = answer.message.clone();
            words
                .filter(|words| !words.trim().is_empty())
                .unwrap_or_else(|| tx.t("action.call_failed"))
        });
        for field in fields.iter_mut() {
            let name = field.name.strip_prefix(FIELD_PREFIX).unwrap_or_default();
            field.value = sent.values.get(name).cloned().unwrap_or_default();
            // What chose among the app's own things is kept, when the app
            // could not be asked for them again.
            if let FieldKind::Choice { options } = &mut field.kind {
                if options.is_empty() && is_own_id(&field.value, OPTION_MAX) {
                    options.push(Choice::new(&field.value, &field.value));
                }
            }
            // Nothing was asked of the app yet: the file alone is said.
            if let Some((param, why)) = sent.unsent {
                field.error = (param == name).then(|| why.to_string());
                continue;
            }
            field.error = match sent.answer {
                Some(answer) => said
                    .clone()
                    .filter(|_| answer.param.as_ref().is_some_and(|at| at.as_str() == name)),
                None => declared
                    .params
                    .iter()
                    .find(|param| param.name.as_str() == name)
                    // One that is not asked for has nothing wrong with it.
                    .filter(|param| param.asked_with(sent.arguments, Given::All))
                    .and_then(|param| problem(param, sent.arguments.get(name), tx)),
            };
        }
        let beside = fields.iter().any(|field| field.error.is_some());
        *error = match said {
            Some(said) => (!beside).then_some(said),
            None if beside => Some(tx.t("pool.form_errors")),
            None => return None,
        };
        Some(Screen {
            module: self.module_of(record.app.manifest.app.section.as_str()),
            title: reader.name().to_string(),
            blocks: vec![form],
        })
    }
}
