//! Presentation: what turns domain values into something a person reads.
//!
//! Everything here depends on the domain ([`crate::model`] and friends); the
//! domain never depends on anything here. Front ends that draw their own
//! interface from the raw model can ignore this module entirely.
//!
//! - [`ui`]: the screen contract, generic blocks already translated.
//! - [`i18n`]: languages, the embedded translations and [`i18n::TextKey`].
//! - [`format`](mod@format): numbers, sizes and dates written for a language.

pub mod format;
pub mod i18n;
pub mod ui;
