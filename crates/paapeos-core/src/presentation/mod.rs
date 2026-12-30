//! Presentation: what turns domain values into something a person reads.
//!
//! Everything here depends on the domain ([`crate::model`] and friends); the
//! domain never depends on anything here. Front ends that draw their own
//! interface from the raw model can ignore this module entirely.
//!
//! - [`ui`]: the screen contract, generic blocks already translated.
//! - [`chart`]: the chart block's cleaning, summary and scale.
//! - [`days`]: the same of the board of days.
//! - [`figure`]: the one picture of a screen, said as data.
//! - [`icons`]: the names of the icons a row may carry.
//! - [`i18n`]: languages, the embedded translations and [`i18n::TextKey`].
//! - [`format`](mod@format): numbers, sizes and dates written for a language.
//! - [`forms`]: what a person types into a form of a screen, read back into
//!   the requests of the API.

pub mod chart;
pub mod days;
pub mod figure;
pub mod format;
pub mod forms;
pub mod i18n;
pub mod icons;
pub mod palette;
pub mod ui;
