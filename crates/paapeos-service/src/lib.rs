#![doc = include_str!("../README.md")]

pub mod cli;
pub mod exec;
pub mod facts;
pub mod layout;
pub mod plan;
#[cfg(windows)]
pub mod windows;

pub use exec::{execute, Failure, Options, Secret};
pub use facts::{AccountTool, DirFacts, Facts};
pub use layout::{
    ConfigFile, Description, HelperLayout, Layout, Manager, Os, System, UpdateUnits, UpgradeUnits,
};
pub use plan::{Owner, Plan, Refusal, Setup, Step, Upgrades};
