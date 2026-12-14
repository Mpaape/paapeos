//! Outbound adapters. Each module implements one or more ports from
//! `paapeos-core` against a real service. Parsing is kept in pure functions
//! so it is tested without a network.

// TODO(docs): document every public item, then remove this allowance.
#![allow(missing_docs, clippy::missing_errors_doc, clippy::missing_panics_doc)]

pub mod alertmanager;
pub mod arr;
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
pub mod qbittorrent;
pub mod registry;
pub mod seerr;
pub mod vaultwarden;
