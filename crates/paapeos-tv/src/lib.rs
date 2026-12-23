//! The paapeOS television prototype.
//!
//! One WebAssembly module that a Samsung television (Tizen) loads from a
//! small web package: a home screen of rows drawn from the blocks the
//! paapeOS server sends, moved by the remote control alone, and a diagnosis
//! page that measures what the study in ADR 38 could not read anywhere.
//!
//! The crate has two halves:
//!
//! - the rules, which know no browser and are tested wherever the workspace
//!   is: [`focus`] (the arrows), [`nav`] (the return key and what the menus
//!   offer), [`page`] (a screen of the server as rows), [`catalog`] (what
//!   the media servers hold, as shelves and pages), [`follow`] (what was asked
//!   for, and the subtitles of a title), [`watch`] (handing a film
//!   to the media server's application), [`games`] (the games of the house
//!   and its computers), [`player`] (the keys over a film
//!   played here), [`failure`] (what went wrong, and the report of it) and
//!   [`diagnosis`] (what is measured);
//! - the half that draws and measures, compiled only for
//!   `wasm32-unknown-unknown`, with `wasm-bindgen` and the standard Rust
//!   toolchain.
//!
//! Nothing is made up: the rows come from the server's API, and without a
//! server the screen says so.

pub mod catalog;
pub mod diagnosis;
pub mod draw;
pub mod failure;
pub mod focus;
pub mod follow;
pub mod games;
pub mod media;
pub mod nav;
pub mod page;
pub mod player;
pub mod settings;
pub mod watch;

#[cfg(target_arch = "wasm32")]
mod web;
