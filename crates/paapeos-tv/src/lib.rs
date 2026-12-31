//! The paapeOS television prototype.
//!
//! One WebAssembly module that a Samsung television (Tizen) loads from a
//! small web package. It holds what is done on a television, moved by the
//! remote control alone: watch, ask for a title, play. A diagnosis page,
//! which only a package made for it opens, measures what the study in ADR 38
//! could not read anywhere.
//!
//! The crate has two halves:
//!
//! - the rules, which know no browser and are tested wherever the workspace
//!   is: [`focus`] (the arrows), [`nav`] (the return key and what the bar
//!   offers), [`page`] (what the rows are made of), [`catalog`] (what
//!   the media servers hold, as shelves and pages), [`follow`] (what was asked
//!   for, and the subtitles of a title), [`watch`] (handing a film
//!   to the media server's application), [`games`] (the games of the house
//!   and its computers), [`sent`] (a game sent here from a telephone),
//!   [`consoles`] (its consoles), [`player`] (the keys over a film played
//!   here), [`house`] (the address of the house, written here),
//!   [`this_tv`] (who is signed in, and signing out),
//!   [`failure`] (what went wrong, and the report of it) and
//!   [`diagnosis`] (what is measured);
//! - the half that draws and measures, compiled only for
//!   `wasm32-unknown-unknown`, with `wasm-bindgen` and the standard Rust
//!   toolchain.
//!
//! Nothing is made up: the rows come from the server's API, and without a
//! server the screen asks for its address.

pub mod asking;
pub mod attention;
pub mod catalog;
pub mod consoles;
pub mod diagnosis;
pub mod draw;
pub mod failure;
pub mod focus;
pub mod follow;
pub mod games;
pub mod house;
pub mod media;
pub mod nav;
pub mod page;
pub mod player;
pub mod search;
pub mod sent;
pub mod settings;
pub mod signin;
pub mod this_tv;
pub mod watch;
pub mod words;

#[cfg(target_arch = "wasm32")]
mod web;
