//! A form of an app's own action, as the core reads it.

use crate::button::{call, UndeclaredAction};
use paapeos_core::apps::Manifest;
use paapeos_core::presentation::ui::Block;

/// A form that asks a person for the parameters of `action` of `manifest`,
/// some of them filled in with `values`, for a widget that lists `form` in
/// its `blocks`.
///
/// paapeOS writes the fields again from what the manifest declares, asks the
/// question, and puts the app's name before `title` where the form stands
/// among blocks of its own. Of a field it reads only
/// the `value`, the `hint` and the words for each option of a `choice` or a
/// `many`: change those in the block before answering with it. A parameter
/// declared with `when` has a field that says when it is asked for, and the
/// value of a `many` is one text, such as `"mon,fri"`. What the person must not
/// change goes in the command's `arguments`, and is then no field. paapeOS
/// drops the form of an action declared with `danger`, and for whoever may
/// not run the action; `paapeos app check` says which and why.
///
/// # Errors
///
/// [`UndeclaredAction`] when the manifest does not declare `action`.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::ui::Block;
/// use paapeos_app_sdk::{form, Manifest};
///
/// let manifest = Manifest::from_toml(
///     r#"
/// manifest_version = 1
///
/// [app]
/// id = "plants"
/// version = "1.0.0"
/// name = "Plants"
/// section = "home"
/// icon = "home"
/// levels = ["screen", "actions"]
///
/// [entry]
/// kind = "http"
/// protocol = "paapeos-app/1"
///
/// [[widgets]]
/// id = "plants"
/// placement = "section"
/// title = "Plants"
/// screen = "plants"
/// blocks = ["table", "form"]
///
/// [[actions]]
/// id = "add"
/// label = "Add a plant"
/// role = "operator"
/// confirm = "Add it?"
/// audit = { verb = "plant.add" }
///
/// [[actions.params]]
/// name = "name"
/// type = "string"
///
/// [[actions.params]]
/// name = "days"
/// type = "integer"
/// label = "Days between waterings"
/// "#,
/// )?;
/// let Block::Form { fields, .. } = form(&manifest, "add", "A new plant", [("days", "7")])?
/// else {
///     unreachable!()
/// };
/// assert_eq!(fields[0].name, "name");
/// assert_eq!(fields[1].label, "Days between waterings");
/// assert_eq!(fields[1].value, "7");
/// assert!(form(&manifest, "burn", "", [("", ""); 0]).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn form<K: AsRef<str>, V: Into<String>>(
    manifest: &Manifest,
    action: &str,
    title: impl Into<String>,
    values: impl IntoIterator<Item = (K, V)>,
) -> Result<Block, UndeclaredAction> {
    let (declared, command) = call(manifest, action, serde_json::Map::new())?;
    let mut fields: Vec<_> = declared
        .params
        .iter()
        .filter_map(|param| param.field("en", ["yes", "no"]))
        .collect();
    for (name, value) in values {
        if let Some(field) = fields.iter_mut().find(|field| field.name == name.as_ref()) {
            field.value = value.into();
        }
    }
    Ok(Block::Form {
        title: title.into(),
        note: None,
        command,
        fields,
        submit: declared.label.clone(),
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::form;
    use paapeos_core::apps::Manifest;
    use paapeos_core::presentation::ui::{Block, FieldKind};

    const TASKS: &str = r#"
manifest_version = 1

[app]
id = "tasks"
version = "1.0.0"
name = "Tasks"
section = "home"
icon = "home"
levels = ["screen", "actions"]

[entry]
kind = "http"
protocol = "paapeos-app/1"

[[widgets]]
id = "tasks"
placement = "section"
title = "Tasks"
screen = "tasks"
blocks = ["table", "form"]

[[actions]]
id = "add"
label = "Add a task"
role = "operator"
confirm = "Add it?"
audit = { verb = "task.add" }

[[actions.params]]
name = "repeat"
type = "choice"
choices = ["never", "weekly"]

[[actions.params]]
name = "days"
type = "many"
choices = ["mon", "wed", "fri"]
when = { param = "repeat", is = ["weekly"] }
"#;

    #[test]
    fn a_form_says_when_a_field_is_asked_for_as_the_manifest_does() {
        let manifest = Manifest::from_toml(TASKS).unwrap();
        let form = form(&manifest, "add", "A new task", [("days", "mon,fri")]).unwrap();
        let Block::Form { fields, .. } = &form else {
            panic!("a form: {form:?}")
        };
        assert_eq!(fields[0].when, None);
        assert!(matches!(&fields[1].kind, FieldKind::Many { options } if options.len() == 3));
        assert_eq!(fields[1].value, "mon,fri");
        // As the app answers it: the member is there for one, and left out
        // for the other.
        let written = serde_json::to_value(&form).unwrap();
        assert_eq!(
            written["fields"][1]["when"],
            serde_json::json!({ "field": "repeat", "is": ["weekly"] })
        );
        assert!(written["fields"][0].get("when").is_none());
        assert_eq!(written["fields"][1]["kind"]["type"], "many");
    }
}
