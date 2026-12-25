//! The screens of the app's own, as places (ADR 87): a target that opens one,
//! and the one main button of a screen.

use paapeos_core::apps::Manifest;
use paapeos_core::presentation::ui::{Block, Command, Target};
use std::fmt;

/// The manifest declares no widget with this id and `placement = "screen"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndeclaredScreen(pub String);

impl fmt::Display for UndeclaredScreen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the manifest declares no widget \"{}\" with placement = \"screen\"",
            self.0
        )
    }
}

impl std::error::Error for UndeclaredScreen {}

impl From<UndeclaredScreen> for crate::AppError {
    fn from(error: UndeclaredScreen) -> crate::AppError {
        crate::AppError::Failed(error.to_string())
    }
}

/// Where the widget `screen` of `manifest` opens: for a card's `target`, an
/// `open` cell or the `then` of a button. Whoever may see the app may open
/// it, and paapeOS drops a target of anything else.
///
/// # Errors
///
/// [`UndeclaredScreen`] when the manifest does not declare it, or places it
/// elsewhere.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::ui::{Card, Target};
/// use paapeos_app_sdk::{place, place_of, Manifest};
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
/// levels = ["screen"]
/// places = ["all"]
///
/// [entry]
/// kind = "http"
/// protocol = "paapeos-app/1"
///
/// [[widgets]]
/// id = "all"
/// placement = "screen"
/// title = "All"
/// screen = "all"
/// blocks = ["cards"]
///
/// [[widgets]]
/// id = "one"
/// placement = "screen"
/// title = "Plant"
/// screen = "one"
/// blocks = ["table"]
/// "#,
/// )?;
/// // A row that opens the detail of one plant.
/// let row = Card {
///     title: "Fern".into(),
///     target: Some(place_of(&manifest, "one", "fern")?),
///     ..Card::default()
/// };
/// assert!(matches!(row.target, Some(Target::AppScreen { item: Some(item), .. }) if item == "fern"));
/// assert!(place(&manifest, "all").is_ok());
/// assert!(place(&manifest, "garden").is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn place(manifest: &Manifest, screen: &str) -> Result<Target, UndeclaredScreen> {
    target(manifest, screen, None)
}

/// As [`place()`], about one thing of a list: the app is asked for `screen`
/// with this `item` ([`App::screen_item`](crate::App::screen_item)). An item
/// has from 1 to 64 letters, digits, `_`, `.` and `-`; paapeOS drops any
/// other, and `paapeos app check` says so.
///
/// # Errors
///
/// As [`place()`].
///
/// # Examples
///
/// See [`place()`].
pub fn place_of(
    manifest: &Manifest,
    screen: &str,
    item: impl Into<String>,
) -> Result<Target, UndeclaredScreen> {
    target(manifest, screen, Some(item.into()))
}

fn target(
    manifest: &Manifest,
    screen: &str,
    item: Option<String>,
) -> Result<Target, UndeclaredScreen> {
    let widget = manifest
        .place(screen)
        .ok_or_else(|| UndeclaredScreen(screen.to_string()))?;
    Ok(Target::AppScreen {
        app: manifest.app.id.to_string(),
        screen: widget.id.to_string(),
        item,
    })
}

/// `form` as the main button of the screen, at most one a screen: paapeOS
/// keeps it in reach. The two blocks go one after the other, where the form
/// would stand. A form without fields is the button alone.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::ui::Block;
/// use paapeos_app_sdk::{form, main_button, Manifest};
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
/// label = "Water the plants"
/// role = "operator"
/// confirm = "Water them?"
/// audit = { verb = "plant.water" }
/// "#,
/// )?;
/// let [mark, button] = main_button(form(&manifest, "water", "", [("", ""); 0])?);
/// assert_eq!(mark, Block::Main);
/// assert!(matches!(button, Block::Form { .. }));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn main_button(form: Block) -> [Block; 2] {
    [Block::Main, form]
}

/// The main button of the screen, when it opens the widget `screen` of
/// `manifest`: paapeOS writes that widget's title on it.
///
/// # Errors
///
/// As [`place()`].
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::ui::{Block, Command};
/// use paapeos_app_sdk::{main_opens, Manifest};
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
/// levels = ["screen"]
///
/// [entry]
/// kind = "http"
/// protocol = "paapeos-app/1"
///
/// [[widgets]]
/// id = "season"
/// placement = "screen"
/// title = "Plan the season"
/// screen = "season"
/// blocks = ["form"]
/// "#,
/// )?;
/// let [_, button] = main_opens(&manifest, "season")?;
/// assert!(matches!(button, Block::Form { command: Command::Open { .. }, .. }));
/// assert!(main_opens(&manifest, "garden").is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn main_opens(manifest: &Manifest, screen: &str) -> Result<[Block; 2], UndeclaredScreen> {
    let target = place(manifest, screen)?;
    let title = manifest
        .place(screen)
        .map_or_else(String::new, |widget| widget.title.clone());
    Ok(main_button(Block::Form {
        title: String::new(),
        note: None,
        command: Command::Open {
            target: Box::new(target),
        },
        fields: Vec::new(),
        submit: title,
        error: None,
    }))
}
