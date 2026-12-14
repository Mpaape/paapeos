//! The screen contract: what a module shows, described without HTML and
//! without naming any service.
//!
//! The kernel builds a [`Screen`] out of generic blocks, already translated.
//! A front end (the built-in web pages, a phone, a TV or a desktop app) only
//! draws blocks, so it never has to learn what Plex, Forgejo or Prometheus is,
//! and a new service or module needs no change in any front end.

use crate::model::{Health, Module};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Screen {
    pub module: Module,
    pub title: String,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// The headline of a screen: one sentence, a state and a few numbers.
    Hero {
        eyebrow: String,
        headline: String,
        health: Health,
        facts: Vec<Fact>,
    },
    Table {
        title: String,
        columns: Vec<Column>,
        rows: Vec<Vec<Cell>>,
    },
    Cards {
        title: String,
        style: CardStyle,
        cards: Vec<Card>,
    },
    /// Text in place of data: nothing to show, not configured, or failed.
    Notice {
        title: String,
        tone: Tone,
        text: String,
        /// Something to copy, such as a configuration snippet or an error.
        code: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fact {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    pub label: String,
    /// Numbers are aligned to the right.
    pub numeric: bool,
}

impl Column {
    pub fn text(label: impl Into<String>) -> Column {
        Column {
            label: label.into(),
            numeric: false,
        }
    }

    pub fn number(label: impl Into<String>) -> Column {
        Column {
            label: label.into(),
            numeric: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Cell {
    Text { text: String },
    Link { text: String, url: String },
    Status { health: Health, label: String },
    Meter { percent: f64, label: String },
    Tags { tags: Vec<String> },
    Empty,
}

impl Cell {
    pub fn text(text: impl Into<String>) -> Cell {
        Cell::Text { text: text.into() }
    }

    /// A link when there is an address, plain text otherwise.
    pub fn link(text: impl Into<String>, url: Option<&str>) -> Cell {
        match url {
            Some(url) => Cell::Link {
                text: text.into(),
                url: url.to_string(),
            },
            None => Cell::Text { text: text.into() },
        }
    }

    pub fn optional(text: Option<&str>) -> Cell {
        match text {
            Some(text) if !text.is_empty() => Cell::text(text),
            _ => Cell::Empty,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CardStyle {
    /// A tile to open something: an app, a library.
    Poster,
    /// A panel with numbers: a machine, a status.
    Panel,
    /// Something that needs a person.
    Alert,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
    pub title: String,
    pub eyebrow: Option<String>,
    pub detail: Option<String>,
    pub url: Option<String>,
    pub status: Option<Status>,
    pub meters: Vec<Meter>,
    pub footer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub health: Health,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Meter {
    pub label: String,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Empty,
    NotConfigured,
    Failed,
}
