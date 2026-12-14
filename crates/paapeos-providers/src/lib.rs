//! Outbound adapters. Each module implements one or more ports from
//! `paapeos-core` against a real service. Parsing is kept in pure functions
//! so it is tested without a network.

pub mod alertmanager;
pub mod dns;
pub mod forgejo;
pub mod gatus;
pub mod http;
pub mod kubernetes;
pub mod legacy;
pub mod models;
pub mod plex;
pub mod probe;
pub mod prometheus;
pub mod registry;
pub mod vaultwarden;
