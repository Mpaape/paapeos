//! paapeOS core: the domain model and the ports every adapter implements.
//!
//! This crate performs no I/O. Providers (outbound adapters) live in
//! `paapeos-providers`, use cases in `paapeos-app`, the HTTP interface in
//! `paapeos-web`.

pub mod config;
pub mod format;
pub mod i18n;
pub mod model;
pub mod ports;
pub mod section;
pub mod service;
pub mod ui;

pub use section::Section;
