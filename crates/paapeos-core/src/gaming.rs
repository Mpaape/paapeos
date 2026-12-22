//! Gaming computers (ADR 50): whether one is off, free or busy, and waking
//! it up. paapeOS neither streams nor pairs: the person's device does both
//! with the streaming product's own client. An adapter
//! (`paapeos-providers`) fills the port, and the section `games` shows it.

use crate::ports::ProviderResult;
use crate::Section;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// What a computer is doing, as far as its streaming service says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ComputerStatus {
    /// Nothing answers at its address: off, asleep or out of reach.
    Off,
    /// It answers and streams nothing.
    Free,
    /// It answers and runs something for a stream.
    Busy,
}

impl ComputerStatus {
    /// The word used in JSON and in the keys of texts.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ComputerStatus::Off => "off",
            ComputerStatus::Free => "free",
            ComputerStatus::Busy => "busy",
        }
    }
}

/// What a computer's streaming service answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerState {
    /// Off, free or busy.
    pub status: ComputerStatus,
    /// The name the computer gives itself, when it answered. Untrusted.
    #[serde(default)]
    pub hostname: Option<String>,
    /// The stable id a streaming client knows the computer by, when it
    /// answered. Untrusted.
    #[serde(default)]
    pub client_id: Option<String>,
}

impl ComputerState {
    /// A computer that does not answer: nothing else is known of it.
    #[must_use]
    pub fn off() -> ComputerState {
        ComputerState {
            status: ComputerStatus::Off,
            hostname: None,
            client_id: None,
        }
    }
}

/// One gaming computer and its streaming service.
#[async_trait]
pub trait GamingComputer: Send + Sync {
    /// The name people read.
    fn name(&self) -> String;
    /// Where its streaming service answers, as `host:port`.
    fn address(&self) -> String;
    /// The apps the owner declared it streams, in the order declared.
    fn apps(&self) -> Vec<String>;
    /// The program a person opens on their device to play its stream.
    fn program(&self) -> String;
    /// Whether it can be woken: the address its wake-up needs is configured.
    fn can_wake(&self) -> bool;
    /// How long a wake-up waits for the streaming service to answer.
    fn wake_wait(&self) -> Duration;
    /// What its streaming service says now. A computer that does not answer
    /// is [`ComputerStatus::Off`], not an error.
    async fn state(&self) -> ProviderResult<ComputerState>;
    /// Sends the wake-up. That it was sent says nothing about whether the
    /// computer got it.
    async fn wake(&self) -> ProviderResult<()>;
}

/// One computer, as `GET /api/v1/games/computers` answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerEntry {
    /// Its `[[services]]` id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Where its streaming service answers, as `host:port`.
    pub address: String,
    /// The program a person opens on their device to play.
    pub program: String,
    /// The apps the owner declared.
    pub apps: Vec<String>,
    /// What its streaming service said.
    pub state: Section<ComputerState>,
    /// Whether this caller may wake it, or stop waiting for it.
    pub may_wake: bool,
    /// Whether a wake-up of it is being waited for now.
    pub waking: bool,
}

/// Every gaming computer the caller is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputersView {
    /// The computers, in the order of the configuration.
    pub computers: Vec<ComputerEntry>,
}
