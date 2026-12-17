//! Controllers: one function per route. Each asks a use case for its data
//! and turns the answer into a response. No logic lives here.

pub(crate) mod actions;
pub(crate) mod api;
pub(crate) mod apps;
pub(crate) mod comms;
pub(crate) mod device;
pub(crate) mod games;
pub(crate) mod home;
pub(crate) mod mcp;
pub(crate) mod messages;
pub(crate) mod pages;
pub(crate) mod pool;
pub(crate) mod session;
pub(crate) mod sso;
pub(crate) mod study;
pub(crate) mod system;
