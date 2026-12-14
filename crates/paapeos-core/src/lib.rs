//! paapeOS core: the domain model and the ports every adapter implements.
//!
//! This crate performs no I/O. Providers (outbound adapters) live in
//! `paapeos-providers`, use cases in `paapeos-app`, the HTTP interface in
//! `paapeos-web`.
//!
//! The crate has two halves with a one-way boundary between them:
//!
//! - the **domain**: [`model`], [`ports`], [`service`], [`section`] and
//!   [`config`]. It knows nothing about languages, HTML or HTTP.
//! - the **presentation**: [`presentation`] (screens, translations, number
//!   formatting). It depends on the domain, never the other way round.

pub mod config;
pub mod model;
pub mod ports;
pub mod presentation;
pub mod section;
pub mod service;

pub use section::Section;
