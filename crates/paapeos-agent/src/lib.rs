#![doc = include_str!("../README.md")]

pub mod agent;
pub mod android;
pub mod artifacts;
pub mod exec;
pub mod facts;
pub mod gpu;
pub mod identity;
pub mod inputs;
pub mod logs;
pub mod maintenance;
pub mod packages;
pub mod power;
pub mod secrets;
pub mod setup;
pub mod state;
pub mod status;
pub mod upgrade;

pub use agent::{Agent, AgentError, Backoff};
pub use state::{AgentPaths, State};
