//! The screen contract: what a module shows, described without HTML and
//! without naming any service.
//!
//! The kernel builds a [`Screen`] out of generic blocks, already translated.
//! A front end (the built-in web pages, a phone, a TV or a desktop app) only
//! draws blocks, so it never has to learn what Plex, Forgejo or Prometheus is,
//! and a new service, adapter or module needs no change in any front end.
//!
//! The same types are served as JSON at `/api/v1/ui/{module}`, and read back
//! with `serde`: a Rust client deserializes them into these very types. In
//! JSON, blocks and cells carry their kind in a `type` field.
//!
//! [`Block`], [`Cell`], [`CardStyle`] and [`Tone`] are `#[non_exhaustive]`: a
//! front end draws a kind it does not know as nothing, or as plain text.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::model::{Health, Module};
//! use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen};
//!
//! let screen = Screen {
//!     module: Module::Infra,
//!     title: "Infrastructure".into(),
//!     blocks: vec![
//!         Block::Hero {
//!             eyebrow: "Home lab".into(),
//!             headline: "Every machine is up".into(),
//!             health: Health::Up,
//!             facts: vec![Fact { value: "3".into(), label: "machines".into() }],
//!         },
//!         Block::Table {
//!             title: "Machines".into(),
//!             note: None,
//!             columns: vec![Column::text("Name"), Column::number("CPU")],
//!             rows: vec![vec![Cell::text("node-1"), Cell::text("12%")]],
//!         },
//!     ],
//! };
//! let json = serde_json::to_value(&screen).unwrap();
//! assert_eq!(json["blocks"][0]["type"], "hero");
//! let back: Screen = serde_json::from_value(json).unwrap();
//! assert_eq!(back, screen);
//! ```

use crate::model::{Health, Module, WorkloadKind};
use serde::{Deserialize, Serialize};

/// Everything one module shows, in one language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    /// The module this is the screen of.
    pub module: Module,
    /// The title of the page, already translated.
    pub title: String,
    /// What the screen shows, top to bottom.
    pub blocks: Vec<Block>,
}

/// One piece of a screen. A block with an empty `title` has no heading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Block {
    /// The headline of a screen: one sentence, a state and a few numbers.
    Hero {
        /// A short label above the headline, such as the site's name.
        eyebrow: String,
        /// One sentence that says how things are.
        headline: String,
        /// The overall state, which colours the hero.
        health: Health,
        /// A few numbers worth seeing first.
        facts: Vec<Fact>,
    },
    /// Rows and columns.
    Table {
        /// The heading of the table.
        title: String,
        /// A sentence that explains how to read the table.
        note: Option<String>,
        /// The columns, in order.
        columns: Vec<Column>,
        /// The rows; each has one cell per column, the first naming the row.
        rows: Vec<Vec<Cell>>,
    },
    /// A set of cards in one style.
    Cards {
        /// The heading of the set.
        title: String,
        /// How the cards look.
        style: CardStyle,
        /// The cards, in order.
        cards: Vec<Card>,
    },
    /// Text in place of data: nothing to show, all good, not configured, failed.
    Notice {
        /// The heading of what would have been there.
        title: String,
        /// Which of those it is.
        tone: Tone,
        /// The sentence to show.
        text: String,
        /// A second sentence with more detail.
        detail: Option<String>,
        /// Something to copy or quote, such as a configuration snippet or an error.
        code: Option<String>,
    },
}

/// A number and what it counts, as in "3 machines".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    /// The number, already formatted.
    pub value: String,
    /// What it counts.
    pub label: String,
}

/// The heading of a table column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    /// The heading text.
    pub label: String,
    /// Numbers are aligned to the right.
    pub numeric: bool,
}

impl Column {
    /// A column of text.
    #[must_use]
    pub fn text(label: impl Into<String>) -> Column {
        Column {
            label: label.into(),
            numeric: false,
        }
    }

    /// A column of numbers, aligned to the right.
    #[must_use]
    pub fn number(label: impl Into<String>) -> Column {
        Column {
            label: label.into(),
            numeric: true,
        }
    }
}

/// One cell of a table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cell {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// A path, an address, an identifier: drawn in a fixed-width face.
    Code {
        /// The text.
        text: String,
    },
    /// Text that leads somewhere.
    Link {
        /// The text.
        text: String,
        /// Where it leads.
        url: String,
    },
    /// A state, drawn as a coloured label.
    Status {
        /// The state.
        health: Health,
        /// Its name, already translated.
        label: String,
    },
    /// How full something is, drawn as a bar.
    Meter {
        /// From 0 to 100. Always a finite number.
        percent: f64,
        /// What the bar measures, for people who cannot see it.
        label: String,
    },
    /// A few short words.
    Tags {
        /// The words, in order.
        tags: Vec<String>,
    },
    /// Something missing or wrong in this cell.
    Warning {
        /// What is missing or wrong.
        text: String,
    },
    /// A button that asks the server to carry out an action. The kernel only
    /// puts one on a screen built for a caller who may carry it out; the
    /// server checks again, and audits, when it is pressed.
    Command {
        /// What the button says.
        label: String,
        /// What pressing it asks for.
        command: Command,
    },
    /// Values over time, oldest first, drawn as a small line (a sparkline).
    Trend {
        /// Each value from 0 to 1; `None` where nothing is known.
        points: Vec<Option<f64>>,
        /// What the line shows, in words, for people who cannot see it.
        label: String,
    },
    /// Nothing to show; drawn as a dash.
    Empty,
}

/// An action a [`Cell::Command`] asks for. Each front end knows how to send
/// it (the web pages post a form, a native client calls the JSON API).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Command {
    /// Restart a cluster workload, one replica at a time.
    RestartWorkload {
        /// Its kind.
        kind: WorkloadKind,
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
}

impl Cell {
    /// A [`Cell::Text`].
    #[must_use]
    pub fn text(text: impl Into<String>) -> Cell {
        Cell::Text { text: text.into() }
    }

    /// A [`Cell::Code`].
    #[must_use]
    pub fn code(text: impl Into<String>) -> Cell {
        Cell::Code { text: text.into() }
    }

    /// A link when there is an address, plain text otherwise.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::presentation::ui::Cell;
    ///
    /// assert!(matches!(Cell::link("wiki", Some("https://wiki.example.com")), Cell::Link { .. }));
    /// assert_eq!(Cell::link("wiki", None), Cell::text("wiki"));
    /// ```
    #[must_use]
    pub fn link(text: impl Into<String>, url: Option<&str>) -> Cell {
        match url {
            Some(url) => Cell::Link {
                text: text.into(),
                url: url.to_string(),
            },
            None => Cell::Text { text: text.into() },
        }
    }

    /// Text when there is some, [`Cell::Empty`] for `None` or an empty string.
    #[must_use]
    pub fn optional(text: Option<&str>) -> Cell {
        match text {
            Some(text) if !text.is_empty() => Cell::text(text),
            _ => Cell::Empty,
        }
    }
}

/// How the cards of a [`Block::Cards`] look.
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

/// One card. Only the title is required; a front end leaves out what is `None`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    /// What the card is about.
    pub title: String,
    /// A short label above the title: a category, a kind, a severity.
    pub eyebrow: Option<String>,
    /// One line under the title.
    pub subtitle: Option<String>,
    /// Lines of text in the body, in order.
    pub lines: Vec<String>,
    /// A state, drawn as a coloured label.
    pub status: Option<Status>,
    /// Bars, in order.
    pub meters: Vec<Meter>,
    /// A last line in a smaller face.
    pub footer: Option<String>,
    /// Where the whole card leads.
    pub url: Option<String>,
    /// The module the whole card leads to, when it leads inside paapeOS. Each
    /// front end turns it into its own kind of link; `url` wins when both are set.
    pub module: Option<Module>,
    /// A button inside the card.
    pub action: Option<Action>,
}

/// A state with its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// The state.
    pub health: Health,
    /// Its name, already translated.
    pub label: String,
}

/// A bar in a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    /// What the bar measures.
    pub label: String,
    /// From 0 to 100; `None` when the provider did not say.
    pub percent: Option<f64>,
}

/// A button: something a person can open from a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    /// The button's text.
    pub label: String,
    /// Where it leads.
    pub url: String,
}

/// What a [`Block::Notice`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Tone {
    /// The provider answered with nothing to show.
    Empty,
    /// Nothing needs attention.
    Good,
    /// No provider is configured for this; the notice says how to add one.
    NotConfigured,
    /// The provider failed; the notice carries its error.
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
                        Cell::Command {
                            label: "Restart".to_string(),
                            command: Command::RestartWorkload {
                                kind: WorkloadKind::Deployment,
                                namespace: "web".to_string(),
                                name: "site".to_string(),
                            },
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
        let command = &json["blocks"][1]["rows"][0][7];
        assert_eq!(command["type"], "command");
        assert_eq!(command["command"]["action"], "restart_workload");
        assert_eq!(command["command"]["kind"], "Deployment");
        assert_eq!(json["blocks"][1]["rows"][0][8]["type"], "empty");
        assert_eq!(json["blocks"][2]["cards"][0]["module"], "infra");
        assert_eq!(json["blocks"][3]["tone"], "failed");
    }
}
