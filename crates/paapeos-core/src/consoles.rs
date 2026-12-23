//! Consoles behind a video converter (ADR 61): which profile the converter
//! has loaded, how it draws, and the few commands that change it. The
//! television's own input is named to the person, never switched. An adapter
//! (`paapeos-providers`) fills the port, and the section `games` shows it.

use crate::ports::ProviderResult;
use crate::Section;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// The setting of [`ConverterCommand::from_setting`] that names the output
/// resolution.
pub const RESOLUTION: &str = "resolution";
/// The setting of [`ConverterCommand::from_setting`] that turns scan lines
/// on or off.
pub const SCANLINES: &str = "scanlines";

/// One console, as the owner declared it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Console {
    /// Its id within its converter: `console-` and its place, from 1.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The converter's profile slot that suits it, by the converter's name.
    pub slot: String,
    /// The television's input the converter is on, as the television calls it.
    pub input: String,
}

/// One filter of a converter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    /// Its id, such as `line_filter`.
    pub id: String,
    /// Whether it is on.
    pub on: bool,
}

/// What a converter says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConverterState {
    /// The slot chosen, when the converter names one.
    pub slot: Option<String>,
    /// The output it draws now; `None` while it draws none, as when the
    /// console is off.
    pub resolution: Option<String>,
    /// Whether it draws scan lines.
    pub scanlines: bool,
    /// Its filters.
    pub filters: Vec<Filter>,
}

/// One change of a converter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConverterCommand {
    /// Load the profile of a slot.
    Slot(String),
    /// Draw at an output resolution, one of [`VideoConverter::resolutions`].
    Resolution(String),
    /// Draw scan lines, or stop.
    Scanlines(bool),
    /// Turn a filter on or off, by its id.
    Filter(String, bool),
    /// Go back to what the loaded slot was saved with.
    Restore,
}

impl ConverterCommand {
    /// The command that gives `setting` the value `value`: `resolution` with
    /// a resolution, `scanlines` or a filter's id with `on` or `off`.
    ///
    /// # Errors
    ///
    /// Why the value does not fit the setting. Whether the converter has the
    /// resolution or the filter is not known here.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::consoles::ConverterCommand;
    ///
    /// assert_eq!(
    ///     ConverterCommand::from_setting("scanlines", "on"),
    ///     Ok(ConverterCommand::Scanlines(true))
    /// );
    /// assert!(ConverterCommand::from_setting("scanlines", "1080p").is_err());
    /// ```
    pub fn from_setting(setting: &str, value: &str) -> Result<ConverterCommand, String> {
        if setting == RESOLUTION {
            return Ok(ConverterCommand::Resolution(value.to_string()));
        }
        let on = match value {
            "on" => true,
            "off" => false,
            _ => return Err("the value must be on or off".to_string()),
        };
        Ok(if setting == SCANLINES {
            ConverterCommand::Scanlines(on)
        } else {
            ConverterCommand::Filter(setting.to_string(), on)
        })
    }
}

/// A video converter with consoles connected to it.
#[async_trait]
pub trait VideoConverter: Send + Sync {
    /// The name people read.
    fn name(&self) -> String;
    /// The consoles declared, in the order declared.
    fn consoles(&self) -> Vec<Console>;
    /// The output resolutions it may be told to draw at.
    fn resolutions(&self) -> Vec<String>;
    /// What it says of itself now.
    async fn state(&self) -> ProviderResult<ConverterState>;
    /// Makes one change, and answers once the converter says it is made. An
    /// error may leave the change half made: see
    /// [`put_back`](VideoConverter::put_back).
    async fn apply(&self, command: &ConverterCommand) -> ProviderResult<()>;
    /// Makes the converter again as `kept` says it was, sending only what
    /// differs. An error means it is not known to be so.
    async fn put_back(&self, kept: &ConverterState) -> ProviderResult<()>;
}

/// A console and whether its slot is the one chosen now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConsoleEntry {
    /// The console.
    #[serde(flatten)]
    pub console: Console,
    /// Whether the converter has its slot.
    pub current: bool,
}

/// One converter, as `GET /api/v1/games/consoles` answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConverterEntry {
    /// Its `[[services]]` id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Whether it answered.
    pub reachable: bool,
    /// What it said of itself; without an answer, nothing is on or chosen.
    #[serde(flatten)]
    pub state: ConverterState,
    /// The resolutions it may be told to draw at.
    pub resolutions: Vec<String>,
    /// The consoles declared.
    pub consoles: Vec<ConsoleEntry>,
    /// Whether this caller may change it.
    pub may_act: bool,
    /// Why it did not answer, when it did not.
    pub error: Option<String>,
}

impl ConverterEntry {
    /// The entry of the converter `id`, from what was read of it.
    #[must_use]
    pub fn new(
        id: String,
        converter: &dyn VideoConverter,
        read: Section<ConverterState>,
        may_act: bool,
    ) -> ConverterEntry {
        let (state, error) = match read {
            Section::Ready(state) => (Some(state), None),
            Section::Failed(failure) => (None, Some(failure.message)),
            Section::NotConfigured => (None, None),
        };
        let reachable = state.is_some();
        let state = state.unwrap_or_default();
        let consoles = converter
            .consoles()
            .into_iter()
            .map(|console| ConsoleEntry {
                current: state.slot.as_ref() == Some(&console.slot),
                console,
            })
            .collect();
        ConverterEntry {
            id,
            name: converter.name(),
            reachable,
            state,
            resolutions: converter.resolutions(),
            consoles,
            may_act,
            error,
        }
    }
}

/// Every converter the caller is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConvertersView {
    /// The converters, in the order of the configuration.
    pub converters: Vec<ConverterEntry>,
}
