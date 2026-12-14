//! The screen contract: what a module shows, described without HTML and
//! without naming any service.
//!
//! The kernel builds a [`Screen`] out of generic blocks, already translated.
//! A front end (the built-in web pages, a phone, a TV or a desktop app) only
//! draws blocks, so it never has to learn what Plex, Forgejo or Prometheus is,
//! and a new service, adapter or module needs no change in any front end.

use crate::model::{Health, Module};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub module: Module,
    pub title: String,
    pub blocks: Vec<Block>,
}

/// One piece of a screen. A block with an empty `title` has no heading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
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
        /// A sentence that explains how to read the table.
        note: Option<String>,
        columns: Vec<Column>,
        rows: Vec<Vec<Cell>>,
    },
    Cards {
        title: String,
        style: CardStyle,
        cards: Vec<Card>,
    },
    /// Text in place of data: nothing to show, all good, not configured, failed.
    Notice {
        title: String,
        tone: Tone,
        text: String,
        detail: Option<String>,
        /// Something to copy or quote, such as a configuration snippet or an error.
        code: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cell {
    Text {
        text: String,
    },
    /// A path, an address, an identifier: drawn in a fixed-width face.
    Code {
        text: String,
    },
    Link {
        text: String,
        url: String,
    },
    Status {
        health: Health,
        label: String,
    },
    Meter {
        percent: f64,
        label: String,
    },
    Tags {
        tags: Vec<String>,
    },
    /// Something missing or wrong in this cell.
    Warning {
        text: String,
    },
    Empty,
}

impl Cell {
    pub fn text(text: impl Into<String>) -> Cell {
        Cell::Text { text: text.into() }
    }

    pub fn code(text: impl Into<String>) -> Cell {
        Cell::Code { text: text.into() }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CardStyle {
    /// A tile to open or recognise something: an app, a library.
    Poster,
    /// A panel with text and numbers: a machine, an agent, a status.
    Panel,
    /// Something that needs a person; `status` carries how serious it is.
    Alert,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub title: String,
    /// A short label above the title: a category, a kind, a severity.
    pub eyebrow: Option<String>,
    /// One line under the title.
    pub subtitle: Option<String>,
    pub lines: Vec<String>,
    pub status: Option<Status>,
    pub meters: Vec<Meter>,
    pub footer: Option<String>,
    /// Where the whole card leads.
    pub url: Option<String>,
    /// The module the whole card leads to, when it leads inside paapeOS. Each
    /// front end turns it into its own kind of link; `url` wins when both are set.
    pub module: Option<Module>,
    /// A button inside the card.
    pub action: Option<Action>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub health: Health,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    pub label: String,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Tone {
    Empty,
    Good,
    NotConfigured,
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen with every kind of block and cell, as a client receives it.
    fn every_piece() -> Screen {
        Screen {
            module: Module::Overview,
            title: "Overview".to_string(),
            blocks: vec![
                Block::Hero {
                    eyebrow: "Lab".to_string(),
                    headline: "All good".to_string(),
                    health: Health::Up,
                    facts: vec![Fact {
                        value: "3".to_string(),
                        label: "machines".to_string(),
                    }],
                },
                Block::Table {
                    title: "Machines".to_string(),
                    note: Some("Sorted by name".to_string()),
                    columns: vec![Column::text("Name"), Column::number("Load")],
                    rows: vec![vec![
                        Cell::text("a"),
                        Cell::code("10.0.0.1"),
                        Cell::link("site", Some("https://homelab.example")),
                        Cell::Status {
                            health: Health::Degraded,
                            label: "Degraded".to_string(),
                        },
                        Cell::Meter {
                            percent: 42.5,
                            label: "CPU".to_string(),
                        },
                        Cell::Tags {
                            tags: vec!["x".to_string()],
                        },
                        Cell::Warning {
                            text: "missing".to_string(),
                        },
                        Cell::optional(None),
                    ]],
                },
                Block::Cards {
                    title: String::new(),
                    style: CardStyle::Panel,
                    cards: vec![Card {
                        title: "Card".to_string(),
                        eyebrow: Some("kind".to_string()),
                        subtitle: None,
                        lines: vec!["one".to_string()],
                        status: Some(Status {
                            health: Health::Down,
                            label: "Down".to_string(),
                        }),
                        meters: vec![Meter {
                            label: "Disk".to_string(),
                            percent: None,
                        }],
                        footer: Some("foot".to_string()),
                        url: None,
                        module: Some(Module::Infra),
                        action: Some(Action {
                            label: "Open".to_string(),
                            url: "https://homelab.example/x".to_string(),
                        }),
                    }],
                },
                Block::Notice {
                    title: "Vault".to_string(),
                    tone: Tone::Failed,
                    text: "Failed".to_string(),
                    detail: None,
                    code: Some("[[services]]".to_string()),
                },
            ],
        }
    }

    #[test]
    fn a_screen_survives_a_json_round_trip() {
        let screen = every_piece();
        let json = serde_json::to_string(&screen).expect("serializes");
        let back: Screen = serde_json::from_str(&json).expect("deserializes");
        assert_eq!(back, screen);
    }

    #[test]
    fn the_json_shape_is_the_documented_one() {
        let json = serde_json::to_value(every_piece()).unwrap();
        assert_eq!(json["module"], "overview");
        assert_eq!(json["blocks"][0]["type"], "hero");
        assert_eq!(json["blocks"][1]["rows"][0][1]["type"], "code");
        assert_eq!(json["blocks"][1]["rows"][0][7]["type"], "empty");
        assert_eq!(json["blocks"][2]["cards"][0]["module"], "infra");
        assert_eq!(json["blocks"][3]["tone"], "failed");
    }
}
