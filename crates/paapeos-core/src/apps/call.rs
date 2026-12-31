//! What an app may ask for from its own screens: one of the actions its
//! manifest declares, with arguments that match their declaration. The core
//! reads an app's screen with this, and `paapeos app check` tells an author
//! what the core would drop with the same answer (ADR 65).

use super::exact::{self, Decimal};
use super::{ActionDeclaration, LocalId, Manifest, Param, ParamKind};
use crate::presentation::ui::{Choice, Command, Field, FieldKind, FieldWhen, Picture};
use crate::sections::is_hidden_format;
use serde_json::{Map, Value};
use std::fmt;

/// The most blocks of an app's screen that are read.
pub const BLOCKS_MAX: usize = 32;
/// The most buttons an app's screen keeps.
pub const BUTTONS_MAX: usize = 64;
/// The most rows a table of an app keeps.
pub const ROWS_MAX: usize = 200;
/// The most columns a table of an app keeps.
pub const COLUMNS_MAX: usize = 16;
/// The most forms an app's screen keeps.
pub const FORMS_MAX: usize = 4;
/// What the core writes before a parameter's name to name its field in a
/// form of an app, so that no field has a name a front end uses for itself
/// (`command`, `csrf`, `dry_run`).
pub const FIELD_PREFIX: &str = "p.";
/// The most bytes of the value of a choice an app offers, and of any name it
/// gives a thing it shows.
pub const OPTION_MAX: usize = 64;
/// The most bytes of the handle an app gives a file it was sent.
pub const HANDLE_MAX: usize = 128;
/// The most choices an app offers for one parameter.
pub const OPTIONS_MAX: usize = 32;

/// The catalog id of the action `action` of the app `app`.
#[must_use]
pub fn app_action_id(app: &str, action: &str) -> String {
    format!("app.{app}.{action}")
}

/// Whether `id` is of the action of an app, and not of the core.
#[must_use]
pub fn is_app_action(id: &str) -> bool {
    id.starts_with("app.")
}

/// Which parameters are given: all of them, or only those a screen fixes,
/// while a form's fields bring the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    /// A required one that is missing is a problem.
    All,
    /// A required one may still be missing.
    Fixed,
}

/// What is wrong with an action's parameters; each names the parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamProblem {
    /// The action declares no such parameter.
    Undeclared(String),
    /// It is required and was not given.
    Missing(String),
    /// Its value is not of its type or not within its bounds.
    NotValid(String),
}

impl ParamProblem {
    /// The parameter's name, as it was sent.
    #[must_use]
    pub fn param(&self) -> &str {
        match self {
            ParamProblem::Undeclared(name)
            | ParamProblem::Missing(name)
            | ParamProblem::NotValid(name) => name,
        }
    }
}

impl fmt::Display for ParamProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParamProblem::Undeclared(name) => {
                write!(f, "the action has no parameter \"{name}\"")
            }
            ParamProblem::Missing(name) => write!(f, "{name} is required"),
            ParamProblem::NotValid(name) => {
                write!(f, "{name} is not a valid value for its type")
            }
        }
    }
}

/// Why a command on an app's screen is not one of the app's own actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOwnCall {
    /// It does not call an action of the catalog.
    NotACall,
    /// It names something that is not an action of this manifest: a native
    /// action, another app's, or one that was never declared.
    Undeclared(String),
    /// Its arguments do not match their declaration.
    Param(ParamProblem),
    /// This argument holds a character a person cannot see.
    Unseen(String),
}

impl fmt::Display for NotOwnCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotOwnCall::NotACall => {
                f.write_str("it is not a call of an action: an app may only name its own")
            }
            NotOwnCall::Undeclared(id) => {
                write!(f, "\"{id}\" is not an action this manifest declares")
            }
            NotOwnCall::Param(problem) => problem.fmt(f),
            NotOwnCall::Unseen(name) => {
                write!(f, "{name} holds a character that cannot be seen")
            }
        }
    }
}

/// Why a day or an exact number is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactProblem {
    /// It is not a day that exists, or not a number with as many places.
    Form,
    /// It is before the first value or past the last.
    Outside,
    /// It is between two steps.
    Step,
}

/// Whether `text` has the form of a name an app gives a thing of its own:
/// one to `max` letters, digits, `_`, `.` and `-`, and not `.` or `..`, which
/// are steps in a path and name nothing.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::is_own_id;
///
/// assert!(is_own_id("cover-7", 64));
/// assert!(!is_own_id("../etc", 64));
/// assert!(!is_own_id("..", 64));
/// assert!(!is_own_id("", 64));
/// ```
#[must_use]
pub fn is_own_id(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.len())
        && !matches!(text, "." | "..")
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

impl Param {
    /// What is wrong with `text` as a value of a `date`, a `decimal` or an
    /// `amount`; `None` for one it takes, and for any other type.
    #[must_use]
    pub fn exact_problem(&self, text: &str) -> Option<ExactProblem> {
        fn within<T: PartialOrd>(value: &T, from: Option<T>, to: Option<T>) -> bool {
            from.is_none_or(|from| *value >= from) && to.is_none_or(|to| *value <= to)
        }
        let (from, to) = (self.from.as_deref(), self.to.as_deref());
        if self.kind == ParamKind::Date {
            return match exact::date(text) {
                None => Some(ExactProblem::Form),
                Some(day)
                    if !within(&day, from.and_then(exact::date), to.and_then(exact::date)) =>
                {
                    Some(ExactProblem::Outside)
                }
                Some(_) => None,
            };
        }
        if !self.kind.is_exact() {
            return None;
        }
        let read = |text: &str| Decimal::read(text, self.places());
        let Some(value) = read(text) else {
            return Some(ExactProblem::Form);
        };
        let start = from.and_then(read);
        if !within(&value, start.clone(), to.and_then(read)) {
            return Some(ExactProblem::Outside);
        }
        let step = self.step.as_deref().and_then(read);
        step.is_some_and(|step| !value.on_step(start.as_ref(), &step))
            .then_some(ExactProblem::Step)
    }

    /// What `text` chooses of a `many`: the choices it names, in the declared
    /// order with a comma between them. `None` when it names none, one that
    /// is not declared or one twice, and for any other type.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::apps::Param;
    ///
    /// let days: Param = serde_json::from_value(serde_json::json!({
    ///     "name": "days", "type": "many", "choices": ["mon", "wed", "fri"]
    /// }))?;
    /// assert_eq!(days.chosen("fri,mon").as_deref(), Some("mon,fri"));
    /// assert_eq!(days.chosen("mon,mon"), None);
    /// assert_eq!(days.chosen("sun"), None);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    #[must_use]
    pub fn chosen(&self, text: &str) -> Option<String> {
        if self.kind != ParamKind::Many {
            return None;
        }
        let named: Vec<&str> = text.split(',').collect();
        let declared = |name: &&str| self.choices.iter().any(|c| c.as_str() == *name);
        let twice = (1..named.len()).any(|at| named[..at].contains(&named[at]));
        if twice || !named.iter().all(declared) {
            return None;
        }
        let kept: Vec<&str> = self.choices.iter().map(LocalId::as_str).collect();
        let kept: Vec<&str> = kept.into_iter().filter(|c| named.contains(c)).collect();
        Some(kept.join(","))
    }

    /// Whether it is asked for with `given` as the values of the parameters
    /// declared before it: always without a `when`, and with one while the
    /// parameter it names has one of its values. With [`Given::Fixed`] a
    /// value that is not there yet may still come.
    #[must_use]
    pub fn asked_with(&self, given: &Map<String, Value>, which: Given) -> bool {
        let Some(when) = &self.when else {
            return true;
        };
        match given.get(when.param.as_str()) {
            Some(value) => when.holds(value),
            None => which == Given::Fixed,
        }
    }

    /// Whether `value` is of its type and within its bounds. What an app
    /// names itself, a file it was sent or a choice it offered, is checked
    /// for its form only: the app knows whose it is.
    #[must_use]
    pub fn accepts(&self, value: &Value) -> bool {
        match self.kind {
            ParamKind::Date | ParamKind::Decimal | ParamKind::Amount => value
                .as_str()
                .is_some_and(|text| self.exact_problem(text).is_none()),
            ParamKind::Photo | ParamKind::File => value
                .as_str()
                .is_some_and(|handle| is_own_id(handle, HANDLE_MAX)),
            ParamKind::Choice if self.offers_options() => value
                .as_str()
                .is_some_and(|value| is_own_id(value, OPTION_MAX)),
            ParamKind::String => value.as_str().is_some_and(|text| {
                text.chars().count() <= self.max_length() as usize
                    && !text.chars().any(char::is_control)
            }),
            ParamKind::Integer => value.as_i64().is_some_and(|number| {
                self.minimum.is_none_or(|min| number >= min)
                    && self.maximum.is_none_or(|max| number <= max)
            }),
            ParamKind::Boolean => value.is_boolean(),
            ParamKind::Choice => value
                .as_str()
                .is_some_and(|text| self.choices.iter().any(|c| c.as_str() == text)),
            ParamKind::Many => value
                .as_str()
                .is_some_and(|text| self.chosen(text).is_some()),
            // An installed manifest never has one: validation refuses it.
            ParamKind::Object | ParamKind::Unknown => false,
        }
    }

    /// The empty field that asks for it, called as the parameter is, labelled
    /// in the language `lang`; `yes` and `no` are the words of a boolean.
    /// It says when it is shown, as the parameter does. `None` when no field
    /// can ask for it.
    #[must_use]
    pub fn field(&self, lang: &str, [yes, no]: [&str; 2]) -> Option<Field> {
        let bound = |bound: Option<i64>| bound.map(u64::try_from).transpose();
        let options = || -> Vec<Choice> {
            let choices = self.choices.iter();
            choices
                .map(|choice| Choice::new(choice.as_str(), choice.as_str()))
                .collect()
        };
        let kind = match self.kind {
            ParamKind::String => FieldKind::Text,
            ParamKind::Integer => match (bound(self.minimum), bound(self.maximum)) {
                (Ok(min), Ok(max)) => FieldKind::Number { min, max },
                // A number field has no bound below zero.
                _ => FieldKind::Text,
            },
            ParamKind::Boolean => FieldKind::Choice {
                options: vec![Choice::new("true", yes), Choice::new("false", no)],
            },
            ParamKind::Choice => FieldKind::Choice { options: options() },
            ParamKind::Many => FieldKind::Many { options: options() },
            ParamKind::Date => FieldKind::Date {
                min: self.from.clone(),
                max: self.to.clone(),
            },
            ParamKind::Decimal => FieldKind::Decimal {
                min: self.from.clone(),
                max: self.to.clone(),
                places: self.places(),
                step: self.step.clone(),
                unit: self.unit.clone(),
            },
            ParamKind::Amount => FieldKind::Amount {
                currency: self.currency.clone().unwrap_or_default(),
                min: self.from.clone(),
                max: self.to.clone(),
                places: self.places(),
            },
            ParamKind::Photo | ParamKind::File => FieldKind::File {
                kinds: self.takes().to_vec(),
                max_bytes: self.max_bytes(),
                camera: self.kind == ParamKind::Photo,
            },
            ParamKind::Object | ParamKind::Unknown => return None,
        };
        let name = self.name.as_str();
        let label = self
            .labels
            .pick(self.label.as_deref().unwrap_or(name), lang);
        let mut field = Field::new(name, label, kind);
        field.required = self.required;
        field.when = self.when.as_ref().map(|when| FieldWhen {
            field: when.param.to_string(),
            is: when.is.iter().map(ToString::to_string).collect(),
        });
        Some(field)
    }
}

impl Picture {
    /// The picture an app calls `id`, with `alt` saying what it shows.
    #[must_use]
    pub fn of_app(id: impl Into<String>, alt: impl Into<String>) -> Picture {
        Picture {
            id: Some(id.into()),
            path: None,
            alt: alt.into(),
            private: false,
        }
    }

    /// The same, drawn covered until the person asks for it.
    #[must_use]
    pub fn private(self) -> Picture {
        Picture {
            private: true,
            ..self
        }
    }
}

impl ActionDeclaration {
    /// `given`, checked against the declaration: no name it does not
    /// declare, each value of its type and within its bounds and, for
    /// [`Given::All`], every required one. A `null` is one not given. A
    /// parameter that is [not asked for](Param::asked_with) is dropped, whatever
    /// was given, and is not required; what a `many` chooses comes out in the
    /// declared order.
    ///
    /// # Errors
    ///
    /// The first [`ParamProblem`].
    pub fn check_params(
        &self,
        mut given: Map<String, Value>,
        which: Given,
    ) -> Result<Map<String, Value>, ParamProblem> {
        if let Some(unknown) = given
            .keys()
            .find(|name| !self.params.iter().any(|p| p.name.as_str() == **name))
        {
            return Err(ParamProblem::Undeclared(unknown.clone()));
        }
        let mut checked = Map::new();
        for param in &self.params {
            let name = param.name.as_str();
            let value = given.remove(name).filter(|value| !value.is_null());
            if !param.asked_with(&checked, which) {
                continue;
            }
            let Some(value) = value else {
                if param.required && which == Given::All {
                    return Err(ParamProblem::Missing(name.to_string()));
                }
                continue;
            };
            if !param.accepts(&value) {
                return Err(ParamProblem::NotValid(name.to_string()));
            }
            let ordered = value.as_str().and_then(|text| param.chosen(text));
            checked.insert(name.to_string(), ordered.map_or(value, Value::from));
        }
        Ok(checked)
    }

    /// Whether it runs without a question: an action for members about the
    /// caller's own data, not dangerous, whose [`undo`](Self::undo) `granted`
    /// says was granted too.
    #[must_use]
    pub fn at_one_tap(&self, granted: impl Fn(&LocalId) -> bool) -> bool {
        self.for_members()
            && self.personal
            && !self.danger
            && self.undo.as_ref().is_some_and(granted)
    }
}

impl Manifest {
    /// The action of this manifest that `command` calls, and its arguments
    /// as declared. Who may run it is for the core to say, and so are the
    /// words of a button: nothing else of the command is read.
    ///
    /// # Errors
    ///
    /// [`NotOwnCall`]: the core drops such a command.
    pub fn own_call(
        &self,
        command: &Command,
        which: Given,
    ) -> Result<(&ActionDeclaration, Map<String, Value>), NotOwnCall> {
        let Command::Call {
            action, arguments, ..
        } = command
        else {
            return Err(NotOwnCall::NotACall);
        };
        let app = self.app.id.as_str();
        let declared = self
            .actions
            .iter()
            .find(|declared| *action == app_action_id(app, declared.id.as_str()))
            .ok_or_else(|| NotOwnCall::Undeclared(action.clone()))?;
        let arguments = declared
            .check_params(arguments.clone(), which)
            .map_err(NotOwnCall::Param)?;
        // Changing the value could make it name another thing.
        if let Some((name, _)) = arguments.iter().find(|(_, value)| {
            value
                .as_str()
                .is_some_and(|text| text.chars().any(is_hidden_format))
        }) {
            return Err(NotOwnCall::Unseen(name.clone()));
        }
        Ok((declared, arguments))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> Manifest {
        Manifest::from_toml(include_str!("manifest/fixtures/http.toml")).unwrap()
    }

    fn call(id: &str, arguments: Value) -> Command {
        serde_json::from_value(json!({ "action": "call", "id": id, "arguments": arguments }))
            .unwrap()
    }

    #[test]
    fn only_a_declared_action_of_the_same_app_is_its_own() {
        let manifest = manifest();
        let own = |command: &Command| {
            manifest
                .own_call(command, Given::All)
                .map(|(declared, arguments)| (declared.id.to_string(), arguments))
        };
        let paid = own(&call(
            "app.personal-finance.mark_paid",
            json!({ "bill": "power" }),
        ))
        .unwrap();
        assert_eq!(paid.0, "mark_paid");
        assert_eq!(Value::Object(paid.1), json!({ "bill": "power" }));
        for id in [
            "app.other.mark_paid",
            "app.personal-finance.fly",
            "app.personal-finance.mark_paid.x",
            "app.personal-finance.",
            "mark_paid",
            "restart_workload",
            "",
        ] {
            assert_eq!(
                own(&call(id, json!({ "bill": "power" }))),
                Err(NotOwnCall::Undeclared(id.into()))
            );
        }
        assert_eq!(own(&Command::SubmitTask), Err(NotOwnCall::NotACall));
        assert_eq!(own(&Command::Unknown), Err(NotOwnCall::NotACall));
    }

    #[test]
    fn arguments_match_their_declaration_or_the_call_is_dropped() {
        let manifest = manifest();
        let problem = |action: &str, arguments: Value, which| {
            manifest
                .own_call(
                    &call(&format!("app.personal-finance.{action}"), arguments),
                    which,
                )
                .unwrap_err()
        };
        let missing = NotOwnCall::Param(ParamProblem::Missing("bill".into()));
        let not_valid = |name: &str| NotOwnCall::Param(ParamProblem::NotValid(name.into()));
        assert_eq!(problem("mark_paid", json!({}), Given::All), missing);
        assert_eq!(
            problem("mark_paid", json!({ "bill": null }), Given::All),
            missing
        );
        for bad in [
            json!("x".repeat(65)),
            json!("a\nb"),
            json!(3),
            json!(["power"]),
            json!({ "id": "power" }),
        ] {
            for which in [Given::All, Given::Fixed] {
                assert_eq!(
                    problem("mark_paid", json!({ "bill": bad }), which),
                    not_valid("bill")
                );
            }
        }
        assert_eq!(
            problem("archive", json!({ "month": "next" }), Given::All),
            not_valid("month")
        );
        assert_eq!(
            problem(
                "mark_paid",
                json!({ "bill": "a", "force": true }),
                Given::All
            ),
            NotOwnCall::Param(ParamProblem::Undeclared("force".into()))
        );
        assert_eq!(
            problem("mark_paid", json!({ "bill": "a\u{202E}b" }), Given::All),
            NotOwnCall::Unseen("bill".into())
        );
        // A form's fields bring the rest.
        let some = call("app.personal-finance.archive", json!({ "note": "n" }));
        assert!(manifest.own_call(&some, Given::All).is_err());
        assert!(manifest.own_call(&some, Given::Fixed).is_ok());
    }

    fn param(keys: &str) -> Param {
        toml::from_str(&format!("name = \"it\"\n{keys}")).unwrap()
    }

    #[test]
    fn a_day_and_a_number_are_text_within_their_bounds_and_on_their_step() {
        let day = param("type = \"date\"\nfrom = \"2027-01-01\"\nto = \"2027-12-31\"");
        assert!(day.accepts(&json!("2027-01-01")) && day.accepts(&json!("2027-12-31")));
        assert_eq!(day.exact_problem("2027-02-30"), Some(ExactProblem::Form));
        assert_eq!(day.exact_problem("2028-01-01"), Some(ExactProblem::Outside));
        assert!(!day.accepts(&json!(20270101)));

        let weight =
            param("type = \"decimal\"\nfrom = \"30.5\"\nto = \"250\"\nplaces = 1\nstep = \"0.5\"");
        for good in ["30.5", "70", "70.0", "250.0"] {
            assert!(weight.accepts(&json!(good)), "{good}");
        }
        assert_eq!(weight.exact_problem("70.25"), Some(ExactProblem::Form));
        assert_eq!(weight.exact_problem("70,5"), Some(ExactProblem::Form));
        assert_eq!(weight.exact_problem("30"), Some(ExactProblem::Outside));
        assert_eq!(weight.exact_problem("70.2"), Some(ExactProblem::Step));
        assert!(!weight.accepts(&json!(70.5)) && !weight.accepts(&json!(70)));

        let price = param("type = \"amount\"\ncurrency = \"EUR\"");
        assert!(price.accepts(&json!("12")) && price.accepts(&json!("-12.34")));
        assert!(!price.accepts(&json!("12.345")) && !price.accepts(&json!(12)));
    }

    #[test]
    fn several_of_a_few_are_one_text_in_the_declared_order() {
        let days = param("type = \"many\"\nchoices = [\"mon\", \"wed\", \"fri\"]");
        for good in ["mon", "fri,mon", "mon,wed,fri"] {
            assert!(days.accepts(&json!(good)), "{good}");
        }
        assert_eq!(days.chosen("fri,mon").as_deref(), Some("mon,fri"));
        for bad in [
            json!(""),
            json!("sun"),
            json!("mon,mon"),
            json!("mon, wed"),
            json!("mon,"),
            json!(["mon"]),
            json!(1),
        ] {
            assert!(!days.accepts(&bad), "{bad}");
        }
        // One of a few is not several.
        let one = param("type = \"choice\"\nchoices = [\"mon\", \"wed\"]");
        assert_eq!(one.chosen("mon"), None);
        assert!(!one.accepts(&json!("mon,wed")));
        let FieldKind::Many { options } = days.field("en", ["Yes", "No"]).unwrap().kind else {
            panic!("a field of several")
        };
        let values: Vec<&str> = options.iter().map(|one| one.value.as_str()).collect();
        assert_eq!(values, ["mon", "wed", "fri"]);
    }

    #[test]
    fn what_is_not_asked_for_is_dropped_and_is_not_required() {
        let text = format!(
            "{}\n[[actions]]\nid = \"plan\"\nlabel = \"Plan\"\nrole = \"member\"\nconfirm = \"Sure?\"\naudit = {{ verb = \"plan\" }}\n\n[[actions.params]]\nname = \"repeat\"\ntype = \"choice\"\nchoices = [\"never\", \"weekly\"]\n\n[[actions.params]]\nname = \"days\"\ntype = \"many\"\nchoices = [\"mon\", \"wed\", \"fri\"]\nwhen = {{ param = \"repeat\", is = [\"weekly\"] }}\n",
            include_str!("manifest/fixtures/http.toml")
        );
        let manifest = Manifest::from_toml(&text).unwrap();
        let plan = manifest.action("plan").unwrap();
        let check = |given: Value, which| {
            plan.check_params(given.as_object().cloned().unwrap_or_default(), which)
                .map(Value::Object)
        };
        // While it is asked for it is required, checked and put in order.
        assert_eq!(
            check(json!({ "repeat": "weekly" }), Given::All),
            Err(ParamProblem::Missing("days".into()))
        );
        assert_eq!(
            check(json!({ "repeat": "weekly", "days": "sun" }), Given::All),
            Err(ParamProblem::NotValid("days".into()))
        );
        assert_eq!(
            check(json!({ "repeat": "weekly", "days": "fri,mon" }), Given::All),
            Ok(json!({ "repeat": "weekly", "days": "mon,fri" }))
        );
        // While it is not, whatever was sent is dropped.
        for days in [
            json!(null),
            json!("mon"),
            json!("anything at all"),
            json!(7),
        ] {
            assert_eq!(
                check(json!({ "repeat": "never", "days": days }), Given::All),
                Ok(json!({ "repeat": "never" })),
                "{days}"
            );
        }
        // What a form still asks for may come: until then a fixed value stays.
        assert_eq!(
            check(json!({ "days": "mon" }), Given::Fixed),
            Ok(json!({ "days": "mon" }))
        );
        assert_eq!(
            check(json!({ "repeat": "never", "days": "mon" }), Given::Fixed),
            Ok(json!({ "repeat": "never" }))
        );
        // The field says the same as the parameter.
        let field = plan.params[1].field("en", ["Yes", "No"]).unwrap();
        let when = FieldWhen {
            field: "repeat".into(),
            is: vec!["weekly".into()],
        };
        assert_eq!((field.when, field.required), (Some(when), true));
        assert_eq!(
            plan.params[0].field("en", ["Yes", "No"]).unwrap().when,
            None
        );
    }

    #[test]
    fn what_an_app_names_itself_is_checked_for_its_form() {
        for (keys, max) in [
            ("type = \"choice\"\noptions = \"app\"", OPTION_MAX),
            ("type = \"photo\"", HANDLE_MAX),
            ("type = \"file\"\nkinds = [\"pdf\"]", HANDLE_MAX),
        ] {
            let param = param(keys);
            assert!(param.accepts(&json!("Cover_7.a-b")), "{keys}");
            assert!(param.accepts(&json!("x".repeat(max))), "{keys}");
            for bad in [
                "",
                "a/b",
                ".",
                "..",
                "a b",
                "\u{e9}",
                "a\u{202e}b",
                &"x".repeat(max + 1),
            ] {
                assert!(!param.accepts(&json!(bad)), "{keys}: {bad}");
            }
            assert!(!param.accepts(&json!(7)), "{keys}");
        }
    }

    #[test]
    fn a_field_says_what_its_parameter_takes() {
        let field = |keys: &str| param(keys).field("en", ["Yes", "No"]).unwrap().kind;
        assert_eq!(
            field("type = \"decimal\"\nto = \"600\"\nstep = \"5\"\nunit = \"min\""),
            FieldKind::Decimal {
                min: None,
                max: Some("600".into()),
                places: 2,
                step: Some("5".into()),
                unit: Some("min".into()),
            }
        );
        assert_eq!(
            field("type = \"photo\"\nmax_megabytes = 2"),
            FieldKind::File {
                kinds: vec![crate::presentation::ui::FileKind::Image],
                max_bytes: 2 * 1024 * 1024,
                camera: true,
            }
        );
    }
}
