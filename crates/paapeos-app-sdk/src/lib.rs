//! Write a paapeOS app in Rust.
//!
//! An app is a program of its own that speaks the app protocol
//! `paapeos-app/1` over HTTP (ADR 14). paapeOS asks; the app answers:
//!
//! | Route | The app answers |
//! |---|---|
//! | `GET /.well-known/paapeos/manifest` | its manifest, without the secret |
//! | `GET <health.path>` | a status |
//! | `GET /paapeos/v1/screens/{screen}[?item=]` | a [`ScreenAnswer`] |
//! | `POST /paapeos/v1/actions/{id}` | an [`ActionAnswer`] to an [`ActionRequest`] |
//! | `POST /paapeos/v1/files/{action}/{param}` | a [`FileAnswer`] to a [`FileSent`] |
//! | `GET /paapeos/v1/pictures/{id}` | the bytes of a [`picture()`] |
//! | `GET /paapeos/v1/events?after=` | an [`EventsAnswer`] |
//! | `GET /paapeos/v1/search?q=&limit=` | a [`SearchAnswer`] |
//!
//! This crate gives the types of each answer, the [`Secret`] check, an
//! [`EventLog`] that pages events by cursor and, with the feature `router`
//! (on by default), a [`router`](router()) that serves all of it for a type
//! that implements [`App`], and [`run`] to serve it.
//!
//! A table's row may hold a [`button()`] of one of the app's own actions, and
//! a [`form()`] asks a person for the values of one: text, a choice, a day, an
//! exact number, an amount, a photograph or a file. A card may show a
//! [`picture()`]. A [`row()`] says at a glance what it is, how it stands and
//! how far it is; [`days()`] is a board of a person's days, [`chart_by()`]
//! a chart of them, [`countdown()`] a rest counted on the screen, and
//! [`reading()`] text to read with a reading over each word. An
//! [`AppEvent`] may be for one person.
//! A row, a cell or a button leads to another screen of the app by a
//! [`place()`], and one form of a screen may be its [`main_button()`].
//!
//! An app built on it depends on this crate alone: the screen blocks, the
//! manifest, `serde` and `serde_json` are re-exported.
//!
//! # Examples
//!
//! ```
//! use paapeos_app_sdk::ui::{Block, Tone};
//! use paapeos_app_sdk::{App, AppError, Caller, Manifest, ScreenAnswer};
//!
//! struct Hello {
//!     manifest: Manifest,
//! }
//!
//! impl App for Hello {
//!     fn manifest(&self) -> &Manifest {
//!         &self.manifest
//!     }
//!
//!     async fn screen(&self, _: &Caller, screen: &str) -> Result<ScreenAnswer, AppError> {
//!         match screen {
//!             "hello" => Ok(ScreenAnswer::new(vec![Block::Notice {
//!                 title: String::new(),
//!                 tone: Tone::Good,
//!                 text: "Hello from an app.".into(),
//!                 detail: None,
//!                 code: None,
//!             }])),
//!             _ => Err(AppError::NotFound),
//!         }
//!     }
//! }
//! ```

mod button;
mod bytes;
mod countdown;
mod events;
mod form;
mod marks;
mod place;
mod protocol;
mod reading;
#[cfg(feature = "router")]
mod router;
mod secret;

pub use button::{button, UndeclaredAction};
pub use bytes::{picture, FileAnswer, FileSent};
pub use countdown::countdown;
pub use events::{EventLog, EVENTS_PER_PAGE};
pub use form::form;
pub use marks::{chart_by, days, row, utc_day, RowExt};
pub use place::{main_button, main_opens, place, place_of, UndeclaredScreen};
pub use protocol::{
    paths, ActionAnswer, ActionRequest, AppError, AppEvent, Caller, EventsAnswer, Outcome,
    ScreenAnswer, SearchAnswer, SearchResult, HEADER_ACTOR, HEADER_PERSON, HEADER_REQUEST,
    HEADER_ROLE, HEADER_VERSION, PROTOCOL,
};
pub use reading::reading;
#[cfg(feature = "router")]
pub use router::{router, run, App};
pub use secret::Secret;

/// A day and a number that are exact, as an action's parameters give them.
pub use paapeos_core::apps::exact::{Date, Decimal};
pub use paapeos_core::apps::{Manifest, ManifestError};
/// The reader's language, as [`Caller::lang`] gives it.
pub use paapeos_core::presentation::i18n::Lang;

/// The screen blocks an app answers with: the core's own types.
pub mod ui {
    pub use paapeos_core::model::Health;
    pub use paapeos_core::presentation::ui::*;
}

/// `serde`, re-exported so an app derives with the same version.
pub use serde;
/// `serde_json`, re-exported so an app reads and writes JSON with the same
/// version.
pub use serde_json;
