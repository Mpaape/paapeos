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
//! A screen can also ask a person for something: a [`Block::Form`] is a
//! [`Command`] whose arguments a person fills in, and a [`Cell::Command`]
//! is a button. [`Cell::Open`] and [`Card::target`] lead to another place
//! inside paapeOS by a [`Target`], which each front end turns into its own
//! kind of link, so the kernel never writes a route.
//!
//! [`Block`], [`Cell`], [`Command`], [`Target`], [`FieldKind`],
//! [`Stream`], [`CardStyle`], [`ChartStyle`], [`SeriesKind`], [`Tone`],
//! [`Mark`], [`DayState`], [`Every`], [`FileKind`] and [`Figure`] are
//! `#[non_exhaustive]`, and each has an `Unknown` variant that a kind this build does not know is read
//! into (`#[serde(other)]`). A client built
//! against an older core therefore still reads a screen from a newer server:
//! the unknown block or cell is dropped to `Unknown`, which a front end draws
//! as nothing (a block), a dash (a cell) or plain text, instead of failing
//! the whole screen.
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

use super::figure::Figure;
use crate::model::{Health, Module, WorkloadKind};
use crate::pool::{MachineId, TaskId};
use serde::{Deserialize, Serialize};

/// Everything one module shows, in one language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Screen {
    /// The module this is the screen of.
    pub module: Module,
    /// The title of the page, already translated.
    pub title: String,
    /// What the screen shows, top to bottom.
    pub blocks: Vec<Block>,
}

/// One piece of a screen. A block with an empty `title` has no heading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
        /// Something to copy or quote, such as a configuration snippet, a
        /// command to run or an error. A front end offers to copy it.
        code: Option<String>,
    },
    /// Fields a person fills in, and a button that sends them: a
    /// [`Command`] whose arguments the fields are. The kernel only puts one
    /// on a screen built for a caller who may carry it out; the server reads
    /// the fields back, checks them again and audits the command.
    Form {
        /// The heading of the form.
        title: String,
        /// A sentence that says what sending it does.
        note: Option<String>,
        /// What sending it asks for.
        command: Command,
        /// The fields, in order.
        fields: Vec<Field>,
        /// What the button that sends it says.
        submit: String,
        /// Why the last time it was sent was refused, as a whole; each field
        /// carries its own error.
        error: Option<String>,
    },
    /// Lines a program wrote, oldest first: the output of a task.
    Log {
        /// The heading.
        title: String,
        /// A sentence that explains how to read it, such as what was left out.
        note: Option<String>,
        /// The lines, oldest first.
        lines: Vec<LogLine>,
    },
    /// Something shown once and never kept, such as a new device's
    /// configuration with its private key. A front end shows the text,
    /// offers to copy it, draws it as a QR code when `qr` is set, and never
    /// stores it (no cache, no history).
    Secret {
        /// The heading.
        title: String,
        /// A sentence that says what it is and that it is shown once.
        note: String,
        /// The text itself.
        text: String,
        /// Whether a phone may read it as a QR code.
        qr: bool,
    },
    /// Values over time, drawn as lines or bars, with the same content in
    /// words. Built by [`super::chart::Chart::block`], which cleans it; a
    /// front end draws all series on one scale
    /// ([`super::chart::scale`]) and always shows the summary.
    Chart {
        /// The heading of the chart.
        title: String,
        /// A sentence that explains how to read it.
        note: Option<String>,
        /// What the values are counted in, such as `Mbit/s`; empty for a
        /// plain count.
        unit: String,
        /// How it is drawn.
        style: ChartStyle,
        /// When the first point was measured, seconds since 1970, UTC.
        start: u64,
        /// Seconds between two points, at least 1.
        step: u32,
        /// From 1 to 4 series of the same times.
        series: Vec<Series>,
        /// The same content in words: newest, average, peak.
        summary: String,
        /// The calendar periods its points are, when they are not instants
        /// (ADR 87). `start` and `step` still say when, for a front end that
        /// does not know it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<Axis>,
        /// Where the values usually are, the lower first (ADR 88).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<[f64; 2]>,
        /// Up to three points with a word each (ADR 88): what happened there.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        named: Vec<Named>,
    },
    /// Whose screen this is, and its places (ADR 87): the first block of a
    /// screen of an app. Only the kernel builds one. A front end takes it
    /// out of the flow and draws it as the frame of the screen: the app's
    /// name with the way back to its section, and a bar of its places when
    /// there are two or more.
    Places {
        /// The app's id.
        app: String,
        /// The app's name, in the reader's language.
        name: String,
        /// The name of its icon, of the front end's own set.
        icon: String,
        /// The section it is listed in, which the way back leads to.
        section: String,
        /// The places of its bar, in order; none for an app without one.
        places: Vec<PlaceLink>,
    },
    /// The [`Block::Form`] directly after this one is the screen's main
    /// button (ADR 87), at most one a screen of an app: a front end keeps it
    /// in reach. A screen of the core with a [`Block::Figure`] may mark a
    /// second one, a lesser button beside it. A front end that does not know
    /// the mark draws the form where it stands.
    Main,
    /// The [`Block::Form`] directly after this one only turns things on and
    /// off: its fields are choices between `yes` and `no` and
    /// [`FieldKind::Many`]. A front end draws each as a switch and sends the
    /// form at every change, without its button. Only the kernel builds one.
    /// A front end that does not know the mark draws the form as it is, with
    /// its button.
    Switches,
    /// Days one after another, each done, of rest or without a record
    /// (ADR 87): one series as weeks, Monday first, or up to eight as a line
    /// each. They are the person's calendar days, not instants. A front end
    /// tells the three apart by shape and always shows the summary.
    Days {
        /// The heading.
        title: String,
        /// A sentence that explains how to read it.
        note: Option<String>,
        /// The first day, `YYYY-MM-DD`.
        first: String,
        /// The series, all from the same first day.
        series: Vec<DaySeries>,
        /// The same content in words.
        summary: String,
    },
    /// A countdown to a moment: the rest between sets. It carries the
    /// moment it ends as RFC 3339 and how long it lasts; each front end
    /// counts by its own clock from the time of the answer, so a telephone
    /// that was locked is right when it opens. At the end it says so in
    /// words; when there is an `action`, it is offered then. A front end
    /// that does not know it draws nothing.
    Countdown {
        /// The heading.
        title: String,
        /// When it ends, RFC 3339; a moment to come for what lasts until then.
        ends_at: String,
        /// How long it lasts, in seconds, from 1 to [`COUNTDOWN_SECONDS_MAX`].
        seconds: u32,
        /// What can be done once it ends. Left out of the JSON when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Action>,
    },
    /// Running text to read, for a language: a title, the language of the
    /// text as a BCP 47 tag, and sentences whose pieces can show a reading
    /// over the word and open a place when touched.
    Reading {
        /// The heading.
        title: String,
        /// The language of the text, as a BCP 47 tag; set as `lang` on the
        /// element that holds it.
        language: String,
        /// The sentences, in order.
        sentences: Vec<ReadingSentence>,
    },
    /// The one picture that answers the screen's question, said as data
    /// (ADR 88): at most one a screen, before the blocks that hold the same
    /// content as a list. Only the kernel builds one, with
    /// [`Figure::block`]. A front end that does not draw its kind draws the
    /// other blocks.
    Figure {
        /// The figure in words, for who cannot see it.
        summary: String,
        /// What it shows.
        figure: Figure,
    },
    /// A kind of block this build does not know, sent by a newer server.
    /// Its fields are dropped when it is read; a front end draws it as
    /// nothing. The kernel never builds one.
    #[serde(other)]
    Unknown,
}

/// From how much of its processor in use a machine asks for attention, in
/// percent: what every screen and the command give a meter as its limit.
pub const PROCESSOR_LIMIT: f64 = 90.0;
/// The same of its memory.
pub const MEMORY_LIMIT: f64 = 85.0;
/// The same of a disk.
pub const DISK_LIMIT: f64 = 90.0;
/// A disk above this temperature, in degrees Celsius, is marked on its screen.
pub const DISK_TEMPERATURE_MARK: f64 = 50.0;
/// Above this temperature, a disk asks for attention.
pub const DISK_TEMPERATURE_ATTENTION: f64 = 55.0;
/// Above this temperature, a disk is a failure.
pub const DISK_TEMPERATURE_FAILURE: f64 = 60.0;
/// The least a [`Block::Countdown`] lasts, in seconds.
pub const COUNTDOWN_SECONDS_MIN: u32 = 1;
/// The most a [`Block::Countdown`] lasts, in seconds: one day.
pub const COUNTDOWN_SECONDS_MAX: u32 = 86_400;
/// The most sentences a [`Block::Reading`] keeps.
pub const READING_SENTENCES_MAX: usize = 60;
/// The most pieces a sentence of a [`Block::Reading`] keeps.
pub const READING_PIECES_MAX: usize = 60;
/// The most bytes of a piece's text or reading in a [`Block::Reading`].
pub const READING_TEXT_MAX: usize = 200;
/// The most bytes of a sentence's sense in a [`Block::Reading`].
pub const READING_SENSE_MAX: usize = 500;

/// One sentence of a [`Block::Reading`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReadingSentence {
    /// The pieces, in order; no space is added between them.
    pub pieces: Vec<ReadingPiece>,
    /// A translation or sense of the whole sentence, shown below it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sense: Option<String>,
}

/// One piece of a sentence of a [`Block::Reading`]: a word or a punctuation
/// mark the application placed in the text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReadingPiece {
    /// The text, with any spaces the language needs before or after it.
    pub text: String,
    /// An optional reading over the word, such as pinyin, kana or phonetics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// A place to open when the word is touched; left out of the JSON when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

impl ReadingPiece {
    /// Whether the piece is only punctuation, joined to the word before it
    /// rather than drawn as a word of its own.
    #[must_use]
    pub fn is_punctuation(&self) -> bool {
        !self.text.is_empty() && !self.text.chars().any(char::is_alphanumeric)
    }

    /// The word, the reading said after it and the space that ends the piece,
    /// for a client that writes the reading beside the word.
    #[must_use]
    pub fn beside(&self) -> (&str, Option<&str>, &str) {
        let word = self.text.trim_end();
        let reading = self.reading.as_deref().filter(|said| !said.is_empty());
        let reading = reading.filter(|_| !self.is_punctuation());
        (word, reading, &self.text[word.len()..])
    }

    /// The piece in a line of plain text: `word (reading) `.
    #[must_use]
    pub fn in_text(&self) -> String {
        match self.beside() {
            (word, Some(reading), space) => format!("{word} ({reading}){space}"),
            _ => self.text.clone(),
        }
    }
}

/// How a [`Block::Chart`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChartStyle {
    /// A line for each series.
    Line,
    /// Bars side by side for each time.
    Bars,
    /// A style this build does not know, sent by a newer server; drawn as
    /// [`ChartStyle::Line`]. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// One place in the bar of a [`Block::Places`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PlaceLink {
    /// Its name, already translated and cut to fit a bar.
    pub title: String,
    /// Where it leads.
    pub target: Target,
    /// Whether it is the screen being read.
    pub current: bool,
}

/// One series of a [`Block::Days`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DaySeries {
    /// What it is about.
    pub label: String,
    /// The state of each day, from the block's first day on.
    pub days: Vec<DayState>,
}

/// The state of one day of a [`DaySeries`]. There is none for a day missed:
/// what was not said was not said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DayState {
    /// It was done.
    Done,
    /// A day of rest.
    Rest,
    /// Nothing was said of it.
    #[serde(rename = "none")]
    Unsaid,
    /// A state this build does not know, sent by a newer server; drawn as
    /// [`DayState::Unsaid`]. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// The axis of a [`Block::Chart`] whose points are calendar periods, one
/// after another: no instant and no zone is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Axis {
    /// How long each period is.
    pub every: Every,
    /// The first day of the first period, `YYYY-MM-DD`.
    pub first: String,
    /// The names of the points, already translated: one for each when there
    /// is room for all, else the first's and the last's.
    #[serde(default)]
    pub labels: Vec<String>,
}

/// How long each period of an [`Axis`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Every {
    /// A day.
    Day,
    /// Seven days.
    Week,
    /// A calendar month.
    Month,
    /// A period this build does not know, sent by a newer server: the chart
    /// is drawn by its `start` and `step`. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// One series of a [`Block::Chart`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Series {
    /// What it measures, already translated.
    pub label: String,
    /// The values, oldest first, each a finite number; `None` where nothing
    /// is known.
    pub points: Vec<Option<f64>>,
    /// What the series is (ADR 88); left out of the JSON when measured.
    #[serde(default, skip_serializing_if = "SeriesKind::is_measured")]
    pub kind: SeriesKind,
}

/// What a [`Series`] is (ADR 88): it says how sure its values are, never how
/// they look.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SeriesKind {
    /// What was measured.
    #[default]
    Measured,
    /// What was planned.
    Plan,
    /// What is expected at the present pace.
    Estimate,
    /// A kind this build does not know, sent by a newer server; drawn as
    /// [`SeriesKind::Measured`]. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

impl SeriesKind {
    /// Whether it is [`SeriesKind::Measured`], which is not written.
    #[must_use]
    pub fn is_measured(&self) -> bool {
        *self == SeriesKind::Measured
    }
}

/// One point of a [`Block::Chart`] with a word for what happened there
/// (ADR 88).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Named {
    /// Which point, counted from 0.
    pub at: u16,
    /// The word: at most 16 characters.
    pub text: String,
}

/// A number and what it counts, as in "3 machines".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Fact {
    /// The number, already formatted.
    pub value: String,
    /// What it counts.
    pub label: String,
}

/// The heading of a table column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
        /// The percent from which it asks for attention (ADR 88); absent for
        /// progress, which never asks for attention.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<f64>,
        /// Where it usually is: two percents, the lower first (ADR 88).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usual: Option<[f64; 2]>,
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
    /// Text that leads to another place inside paapeOS, such as the page of
    /// a task. Each front end turns the [`Target`] into its own kind of link.
    Open {
        /// The text.
        text: String,
        /// Where it leads.
        target: Target,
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
    /// A kind of cell this build does not know, sent by a newer server.
    /// Its fields are dropped when it is read; a front end draws it as
    /// [`Cell::Empty`]. The kernel never builds one.
    #[serde(other)]
    Unknown,
}

/// An action a [`Cell::Command`] asks for. Each front end knows how to send
/// it (the web pages post a form, a native client calls the JSON API).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Command {
    /// Restart a workload, one instance at a time.
    RestartWorkload {
        /// Its kind.
        kind: WorkloadKind,
        /// The service that reports it; empty from an older server, which
        /// had one source.
        #[serde(default)]
        source: String,
        /// Its scope in that source; empty from an older server, which
        /// sent `namespace` only.
        #[serde(default)]
        scope: String,
        /// The same as `scope`, still written for clients of 0.9: read
        /// `scope` when it is not empty.
        namespace: String,
        /// Its name.
        name: String,
    },
    /// Create a single-use token for a machine to join the pool. Its
    /// arguments are the fields of a [`Block::Form`].
    CreateEnrolment,
    /// Submit a task to the pool. Its arguments are the fields of a
    /// [`Block::Form`].
    SubmitTask,
    /// Cancel a task. One that runs stops when its machine confirms.
    CancelTask {
        /// The task.
        task: TaskId,
    },
    /// Run again a task whose last attempt's outcome is not known, knowing
    /// that it may then have run twice.
    RetryTask {
        /// The task.
        task: TaskId,
    },
    /// Drain a machine of the pool (it finishes what it runs and takes
    /// nothing new), or let it take work again.
    DrainMachine {
        /// The machine.
        machine: MachineId,
        /// `true` to drain it, `false` to let it take work again.
        drain: bool,
    },
    /// An action on a network service, complete as it is (ADR 28). The
    /// button's confirmation is the person's confirmation.
    Network {
        /// The action.
        act: crate::network::NetworkAction,
    },
    /// A form of a network service; its fields complete the action.
    NetworkForm {
        /// The service's id.
        source: String,
        /// Which form.
        form: crate::network::action::NetworkForm,
    },
    /// Run an action of the catalog (`GET /api/v1/actions`) by its id,
    /// with these arguments and a form's fields (ADR 23). Every action a
    /// server offers tomorrow reaches a front end built today this way.
    Call {
        /// The action's id; `id` in JSON, since `action` names the command.
        #[serde(rename = "id")]
        action: String,
        /// Arguments fixed by the screen; a form's fields are added.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        arguments: serde_json::Map<String, serde_json::Value>,
        /// The question a front end asks before sending it, already
        /// translated; without one, pressing the button sends it at once
        /// (ADR 32). An action that opens the house always has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
        /// Whether it ends something that is not easily put back: a front
        /// end then draws its question as a warning. The question is asked
        /// either way. Nothing else depends on it, and the server does not
        /// read it back.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        danger: bool,
        /// Where to go once it succeeded, such as the next card to review;
        /// a front end otherwise says that it was done.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<Box<Target>>,
    },
    /// Open a place; a form's fields complete it (a search, a filter).
    /// Nothing changes on the server and nothing is audited: it is a
    /// reading, with the reader's own rights.
    Open {
        /// The place, before the form's fields are added to it.
        target: Box<Target>,
    },
    /// An action this build does not know, sent by a newer server. A front
    /// end shows the cell's label without a button. The kernel never builds
    /// one.
    #[serde(other)]
    Unknown,
}

impl Command {
    /// A restart of the workload `workload` of `kind`, with `namespace`
    /// written as its scope for clients of 0.9.
    #[must_use]
    pub fn restart(kind: WorkloadKind, workload: &crate::model::WorkloadRef) -> Command {
        Command::RestartWorkload {
            kind,
            source: workload.source.clone(),
            scope: workload.scope.clone(),
            namespace: workload.scope.clone(),
            name: workload.name.clone(),
        }
    }

    /// What a restart command restarts: its kind and its workload, the
    /// scope read from `namespace` when an older server sent no `scope`.
    #[must_use]
    pub fn restart_target(&self) -> Option<(WorkloadKind, crate::model::WorkloadRef)> {
        match self {
            Command::RestartWorkload {
                kind,
                source,
                scope,
                namespace,
                name,
            } => {
                let scope = if scope.is_empty() { namespace } else { scope };
                Some((
                    *kind,
                    crate::model::WorkloadRef::new(source.clone(), scope.clone(), name.clone()),
                ))
            }
            _ => None,
        }
    }

    /// A call of the catalog's action `action` with `arguments`, sent at
    /// once when pressed, and nowhere to go after. It is a danger when the
    /// catalog's native action is ([`is_destructive`]).
    ///
    /// [`is_destructive`]: crate::api::actions::is_destructive
    #[must_use]
    pub fn call(action: impl Into<String>, arguments: serde_json::Value) -> Command {
        let action = action.into();
        Command::Call {
            danger: crate::api::actions::is_destructive(&action),
            action,
            arguments: match arguments {
                serde_json::Value::Object(map) => map,
                _ => serde_json::Map::new(),
            },
            confirm: None,
            then: None,
        }
    }

    /// The same call, asking `question` first.
    #[must_use]
    pub fn confirmed(mut self, question: impl Into<String>) -> Command {
        if let Command::Call { confirm, .. } = &mut self {
            *confirm = Some(question.into());
        }
        self
    }

    /// The same call, going to `target` once it succeeded.
    #[must_use]
    pub fn then(mut self, target: Target) -> Command {
        if let Command::Call { then, .. } = &mut self {
            *then = Some(Box::new(target));
        }
        self
    }

    /// The id of the action of the catalog this command runs (ADR 23):
    /// every command that changes something is one, so a test checks that
    /// each has a spec. `None` for one that only opens a place, and for one
    /// this build does not know.
    #[must_use]
    pub fn action_id(&self) -> Option<&str> {
        match self {
            Command::RestartWorkload { .. } => Some("restart_workload"),
            Command::CreateEnrolment => Some("pool_enrol"),
            Command::SubmitTask => Some("pool_submit"),
            Command::CancelTask { .. } => Some("pool_cancel"),
            Command::RetryTask { .. } => Some("pool_retry"),
            Command::DrainMachine { .. } => Some("pool_drain"),
            Command::Network { .. } | Command::NetworkForm { .. } => Some("network_act"),
            Command::Call { action, .. } => Some(action),
            Command::Open { .. } | Command::Unknown => None,
        }
    }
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CardStyle {
    /// A tile to open or recognise something: an app, a library.
    Poster,
    /// A panel with text and numbers: a machine, an agent, a status.
    Panel,
    /// Something that needs a person; `status` carries how serious it is.
    Alert,
    /// One thing presented large: its picture wide, its words where the
    /// picture ends.
    Feature,
    /// Posters in one row that slides sideways: a few of many.
    Shelf,
    /// Wide pictures in one row that slides sideways: a frame of a film, with
    /// how much of it was watched.
    Still,
    /// Cards one under another, each a row: a small picture at its side, or a
    /// drawn tile where there is none, and its words beside it.
    Row,
    /// News one under another, each a line: what happened and when. `status`
    /// marks one that is new, and one that needs a person.
    News,
    /// A style this build does not know, sent by a newer server; drawn as
    /// [`CardStyle::Panel`]. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// One card. Only the title is required; a front end leaves out what is `None`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// A more precise place inside paapeOS the whole card leads to, such as
    /// a form. It wins over `module`; a front end that does not know the
    /// target falls back to `module`, and `url` wins over both.
    #[serde(default)]
    pub target: Option<Target>,
    /// A button inside the card.
    pub action: Option<Action>,
    /// A button beside the card that asks for something about it. A front end
    /// that does not know it draws the card alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CardCommand>,
    /// Other buttons beside it, after `command`. A front end that does not
    /// know them draws that one alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<CardCommand>,
    /// Since when it is so. A front end writes it in the reader's time zone
    /// and counts how long it lasts itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Since>,
    /// A picture of what the card is about: a path on this server, such as a
    /// cover paapeOS serves, never another site's address. A front end draws
    /// [`Card::own_image`], and a card without one as it always did.
    #[serde(default)]
    pub image: Option<String>,
    /// The name of an icon of the front end's own set, drawn before the
    /// title; a name it does not know is its neutral shape (ADR 87).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The state of something a person does, drawn before the title in place
    /// of the icon (ADR 87).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
    /// The number or the word of a row, drawn at its end (ADR 87).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// A picture an app shows (ADR 87).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
}

/// Since when something is so, on a [`Card`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Since {
    /// When it began, RFC 3339; a moment to come for what lasts until then.
    pub at: String,
    /// The sentence, with `{time}` for how far that is from now and `{at}`
    /// for the moment: "For {time}, since {at}".
    pub pattern: String,
    /// The sentence as it was when the screen was written, for a front end
    /// that counts nothing: "For 6 h, since 2027-01-01 00:00 UTC".
    pub text: String,
}

/// The state of something a person does, on a [`Card`]. Its name is the
/// front end's to write, and it is told apart by shape as well as by tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Mark {
    /// Still to do.
    Todo,
    /// Done.
    Done,
    /// Being done now.
    Active,
    /// Waiting for something or somebody.
    Waiting,
    /// A state this build does not know, sent by a newer server; drawn as
    /// nothing. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// A picture an app shows on a [`Card`] (ADR 87). The app names it by `id`;
/// the kernel writes `path`, which is the only address a front end reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Picture {
    /// The app's own name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Where this server serves it: a path, written by the kernel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// What it shows, in words.
    #[serde(default)]
    pub alt: String,
    /// Whether others in the room should not see it: it is drawn covered
    /// until the person asks.
    #[serde(default)]
    pub private: bool,
}

impl Card {
    /// The card's image when it is a path on this server; `None` for
    /// anything a browser could read as another site's address.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::presentation::ui::Card;
    ///
    /// let card = |image: &str| Card {
    ///     image: Some(image.into()),
    ///     ..Card::default()
    /// };
    /// assert!(card("/api/v1/games/games/7/cover").own_image().is_some());
    /// assert_eq!(card("https://example.org/a.png").own_image(), None);
    /// assert_eq!(card("//example.org/a.png").own_image(), None);
    /// ```
    #[must_use]
    pub fn own_image(&self) -> Option<&str> {
        self.image.as_deref().filter(|path| own_path(path))
    }
}

/// Whether `path` is one on this server, that no browser reads as another
/// site's address.
pub(super) fn own_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(|c: char| c == '\\' || c.is_control())
}

/// A state with its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Status {
    /// The state.
    pub health: Health,
    /// Its name, already translated.
    pub label: String,
}

/// A bar in a card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Meter {
    /// What the bar measures.
    pub label: String,
    /// From 0 to 100; `None` when the provider did not say.
    pub percent: Option<f64>,
    /// The percent from which it asks for attention (ADR 88); absent for
    /// progress, which never asks for attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Where it usually is: two percents, the lower first (ADR 88).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usual: Option<[f64; 2]>,
}

/// A button: something a person can open from a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Action {
    /// The button's text.
    pub label: String,
    /// Where it leads, as the page without script links it.
    pub url: String,
    /// A place inside paapeOS, which each front end turns into its own kind
    /// of link; `url` stays for the page without script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// A button of a card that asks the server to carry out an action, as a
/// [`Cell::Command`] does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CardCommand {
    /// What the button says.
    pub label: String,
    /// What pressing it asks for.
    pub command: Command,
}

/// A place inside paapeOS that a [`Cell::Open`] or a [`Card`] leads to.
/// Each front end turns it into its own kind of link (a page, a panel of a
/// terminal); the kernel never writes a route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Target {
    /// A module's screen.
    Module {
        /// The module.
        module: Module,
    },
    /// One task of the machine pool: its attempts and its output.
    Task {
        /// The task.
        task: TaskId,
    },
    /// The form that submits a task to the pool.
    TaskForm,
    /// The form that creates an enrolment token for a machine.
    EnrolmentForm,
    /// One part of the Studio (ADR 29): its own screen, with its details.
    Studio {
        /// The part.
        part: crate::studio::StudioPart,
    },
    /// The caller's own devices and programs (ADR 12).
    Devices,
    /// A screen of an installed app (ADR 87): a place of its bar, or the
    /// detail a row of it opens.
    AppScreen {
        /// The app's id.
        app: String,
        /// The id of its widget, one with `placement = "screen"`.
        screen: String,
        /// Which thing of a list is meant, in the app's own words for it.
        #[serde(default)]
        item: Option<String>,
    },
    /// One DNS filter in detail, with its lists and forms (ADR 28).
    NetworkFilter {
        /// The filter's service id.
        source: String,
    },
    /// One way into the lab from outside: its devices, whether it can
    /// work, and enrolling (ADR 28).
    NetworkAccess {
        /// The service id.
        source: String,
    },
    /// One firewall, read only: what is open to the outside, its rules,
    /// forwards, leases and certificates (ADR 28).
    NetworkFirewall {
        /// The service id.
        source: String,
    },
    /// One item of updates in detail: what changes, which advisories it
    /// fixes, its history and what can be done (ADR 34).
    UpdatesItem {
        /// The item, `kind:source/scope/name[/part]`.
        item: String,
    },
    /// One conversation of one of the reader's own inboxes (ADR 26, 31):
    /// its newest messages, marking it read and replying.
    Conversation {
        /// The inbox's service id.
        inbox: String,
        /// The conversation's id in it.
        conversation: String,
    },
    /// One of the reader's own study decks: what is due, adding a card,
    /// its cards and the way to the menu that removes it (ADR 26, 31).
    StudyDeck {
        /// The deck.
        deck: u64,
    },
    /// The menu of one of the reader's own study decks, away from its
    /// cards: what removing it takes with it (ADR 26, 31).
    StudyDeckManage {
        /// The deck.
        deck: u64,
    },
    /// One of the reader's own study cards: its front and back, editing
    /// them and removing it (ADR 26, 31).
    StudyCard {
        /// The deck.
        deck: u64,
        /// The card.
        card: u64,
    },
    /// Reviewing a deck one card at a time: the first due card's front,
    /// or, with `card`, that card's answer and the grades.
    StudyReview {
        /// The deck.
        deck: u64,
        /// The card whose answer is shown; none for the next card's front.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card: Option<u64>,
    },
    /// One folder of one of the reader's sources of files (ADR 36): its
    /// entries, a page at a time.
    Folder {
        /// The source's service id.
        source: String,
        /// The folder, from the source's root; empty for the root.
        path: crate::files::RelPath,
        /// The first entry of the page; the first page when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
    },
    /// One file of one of the reader's sources (ADR 36): what it is, and
    /// opening or downloading it.
    File {
        /// The source's service id.
        source: String,
        /// The file, from the source's root.
        path: crate::files::RelPath,
    },
    /// The games of the libraries that match (ADR 50): the fields of a
    /// [`crate::games::GameQuery`], each optional.
    GameLibrary {
        /// Text the libraries search their names for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        /// One platform, by its short name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        platform: Option<String>,
        /// Only the favourites of the account a library is read with.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        favourites: bool,
        /// Only what a library can play in a browser.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        playable: bool,
        /// How many games to skip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
    },
    /// One video converter (ADR 61): what it says of itself, and its
    /// settings.
    Converter {
        /// Its service id.
        converter: String,
    },
    /// One thing to play on a television of the house (ADR 50): a game of a
    /// library or an application of a gaming computer, the televisions the
    /// reader may send it to, and what became of the last time they did.
    GameSend {
        /// The service id of the library or the computer.
        source: String,
        /// The game's id in the library.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<u64>,
        /// The application's place in the computer's declared list.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<usize>,
    },
    /// One game of the gaming computers (ADR 50): the computer it is played
    /// on and why, the others that have it, and the way to the player.
    GamePlay {
        /// The game, by the id of its tile.
        game: String,
        /// The computer the reader chose; the best one when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        computer: Option<String>,
    },
    /// The files of the reader's sources whose name holds a text
    /// (ADR 36).
    FileSearch {
        /// The text a name must hold, case ignored.
        #[serde(default)]
        q: String,
        /// One source, by its service id; every one of the reader's when
        /// absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
    /// The updates of the lab: what is old or vulnerable and what is
    /// planned for it (ADR 34).
    Updates,
    /// The outbox of communications (ADR 18, 32): every delivery, by state.
    Outbox {
        /// Only deliveries in this state (`pending`, `dead`...); every one
        /// when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
    },
    /// The reader's own notifications, and what they choose to be told of
    /// (ADR 15, 63).
    Notifications,
    /// A part of the settings (ADR 30), or one item of it (a service by
    /// id, or `new:<adapter>` for the form that adds one).
    Settings {
        /// The part.
        part: crate::settings::SettingsPart,
        /// The item, when the place is one item of the part.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
    },
    /// Get the applications: the programs the server keeps for the house's
    /// devices, the one for the reader's own first (ADR 59).
    Programs,
    /// One service's reach in detail: what is declared, what is observed,
    /// each finding with its correction (ADR 33).
    SecurityService {
        /// The service's id.
        service: String,
    },
    /// One project in detail (ADR 37): what waits for the owner, its
    /// roadmap, what is in progress, its pull requests and releases.
    Project {
        /// The project, `service/owner/name`.
        project: String,
    },
    /// Packages and images (ADR 91): every repository, or one of them, or
    /// one thing it holds with its versions.
    Packages {
        /// The repository, by its service id; every one when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository: Option<String>,
        /// One thing of it, as `kind:name`, such as `image:lab/site`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package: Option<String>,
    },
    /// How a device uses a repository of packages (ADR 91): the exact lines,
    /// for each system.
    PackageWays {
        /// The repository, by its service id.
        repository: String,
        /// The thing the lines name, as `kind:name`; none when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package: Option<String>,
    },
    /// Films and series (ADR 64): what the reader was watching, then a row
    /// for each library of the media sources they browse.
    MediaHome,
    /// One library of films or series, a page at a time.
    MediaLibrary {
        /// The media source's service id.
        source: String,
        /// The library's id in it.
        library: String,
        /// The first title of the page; the first page when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
    },
    /// One film, series, season or episode.
    MediaTitle {
        /// The media source's service id.
        source: String,
        /// The title's id in it.
        item: String,
    },
    /// Trust this house: the house's authority and the one right step for
    /// the reader's system (ADR 33).
    Trust,
    /// The lab's topology: its links and devices, the textual equivalent
    /// of the diagram.
    Topology,
    /// The network in one place (ADR 92): the map, the machines, the
    /// addresses, the connection and the alerts, each a tab of it.
    Network {
        /// The tab that is read; the map when absent.
        #[serde(default)]
        tab: crate::shell::launcher::NetworkTab,
    },
    /// The health checks of one group, or every one when absent.
    Checks {
        /// The group, when only one is listed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    /// The code in one place: the owner's active projects and every
    /// repository, each a tab of it.
    Code {
        /// The tab that is read; the projects when absent.
        #[serde(default)]
        tab: crate::shell::launcher::CodeTab,
        /// The text the repositories are filtered by.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        q: Option<String>,
    },
    /// One machine: what fills the measure that is shown (ADR 88).
    Machine {
        /// Its name, as the Infra screen says it.
        machine: String,
        /// The measure to show: the id of one that its figure offers; the
        /// memory when absent, or when it offers no such one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        measure: Option<String>,
    },
    /// One workload in detail (ADR 24): why it is, or is not, running.
    Workload {
        /// The service that reports it.
        source: String,
        /// Its scope in that source, a namespace on Kubernetes.
        scope: String,
        /// Its name.
        name: String,
        /// How many of the last log lines an operator asks for, when not the
        /// detail alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        logs: Option<usize>,
    },
    /// What was asked of the request managers, followed to where each request
    /// is now (ADR 64).
    MediaRequests,
    /// One search over the films and series the house has and what can be
    /// asked for (ADR 64).
    MediaAsk {
        /// The text searched for; none before anything was typed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        q: Option<String>,
    },
    /// One title of a request manager, with what can be chosen before asking
    /// for it: its seasons, and the language of a subtitle (ADR 64).
    MediaWanted {
        /// The request manager.
        source: String,
        /// The title in it: `movie-<id>` or `tv-<id>`.
        item: String,
    },
    /// A place this build does not know, sent by a newer server; drawn as
    /// plain text. The kernel never builds one.
    #[serde(other)]
    Unknown,
}

impl Target {
    /// Who may open it (ADR 22): a module's audience; members for a
    /// person's own conversation, decks (ADR 31) and notifications, whose use
    /// cases show each person only theirs, for the applications, which are every
    /// device's of the house, for trusting a device, which is public
    /// data, and for a screen of an app, which has its own audience; viewers for the pool's task and forms, the
    /// outbox, and a place this build does not know.
    #[must_use]
    pub fn audience(&self) -> crate::model::Audience {
        match self {
            Target::Module { module } => module.audience(),
            Target::Machine { .. } | Target::Workload { .. } => Module::Infra.audience(),
            // A person's own things: the use case shows each only theirs.
            Target::Conversation { .. }
            | Target::StudyDeck { .. }
            | Target::StudyDeckManage { .. }
            | Target::StudyCard { .. }
            | Target::StudyReview { .. }
            | Target::Folder { .. }
            | Target::File { .. }
            | Target::FileSearch { .. }
            // The use case shows the games only to whom the section is for.
            | Target::GameLibrary { .. }
            | Target::Converter { .. }
            | Target::GameSend { .. }
            | Target::GamePlay { .. }
            // What is for every device of the house (ADR 59), and what
            // `/trust` tells even to who is not signed in (ADR 33).
            | Target::Programs
            | Target::Trust
            // The use case shows an app only to whom it is for (ADR 87).
            | Target::AppScreen { .. }
            // Each person reads and chooses only their own (ADR 63), and
            // sees the devices of their own token.
            | Target::Notifications
            | Target::Devices => crate::model::Audience::Member,
            // The use case shows a project to a member only through its
            // declared section (ADR 37).
            Target::Project { .. } => crate::model::Audience::Member,
            // The projects' tab is for whoever may read the projects; the
            // repositories keep the audience of the Code module.
            Target::Code {
                tab: crate::shell::launcher::CodeTab::Projects,
                ..
            } => crate::model::Audience::Member,
            // The use case admits whoever browses media, each in their own
            // view (ADR 49, 64).
            Target::MediaHome
            | Target::MediaLibrary { .. }
            | Target::MediaTitle { .. }
            | Target::MediaRequests
            | Target::MediaAsk { .. }
            | Target::MediaWanted { .. } => crate::model::Audience::Member,
            _ => crate::model::Audience::Viewer,
        }
    }
}

/// One field of a [`Block::Form`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Field {
    /// The name it is sent under. `command` and `csrf` are never used.
    pub name: String,
    /// What it asks for, already translated.
    pub label: String,
    /// What kind of value it takes.
    pub kind: FieldKind,
    /// Whether it must be filled in.
    pub required: bool,
    /// What it holds now: a default, or what the person sent last time.
    pub value: String,
    /// A sentence that helps fill it in.
    pub hint: Option<String>,
    /// What is wrong with the value it holds.
    pub error: Option<String>,
    /// The heading of the group of fields it belongs to; consecutive fields
    /// with the same group are drawn together.
    pub group: Option<String>,
    /// When it is shown; always when absent. A front end that does not know
    /// it shows the field always, and the server drops what was sent for one
    /// that was not asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<FieldWhen>,
}

/// When a [`Field`] is shown: while another field of the same form holds one
/// of some values. While it is not shown its value is not sent, and it is not
/// required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FieldWhen {
    /// The name of the other field, a [`FieldKind::Choice`] of the same form.
    pub field: String,
    /// The values of that field it is shown with.
    pub is: Vec<String>,
}

impl FieldWhen {
    /// Whether the field is shown while the other one holds `value`.
    #[must_use]
    pub fn holds(&self, value: &str) -> bool {
        self.is.iter().any(|one| one == value)
    }
}

impl Field {
    /// A field named `name` of `kind`, empty, optional, with no hint.
    #[must_use]
    pub fn new(name: impl Into<String>, label: impl Into<String>, kind: FieldKind) -> Field {
        Field {
            name: name.into(),
            label: label.into(),
            kind,
            required: false,
            value: String::new(),
            hint: None,
            error: None,
            group: None,
            when: None,
        }
    }
}

/// What kind of value a [`Field`] takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum FieldKind {
    /// One line of text.
    Text,
    /// A whole number.
    Number {
        /// The smallest value it takes.
        min: Option<u64>,
        /// The largest value it takes.
        max: Option<u64>,
    },
    /// Several lines of text, one item on each.
    Lines,
    /// One of a few values.
    Choice {
        /// The values, in order.
        options: Vec<Choice>,
    },
    /// Any of a few values: none, one or several. What it holds, and what is
    /// sent, is one text with the values chosen separated by commas.
    Many {
        /// The values, in order; none of them has a comma.
        options: Vec<Choice>,
    },
    /// A value the front end sends back as it is, without showing it.
    Hidden,
    /// A calendar day, `YYYY-MM-DD`: no hour and no zone (ADR 87).
    Date {
        /// The first day it takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        /// The last day it takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// An exact number, held and sent as text with a dot (ADR 87).
    Decimal {
        /// The smallest value it takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        /// The largest value it takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        /// The most digits after the decimal mark.
        places: u8,
        /// The distance between two values it takes. With `min`, `max` and a
        /// value it may be set by sliding a ruler.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<String>,
        /// What it is counted in, shown beside it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    /// An exact amount of money, held and sent as text with a dot (ADR 87).
    Amount {
        /// The currency, three capital letters.
        currency: String,
        /// The smallest value it takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        /// The largest value it takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        /// The most digits after the decimal mark.
        places: u8,
    },
    /// A file sent to an app before the form is (ADR 87): what the field
    /// holds is the app's own name for it.
    File {
        /// The kinds it takes.
        kinds: Vec<FileKind>,
        /// The most bytes it takes.
        max_bytes: u64,
        /// Whether it asks for a photograph.
        camera: bool,
    },
    /// A kind this build does not know, sent by a newer server; drawn as
    /// [`FieldKind::Text`].
    #[serde(other)]
    Unknown,
}

/// A kind of file a [`FieldKind::File`] takes, told by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FileKind {
    /// JPEG, PNG or WebP.
    Image,
    /// PDF.
    Pdf,
    /// Plain text.
    Text,
    /// A kind this build does not know, sent by a newer server. The kernel
    /// never uses it.
    #[serde(other)]
    Unknown,
}

/// One of the values of a [`FieldKind::Choice`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Choice {
    /// What is sent.
    pub value: String,
    /// What a person reads, already translated.
    pub label: String,
}

impl Choice {
    /// A choice of `value`, shown as `label`.
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Choice {
        Choice {
            value: value.into(),
            label: label.into(),
        }
    }
}

/// One line of a [`Block::Log`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LogLine {
    /// Where it came from.
    pub stream: Stream,
    /// The text, without its line break.
    pub text: String,
}

/// Where a [`LogLine`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Stream {
    /// What the program wrote to its output.
    Output,
    /// What the program wrote to its error output.
    Error,
    /// What paapeOS, or the agent that ran the program, says about it.
    System,
    /// A stream this build does not know, sent by a newer server; drawn as
    /// [`Stream::Output`].
    #[serde(other)]
    Unknown,
}

/// What a [`Block::Notice`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// A tone this build does not know, sent by a newer server; drawn as
    /// plain text. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_from_a_newer_server_still_reads() {
        // Kinds this build does not know are read as `Unknown`, so a client
        // built against an older core draws the rest of the screen.
        let json = serde_json::json!({
            "module": "overview",
            "title": "Overview",
            "blocks": [
                {"type": "future_block", "title": "New", "anything": [1, 2]},
                {"type": "notice", "title": "", "tone": "future_tone", "text": "x",
                 "detail": null, "code": null},
                {"type": "cards", "title": "", "style": "future_style", "cards": []},
                {"type": "chart", "title": "", "note": null, "unit": "", "style": "future_style",
                 "start": 0, "step": 1, "series": [], "summary": "x"},
                {"type": "table", "title": "T", "note": null,
                 "columns": [{"label": "A", "numeric": false}],
                 "rows": [[
                    {"type": "future_cell", "value": 3},
                    {"type": "command", "label": "Go",
                     "command": {"action": "future_action", "id": 7}}
                 ]]}
            ]
        });
        let screen: Screen = serde_json::from_value(json).expect("reads");
        assert_eq!(screen.blocks[0], Block::Unknown);
        assert!(matches!(
            screen.blocks[1],
            Block::Notice {
                tone: Tone::Unknown,
                ..
            }
        ));
        assert!(matches!(
            screen.blocks[2],
            Block::Cards {
                style: CardStyle::Unknown,
                ..
            }
        ));
        assert!(matches!(
            screen.blocks[3],
            Block::Chart {
                style: ChartStyle::Unknown,
                ..
            }
        ));
        let Block::Table { rows, .. } = &screen.blocks[4] else {
            panic!("a table");
        };
        assert_eq!(rows[0][0], Cell::Unknown);
        assert!(matches!(
            rows[0][1],
            Cell::Command {
                command: Command::Unknown,
                ..
            }
        ));
    }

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
                            limit: None,
                            usual: None,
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
                                kind: WorkloadKind::Service,
                                source: "cluster".to_string(),
                                scope: "web".to_string(),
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
                            ..Meter::default()
                        }],
                        footer: Some("foot".to_string()),
                        url: None,
                        module: Some(Module::Infra),
                        target: None,
                        action: Some(Action {
                            label: "Open".to_string(),
                            url: "https://homelab.example/x".to_string(),
                            target: None,
                        }),
                        command: Some(CardCommand {
                            label: "Cancel".to_string(),
                            command: Command::call("media_request_cancel", serde_json::json!({})),
                        }),
                        image: Some("/api/v1/games/games/7/cover".to_string()),
                        icon: Some("wallet".to_string()),
                        mark: Some(Mark::Todo),
                        value: Some("3 of 4".to_string()),
                        picture: Some(Picture {
                            path: Some("/api/v1/x".to_string()),
                            alt: "The cover".to_string(),
                            ..Picture::default()
                        }),
                        ..Card::default()
                    }],
                },
                Block::Notice {
                    title: "Vault".to_string(),
                    tone: Tone::Failed,
                    text: "Failed".to_string(),
                    detail: None,
                    code: Some("[[services]]".to_string()),
                },
                Block::Countdown {
                    title: "Rest".to_string(),
                    ends_at: "2027-01-01T00:01:30Z".to_string(),
                    seconds: 90,
                    action: Some(Action {
                        label: "Next set".to_string(),
                        url: "https://gym.example.org/next".to_string(),
                        target: None,
                    }),
                },
                Block::Reading {
                    title: "Lesson".to_string(),
                    language: "ja".to_string(),
                    sentences: vec![ReadingSentence {
                        pieces: vec![
                            ReadingPiece {
                                text: "こんにちは".to_string(),
                                reading: Some("konnichiwa".to_string()),
                                target: Some(Target::Module {
                                    module: Module::Overview,
                                }),
                            },
                            ReadingPiece {
                                text: "。".to_string(),
                                reading: None,
                                target: None,
                            },
                        ],
                        sense: Some("Hello.".to_string()),
                    }],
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

    /// The pieces of ADR 87, in the JSON the record shows.
    #[test]
    fn the_pieces_of_an_app_s_screen_read_as_they_are_written() {
        let place = |screen: &str| {
            serde_json::json!({
                "kind": "app_screen", "app": "bookmarks", "screen": screen, "item": null
            })
        };
        let field = |kind: serde_json::Value| {
            serde_json::json!({ "name": "x", "label": "X", "kind": kind, "required": false,
                "value": "", "hint": null, "error": null, "group": null })
        };
        let written = serde_json::json!({ "module": "apps", "title": "All", "blocks": [
            { "type": "places", "app": "bookmarks", "name": "Bookmarks", "icon": "apps",
              "section": "apps", "places": [
                { "title": "All", "target": place("all"), "current": true },
                { "title": "By site", "target": place("by_site"), "current": false }
            ] },
            { "type": "main" },
            { "type": "form", "title": "", "note": null,
              "command": { "action": "open", "target": place("one") },
              "fields": [
                field(serde_json::json!({ "type": "date", "min": "2027-01-01" })),
                field(serde_json::json!({ "type": "decimal", "places": 1, "step": "0.1", "unit": "kg" })),
                field(serde_json::json!({ "type": "amount", "currency": "BRL", "places": 2 })),
                field(serde_json::json!({ "type": "file", "kinds": ["image", "pdf", "text"],
                    "max_bytes": 1024, "camera": true }))
              ], "submit": "Open", "error": null },
            { "type": "days", "title": "Last weeks", "note": null, "first": "2027-04-12",
              "series": [ { "label": "Walk", "days": ["done", "rest", "none"] } ], "summary": "s" },
            { "type": "chart", "title": "Weight", "note": null, "unit": "kg", "style": "line",
              "start": 0, "step": 86400, "series": [], "summary": "s",
              "axis": { "every": "day", "first": "2027-01-01", "labels": [] } }
        ] });
        let screen: Screen = serde_json::from_value(written.clone()).unwrap();
        assert!(!screen.blocks.contains(&Block::Unknown));
        assert_eq!(serde_json::to_value(&screen).unwrap(), written);
        // What is not said is not in the JSON: no screen of before changes.
        let card = serde_json::to_value(Card::default()).unwrap();
        for new in ["icon", "mark", "value", "picture"] {
            assert!(card.get(new).is_none(), "{new}");
        }
        // What an app sends of a picture, and a place without its item.
        let sent: Picture = serde_json::from_str(r#"{ "id": "cover-7" }"#).unwrap();
        assert_eq!(sent.id.as_deref(), Some("cover-7"));
        let bare = r#"{ "kind": "app_screen", "app": "a", "screen": "b" }"#;
        let bare: Target = serde_json::from_str(bare).unwrap();
        assert!(matches!(bare, Target::AppScreen { item: None, .. }));
        assert_eq!(bare.audience(), crate::model::Audience::Member);
        // A word of a newer server is one this build does not know.
        let newer: DayState = serde_json::from_str("\"moved\"").unwrap();
        assert_eq!(newer, DayState::Unknown);
    }

    /// A screen with the pieces a screen of the machine pool uses.
    fn pool_pieces() -> Screen {
        let mut name = Field::new("name", "Name", FieldKind::Text);
        name.required = true;
        name.value = "build".to_string();
        name.error = Some("Too long".to_string());
        name.group = Some("What runs".to_string());
        Screen {
            module: Module::Pool,
            title: "Pool".to_string(),
            blocks: vec![
                Block::Form {
                    title: "New task".to_string(),
                    note: None,
                    command: Command::SubmitTask,
                    fields: vec![
                        name,
                        Field::new("args", "Arguments", FieldKind::Lines),
                        Field::new(
                            "memory",
                            "Memory",
                            FieldKind::Number {
                                min: Some(1),
                                max: None,
                            },
                        ),
                        Field::new(
                            "retry",
                            "Retry",
                            FieldKind::Choice {
                                options: vec![Choice::new("never", "Never")],
                            },
                        ),
                        Field::new("key", "", FieldKind::Hidden),
                    ],
                    submit: "Submit".to_string(),
                    error: Some("Refused".to_string()),
                },
                Block::Log {
                    title: "Output".to_string(),
                    note: None,
                    lines: vec![
                        LogLine {
                            stream: Stream::Output,
                            text: "compiling".to_string(),
                        },
                        LogLine {
                            stream: Stream::Error,
                            text: "warning".to_string(),
                        },
                        LogLine {
                            stream: Stream::System,
                            text: "fenced".to_string(),
                        },
                    ],
                },
                Block::Table {
                    title: "Tasks".to_string(),
                    note: None,
                    columns: vec![Column::text("Task"), Column::text("")],
                    rows: vec![vec![
                        Cell::Open {
                            text: "#7 build".to_string(),
                            target: Target::Task { task: TaskId(7) },
                        },
                        Cell::Command {
                            label: "Drain".to_string(),
                            command: Command::DrainMachine {
                                machine: MachineId(2),
                                drain: true,
                            },
                        },
                    ]],
                },
                Block::Cards {
                    title: String::new(),
                    style: CardStyle::Panel,
                    cards: vec![Card {
                        title: "Enrol a machine".to_string(),
                        target: Some(Target::EnrolmentForm),
                        ..Card::default()
                    }],
                },
            ],
        }
    }

    #[test]
    fn the_pieces_of_the_pool_survive_a_json_round_trip() {
        let screen = pool_pieces();
        let json = serde_json::to_string(&screen).expect("serializes");
        let back: Screen = serde_json::from_str(&json).expect("deserializes");
        assert_eq!(back, screen);
        for command in [
            Command::CreateEnrolment,
            Command::SubmitTask,
            Command::CancelTask { task: TaskId(1) },
            Command::RetryTask { task: TaskId(1) },
            Command::DrainMachine {
                machine: MachineId(1),
                drain: false,
            },
        ] {
            let json = serde_json::to_string(&command).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), command);
        }
    }

    #[test]
    fn the_pieces_of_the_pool_have_the_documented_json() {
        let json = serde_json::to_value(pool_pieces()).unwrap();
        assert_eq!(json["module"], "pool");
        let form = &json["blocks"][0];
        assert_eq!(form["type"], "form");
        assert_eq!(form["command"]["action"], "submit_task");
        assert_eq!(form["fields"][0]["kind"]["type"], "text");
        assert_eq!(form["fields"][0]["group"], "What runs");
        assert_eq!(form["fields"][2]["kind"]["type"], "number");
        assert_eq!(form["fields"][2]["kind"]["min"], 1);
        assert_eq!(form["fields"][3]["kind"]["options"][0]["value"], "never");
        assert_eq!(form["fields"][4]["kind"]["type"], "hidden");
        let log = &json["blocks"][1];
        assert_eq!(log["type"], "log");
        assert_eq!(log["lines"][1]["stream"], "error");
        let open = &json["blocks"][2]["rows"][0][0];
        assert_eq!(open["type"], "open");
        assert_eq!(
            open["target"],
            serde_json::json!({"kind": "task", "task": 7})
        );
        let drain = &json["blocks"][2]["rows"][0][1]["command"];
        assert_eq!(
            drain,
            &serde_json::json!({"action": "drain_machine", "machine": 2, "drain": true})
        );
        assert_eq!(
            json["blocks"][3]["cards"][0]["target"],
            serde_json::json!({"kind": "enrolment_form"})
        );
    }

    #[test]
    fn pieces_of_the_pool_from_a_newer_server_still_read() {
        let json = serde_json::json!({
            "module": "pool",
            "title": "Pool",
            "blocks": [
                {"type": "form", "title": "", "note": null,
                 "command": {"action": "future_action"},
                 "fields": [{"name": "x", "label": "X", "kind": {"type": "colour"},
                             "required": false, "value": "", "hint": null,
                             "error": null, "group": null}],
                 "submit": "Go", "error": null},
                {"type": "log", "title": "", "note": null,
                 "lines": [{"stream": "future_stream", "text": "x"}]},
                {"type": "table", "title": "", "note": null, "columns": [],
                 "rows": [[{"type": "open", "text": "x", "target": {"kind": "future"}}]]},
                {"type": "cards", "title": "", "style": "panel",
                 "cards": [{"title": "Old card", "lines": [], "meters": []}]}
            ]
        });
        let screen: Screen = serde_json::from_value(json).expect("reads");
        let Block::Form {
            command, fields, ..
        } = &screen.blocks[0]
        else {
            panic!("a form");
        };
        assert_eq!(*command, Command::Unknown);
        assert_eq!(fields[0].kind, FieldKind::Unknown);
        let Block::Log { lines, .. } = &screen.blocks[1] else {
            panic!("a log");
        };
        assert_eq!(lines[0].stream, Stream::Unknown);
        let Block::Table { rows, .. } = &screen.blocks[2] else {
            panic!("a table");
        };
        assert!(matches!(
            rows[0][0],
            Cell::Open {
                target: Target::Unknown,
                ..
            }
        ));
        let Block::Cards { cards, .. } = &screen.blocks[3] else {
            panic!("cards");
        };
        assert_eq!(cards[0].target, None, "a card without a target still reads");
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
        assert_eq!(command["command"]["kind"], "service");
        assert_eq!(command["command"]["source"], "cluster");
        assert_eq!(command["command"]["scope"], "web");
        assert_eq!(
            command["command"]["namespace"], "web",
            "still written for 0.9"
        );
        // A command from an older server, with its namespace, still reads.
        let older: Command = serde_json::from_value(serde_json::json!({
            "action": "restart_workload", "kind": "Deployment", "namespace": "web", "name": "site"
        }))
        .unwrap();
        let (kind, workload) = older.restart_target().unwrap();
        assert_eq!(kind, WorkloadKind::Service);
        assert_eq!(workload.scope, "web");
        assert_eq!(json["blocks"][1]["rows"][0][8]["type"], "empty");
        assert_eq!(json["blocks"][2]["cards"][0]["module"], "infra");
        assert_eq!(json["blocks"][3]["tone"], "failed");
        assert_eq!(json["blocks"][4]["type"], "countdown");
        assert_eq!(json["blocks"][4]["ends_at"], "2027-01-01T00:01:30Z");
        assert_eq!(json["blocks"][4]["seconds"], 90);
        assert_eq!(json["blocks"][4]["action"]["label"], "Next set");
        assert_eq!(json["blocks"][5]["type"], "reading");
        assert_eq!(json["blocks"][5]["language"], "ja");
        assert_eq!(
            json["blocks"][5]["sentences"][0]["pieces"][0]["text"],
            "こんにちは"
        );
        assert_eq!(
            json["blocks"][5]["sentences"][0]["pieces"][0]["reading"],
            "konnichiwa"
        );
        assert_eq!(json["blocks"][5]["sentences"][0]["sense"], "Hello.");
    }

    #[test]
    fn a_reading_without_optional_fields_leaves_them_out_and_a_newer_one_still_reads() {
        let block = Block::Reading {
            title: "Lesson".to_string(),
            language: "pt-BR".to_string(),
            sentences: vec![ReadingSentence {
                pieces: vec![ReadingPiece {
                    text: "Olá".to_string(),
                    reading: None,
                    target: None,
                }],
                sense: None,
            }],
        };
        let json = serde_json::to_value(&block).unwrap();
        assert!(json["sentences"][0].get("sense").is_none(), "{json}");
        assert!(
            json["sentences"][0]["pieces"][0].get("reading").is_none(),
            "{json}"
        );
        assert!(
            json["sentences"][0]["pieces"][0].get("target").is_none(),
            "{json}"
        );
        let newer = serde_json::json!({
            "type": "reading", "title": "Lesson", "language": "pt-BR",
            "sentences": [{"pieces": [{"text": "Olá", "stress": 1}], "audio": "a.mp3"}],
            "note": "future"
        });
        assert_eq!(serde_json::from_value::<Block>(newer).unwrap(), block);
    }

    #[test]
    fn punctuation_is_joined_and_words_are_not() {
        let punctuation = |text: &str| ReadingPiece {
            text: text.to_string(),
            reading: None,
            target: None,
        };
        assert!(punctuation("。").is_punctuation());
        assert!(punctuation(", ").is_punctuation());
        assert!(!punctuation("word").is_punctuation());
        assert!(!punctuation("こんにちは").is_punctuation());
        assert!(!punctuation("").is_punctuation());
    }

    #[test]
    fn a_countdown_without_an_action_leaves_it_out_and_a_newer_one_still_reads() {
        let block = Block::Countdown {
            title: "Rest".to_string(),
            ends_at: "2027-01-01T00:01:30Z".to_string(),
            seconds: 90,
            action: None,
        };
        let json = serde_json::to_value(&block).unwrap();
        assert!(json.get("action").is_none(), "{json}");
        let newer = serde_json::json!({
            "type": "countdown", "title": "Rest", "ends_at": "2027-01-01T00:01:30Z",
            "seconds": 90, "audio": "bell"
        });
        assert_eq!(
            serde_json::from_value::<Block>(newer).unwrap(),
            Block::Countdown {
                title: "Rest".into(),
                ends_at: "2027-01-01T00:01:30Z".into(),
                seconds: 90,
                action: None,
            }
        );
    }

    #[test]
    fn a_field_says_when_it_is_shown_and_an_older_reader_still_reads() {
        let options = vec![Choice::new("mon", "Mon"), Choice::new("wed", "Wed")];
        let mut days = Field::new("days", "Days", FieldKind::Many { options });
        // Left out when there is none: the form reads as it did before.
        let plain = serde_json::to_value(&days).unwrap();
        assert!(plain.get("when").is_none(), "{plain}");
        assert_eq!(
            serde_json::from_value::<Field>(plain.clone()).unwrap(),
            days
        );
        days.when = Some(FieldWhen {
            field: "repeat".into(),
            is: vec!["weekly".into()],
        });
        let written = serde_json::to_value(&days).unwrap();
        assert_eq!(
            written["when"],
            serde_json::json!({ "field": "repeat", "is": ["weekly"] })
        );
        assert_eq!(serde_json::from_value::<Field>(written).unwrap(), days);
        // A member this build does not know is kept out of its way.
        let mut newer = plain;
        newer["shown_until"] = serde_json::json!("2027-01-31");
        newer["when"] =
            serde_json::json!({ "field": "repeat", "is": ["weekly"], "unless": ["never"] });
        assert_eq!(serde_json::from_value::<Field>(newer).unwrap(), days);
        let when = days.when.as_ref().unwrap();
        assert!(when.holds("weekly") && !when.holds("never") && !when.holds(""));
    }
}
