//! Controllers: one function per route. Each asks a use case for its data
//! and turns the answer into a response. No logic lives here.

pub(crate) mod actions;
pub(crate) mod api;
pub(crate) mod apps;
pub(crate) mod catalog;
pub(crate) mod comms;
pub(crate) mod contract;
pub(crate) mod credentials;
pub(crate) mod device;
pub(crate) mod files;
pub(crate) mod games;
pub(crate) mod gaming;
pub(crate) mod home;
pub(crate) mod install;
pub(crate) mod mcp;
pub(crate) mod media_catalog;
pub(crate) mod media_requests;
pub(crate) mod media_subtitles;
pub(crate) mod media_titles;
pub(crate) mod media_watch;
pub(crate) mod messages;
pub(crate) mod network;
pub(crate) mod pages;
pub(crate) mod personal;
pub(crate) mod pool;
pub(crate) mod projects;
pub(crate) mod security;
pub(crate) mod session;
pub(crate) mod settings_pages;
pub(crate) mod sso;
pub(crate) mod studio;
pub(crate) mod study;
pub(crate) mod system;
pub(crate) mod topology;
pub(crate) mod updates;
pub(crate) mod workloads;
