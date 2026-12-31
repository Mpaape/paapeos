#![doc = include_str!("../README.md")]

pub mod access;
pub mod api;
pub mod apps;
pub mod attention;
pub mod comms;
pub mod config;
pub mod consoles;
pub mod contract;
pub mod credentials;
pub mod cron;
pub mod detect;
pub mod events;
pub mod exposure;
pub mod failure;
pub mod files;
pub mod forward_auth;
pub mod games;
pub mod gaming;
pub mod home;
pub mod identity;
pub mod media_catalog;
pub mod media_players;
pub mod media_requests;
pub mod media_subtitles;
pub mod messages;
pub mod model;
pub mod network;
pub mod openid;
pub mod packages;
pub mod people;
pub mod personal;
pub mod plain;
pub mod pool;
pub mod ports;
pub mod presentation;
pub mod projects;
pub mod read_at;
pub mod roster;
pub mod section;
pub mod sections;
pub mod service;
pub mod session;
pub mod settings;
pub mod shell;
pub mod stack;
pub mod strict;
pub mod studio;
pub mod study;
pub mod topology;
pub mod updates;
pub mod whereabouts;
pub mod workload;

pub use section::Section;

/// The attribute that makes `async fn` work in the port traits.
///
/// Re-exported so an adapter implements a port with the exact version the
/// core was built with: `#[paapeos_core::async_trait]`.
pub use async_trait::async_trait;
