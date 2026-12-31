//! The visual shell's own data (ADR 27): theme documents and what each
//! person keeps (their theme, their arrangement of the home screen).
//!
//! Everything here is a value read from untrusted text and checked before
//! it is kept or drawn. The shell draws the API; these are the only things
//! it stores of its own.
//!
//! - [`launcher`]: where a thing stands: every day, the system, the tools.
//! - [`theme`]: the theme document, its validation, the built-in themes,
//!   the glass and the contrast check.
//! - [`prefs`]: a person's choices: theme, own themes, arrangement.

pub mod launcher;
pub mod menu;
pub mod prefs;
pub mod theme;
