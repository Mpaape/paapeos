//! A button of an app's own action, as the core keeps it.

use paapeos_core::apps::{app_action_id, ActionDeclaration, Manifest};
use paapeos_core::presentation::ui::{Cell, Command};
use serde_json::{Map, Value};
use std::fmt;

/// The manifest declares no action with this id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndeclaredAction(pub String);

impl fmt::Display for UndeclaredAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the manifest declares no action \"{}\"", self.0)
    }
}

impl std::error::Error for UndeclaredAction {}

impl From<UndeclaredAction> for crate::AppError {
    fn from(error: UndeclaredAction) -> crate::AppError {
        crate::AppError::Failed(error.to_string())
    }
}

/// A button, for a cell of a table, that runs `action` of `manifest` with
/// these arguments.
///
/// Its label is the one the manifest declares, and paapeOS asks the question:
/// neither is the screen's to say. Put what the button is about in the row's
/// other cells. paapeOS drops the button for whoever may not run the action,
/// and when an argument is not declared, is not within its bounds or is
/// missing; `paapeos app check` says which and why.
///
/// # Errors
///
/// [`UndeclaredAction`] when the manifest does not declare `action`.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::ui::Cell;
/// use paapeos_app_sdk::{button, Manifest};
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
/// levels = ["actions"]
///
/// [entry]
/// kind = "http"
/// protocol = "paapeos-app/1"
///
/// [[actions]]
/// id = "water"
/// label = "Water"
/// role = "operator"
/// confirm = "Water the {plant}?"
/// audit = { verb = "plant.water" }
///
/// [[actions.params]]
/// name = "plant"
/// type = "string"
/// "#,
/// )?;
/// let row = vec![Cell::text("Fern"), button(&manifest, "water", [("plant", "fern")])?];
/// assert!(matches!(&row[1], Cell::Command { label, .. } if label == "Water"));
/// assert!(button(&manifest, "burn", [("plant", "fern")]).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// An action without parameters takes `serde_json::Map::new()`.
pub fn button<K: Into<String>, V: Into<Value>>(
    manifest: &Manifest,
    action: &str,
    arguments: impl IntoIterator<Item = (K, V)>,
) -> Result<Cell, UndeclaredAction> {
    let arguments = arguments
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    let (declared, command) = call(manifest, action, arguments)?;
    Ok(Cell::Command {
        label: declared.label.clone(),
        command,
    })
}

/// The call of `action` with these arguments, and its declaration.
pub(crate) fn call<'a>(
    manifest: &'a Manifest,
    action: &str,
    arguments: Map<String, Value>,
) -> Result<(&'a ActionDeclaration, Command), UndeclaredAction> {
    let declared = manifest
        .action(action)
        .ok_or_else(|| UndeclaredAction(action.to_string()))?;
    let command = Command::Call {
        action: app_action_id(manifest.app.id.as_str(), declared.id.as_str()),
        arguments,
        confirm: None,
        // The server says it, from the manifest.
        danger: false,
        then: None,
    };
    Ok((declared, command))
}
