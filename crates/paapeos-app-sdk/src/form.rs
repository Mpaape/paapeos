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
/// the `value`, the `hint` and the words for each option of a `choice`: change
/// those in the block before answering with it. What the person must not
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
