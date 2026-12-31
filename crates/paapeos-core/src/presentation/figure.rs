//! The figure of a screen ([`Block::Figure`], ADR 88): the one picture that
//! answers the screen's question, said as data. A figure says a kind of thing
//! (things against their limits, a whole and its parts, a day and what failed
//! in it) and its numbers, never a colour, a size or a place. Each front end
//! draws it in its own material: SVG, the cells of a terminal, or not at all,
//! since the blocks that follow it hold the same content.
//!
//! Only the kernel builds one: a module's use case with its screen, and the
//! core from the pieces an app sent. One an app sends is dropped.
//!
//! What is not known is absent, or `null` in a list of points: never a zero.
//! A state that is absent means in order.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::presentation::figure::{Deck, Figure};
//! use paapeos_core::presentation::ui::Block;
//!
//! let figure = Figure::Decks {
//!     decks: vec![Deck { name: "Networks".into(), due: 8, done: 5 }],
//!     ahead: vec![8, 3],
//! };
//! let json = serde_json::to_value(figure.block("3 of 8 cards left today.")).unwrap();
//! assert_eq!(json["type"], "figure");
//! assert_eq!(json["figure"]["kind"], "decks");
//! let newer = r#"{ "kind": "of_a_newer_server", "things": [] }"#;
//! assert_eq!(serde_json::from_str::<Figure>(newer).unwrap(), Figure::Unknown);
//! ```

mod clean;

use super::ui::{Axis, Block, Mark, Named, Target};
use crate::model::Health;
use serde::{Deserialize, Serialize};

pub use clean::{
    AHEAD_MAX, ARRIVING_MAX, DECKS_MAX, DEVICES_MAX, HISTORY_MAX, LANES_MAX, LANE_STEPS_MAX,
    MEASURES_MAX, NAME_MAX_BYTES, NODES_MAX, NOTE_MAX_BYTES, PARTS_MAX, POOLS_MAX, PROVIDERS_MAX,
    RATES_MAX, REFUSED_MAX, RUNNING_MAX, RUNS_MAX, SLOTS_MAX, SPANS_MAX, SPOTS_MAX, STEPS_MAX,
    SUMMARY_MAX_BYTES, TASKS_MAX, THINGS_MAX, TRACE_MAX, WORKERS_MAX,
};

/// What a [`Block::Figure`] shows, by kind (ADR 88). In JSON the kind is in
/// the field `kind`. Built with every limit applied by [`Figure::block`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Figure {
    /// Things, each with the same few measures against a limit.
    Gauges {
        /// The names of the measures, from 1 to 4.
        measures: Vec<String>,
        /// The things, in an order that does not change by itself.
        things: Vec<Gauged>,
    },
    /// One measure of one thing, and what fills it or how it went.
    Load {
        /// The name of the measure.
        measure: String,
        /// What `percent` is written with, such as `%` or `°C`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        unit: String,
        /// The measure now, on a scale from 0 to 100; absent when it was not
        /// read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percent: Option<f64>,
        /// From where it asks for attention.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<f64>,
        /// What it was a day before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<f64>,
        /// What fills it, when that is known. Past [`PARTS_MAX`] the smallest
        /// are one part, without a name unless the use case gave it one.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<Part>,
        /// How it went, for a measure that nothing fills.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        history: Option<History>,
        /// The measures a person may choose, this one among them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        others: Vec<Measure>,
    },
    /// Things joined by paths that carry something.
    Links {
        /// The things.
        nodes: Vec<Node>,
        /// The paths between them.
        links: Vec<Link>,
        /// What came in over the last hour, a point a minute, oldest first,
        /// in bytes per second.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        received: Vec<Option<f64>>,
        /// What went out, as `received`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sent: Vec<Option<f64>>,
        /// The ids of the resolvers that answer differently.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        disagree: Vec<String>,
    },
    /// Where each thing of the network is joined, and what runs on it
    /// (ADR 92): a tree, from the outside in.
    Map {
        /// The things. What one is joined to stands before it.
        spots: Vec<Spot>,
    },
    /// Pools of room, and the devices under them.
    Store {
        /// The pools, the ones to show first, first.
        pools: Vec<Pool>,
        /// The devices, grouped by the machine that holds them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        devices: Vec<DeviceGroup>,
    },
    /// The 24 hours up to now, and what failed in them.
    Day {
        /// When the day ends, seconds since 1970, UTC.
        now: u64,
        /// From when anything is known of it, when that is within the day:
        /// what was before it was not read. `now` when nothing is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
        /// The kind of program it is the day of, when it is of one: a front
        /// end that has the mark of that program shows it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        program: Option<String>,
        /// The mean response of each quarter of an hour in milliseconds,
        /// oldest first; empty when none is kept.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        slots: Vec<Option<f64>>,
        /// What failed.
        spans: Vec<Span>,
    },
    /// Things by how far they can be reached from.
    Reach {
        /// The things.
        things: Vec<Reached>,
        /// Refused connections by the direction they came from; empty when
        /// nobody counts them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refused: Vec<u64>,
    },
    /// A title in play, and what arrives.
    Playing {
        /// The title; absent when nothing plays.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Its picture: a path on this server.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<String>,
        /// The device it plays on.
        #[serde(default, rename = "where", skip_serializing_if = "Option::is_none")]
        place: Option<String>,
        /// How much of it has gone by, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<f64>,
        /// The minutes left.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        left: Option<u32>,
        /// What arrives.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arriving: Vec<Arriving>,
    },
    /// How much of a set is behind.
    Phase {
        /// How many things there are.
        total: u32,
        /// How many of them are behind.
        behind: u32,
        /// How many of those are urgent.
        urgent: u32,
        /// The job that brings one forward, while it runs or after it failed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<Job>,
    },
    /// Things a person does today.
    Tasks {
        /// The things, in the person's order.
        tasks: Vec<Task>,
        /// The week of today, Monday first: the shares of each day, `null`
        /// for one that has not come.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        week: Vec<Option<Vec<f64>>>,
    },
    /// A value over days, against a plan or within a range.
    Trace {
        /// The value of each period, oldest first.
        points: Vec<Option<f64>>,
        /// What was planned for each of them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        plan: Vec<Option<f64>>,
        /// Where the value usually is, the lower first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<[f64; 2]>,
        /// The value to reach.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<f64>,
        /// A second value of each period, drawn as bars.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        days: Vec<Option<f64>>,
        /// The value at the start, that `points` is what is left of.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole: Option<f64>,
        /// The periods, as an [`Axis`] says them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<Axis>,
        /// Points with a word each.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        named: Vec<Named>,
        /// The name of a part that is past its own limit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        over: Option<String>,
    },
    /// Agents, and the job each has in hand.
    Workers {
        /// The agents.
        workers: Vec<Worker>,
    },
    /// What a pool is committed to.
    Queue {
        /// All it offers, in the unit of every amount here.
        capacity: f64,
        /// The jobs that run.
        running: Vec<Running>,
        /// How many wait.
        waiting: u32,
        /// How many ended well not long ago.
        done: u32,
        /// How many failed not long ago.
        failed: u32,
        /// Who offers the capacity.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        providers: Vec<Provider>,
    },
    /// Sets of things due today, and how far each was done.
    Decks {
        /// The sets.
        decks: Vec<Deck>,
        /// How many fall due on each of the next days, today first.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ahead: Vec<u32>,
    },
    /// Things by the ordered steps that what they hold is in, and what of it
    /// waits for somebody.
    Board {
        /// The names of the steps, in order, the last one the end.
        steps: Vec<String>,
        /// The things.
        things: Vec<Lane>,
    },
    /// A kind this build does not know, sent by a newer server: no figure is
    /// drawn, and the blocks that follow are the screen. The kernel never
    /// builds one.
    #[serde(other)]
    Unknown,
}

impl Figure {
    /// Whether it holds nothing to draw: its place is then drawn hollow, and
    /// the answer of the screen says why. Only for the kinds a screen has
    /// before anything was read, connected or made.
    #[must_use]
    pub fn is_bare(&self) -> bool {
        match self {
            Figure::Gauges { things, .. } => things.is_empty(),
            Figure::Store { pools, devices } => pools.is_empty() && devices.is_empty(),
            Figure::Reach { things, .. } => things.is_empty(),
            Figure::Phase { total, .. } => *total == 0,
            Figure::Queue { providers, .. } => providers.is_empty(),
            Figure::Load {
                percent,
                parts,
                history,
                ..
            } => percent.is_none() && parts.is_empty() && history.is_none(),
            Figure::Day { now, .. } => *now == 0,
            Figure::Playing {
                title, arriving, ..
            } => title.is_none() && arriving.is_empty(),
            Figure::Trace {
                points, plan, days, ..
            } => points.is_empty() && plan.is_empty() && days.is_empty(),
            Figure::Workers { workers } => workers.is_empty(),
            Figure::Decks { decks, .. } => decks.is_empty(),
            Figure::Board { things, .. } => things.is_empty(),
            _ => false,
        }
    }

    /// The block that carries this figure, [cleaned](Figure::clean), with
    /// `summary`: the figure in words, in the reader's language, cut at
    /// [`SUMMARY_MAX_BYTES`].
    #[must_use]
    pub fn block(self, summary: &str) -> Block {
        Block::Figure {
            summary: super::format::clean_to(summary, SUMMARY_MAX_BYTES),
            figure: self.clean(),
        }
    }
}

/// One thing of [`Figure::Gauges`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Gauged {
    /// Its name.
    pub name: String,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// One value for each measure, in their order; `null` where not read.
    pub values: Vec<Option<Reading>>,
}

/// One value of a [`Gauged`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Reading {
    /// The value, in percent.
    pub percent: f64,
    /// From where it asks for attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
}

/// One part of what fills a [`Figure::Load`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Part {
    /// Its name.
    pub name: String,
    /// How much of the whole it takes, from 0 to 1.
    pub share: f64,
    /// The same in words, such as `5.9 GB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// How the measure of a [`Figure::Load`] went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct History {
    /// Seconds between two points, at least 1.
    pub every: u32,
    /// The values, oldest first, on the scale of `percent`.
    pub points: Vec<Option<f64>>,
    /// After how many more periods it is full, for a store that fills at the
    /// pace of these points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_in: Option<u32>,
}

/// One measure a person may choose to see as a [`Figure::Load`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Measure {
    /// The name it is asked for by.
    pub id: String,
    /// Its name for a person.
    pub name: String,
    /// The measure now; absent when it was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    /// From where it asks for attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
}

/// One thing of [`Figure::Links`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Node {
    /// What the paths call it, once in a figure.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What it is there for.
    pub role: Role,
    /// How many equal things it stands for; absent for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
}

/// What a [`Node`] is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Role {
    /// What is beyond the network: the internet.
    Outside,
    /// What joins the network to the outside.
    Router,
    /// What answers names.
    Resolver,
    /// A machine.
    Machine,
    /// A service of a machine.
    Service,
    /// A role this build does not know, sent by a newer server; drawn as
    /// [`Role::Machine`]. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// One path of [`Figure::Links`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Link {
    /// The id of the node it starts at.
    pub from: String,
    /// The id of the node it ends at.
    pub to: String,
    /// What it carries now, in bytes per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
}

/// One thing of [`Figure::Map`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Spot {
    /// What the others call it, once in a figure.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What it is.
    pub what: What,
    /// The id of what it is joined to; absent for the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// How it is joined; absent when nobody told, and then it is only known
    /// to be on the same network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Join>,
    /// What the operator wrote of that cable, such as its speed, or what the
    /// machine reads of its own end of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// How many equal things it stands for; absent for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// What runs on it, what needs somebody first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// What a [`Spot`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum What {
    /// The internet.
    Outside,
    /// What joins the network to it.
    Router,
    /// What joins cables.
    Switch,
    /// What gives a wireless network.
    Wireless,
    /// A place where branches of the network were measured to meet (ADR 94):
    /// a switch or the ports of the router, not known which.
    Point,
    /// The network itself, for what nobody said how it is joined.
    Network,
    /// A machine.
    Machine,
    /// A machine whose work is to keep files.
    Storage,
    /// A printer or a scanner.
    Printer,
    /// A television or another player.
    Media,
    /// A game console.
    Console,
    /// A phone or a tablet.
    Phone,
    /// Devices that are only seen by their address.
    Devices,
    /// Something this build does not know, sent by a newer server; drawn as
    /// a machine. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// How a [`Spot`] is joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Join {
    /// By a cable that was declared, or that a neighbour reported.
    Cable,
    /// As the network measured (ADR 94): its branch surely leaves the point
    /// it hangs from. What is on that branch is not known.
    Measured,
    /// Without one.
    Wireless,
    /// In a way this build does not know, sent by a newer server; drawn as a
    /// cable. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// What runs on a [`Spot`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Run {
    /// Its name.
    pub name: String,
    /// The id of its service in the registry, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// The host that opens it, with its port when that has to be said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl Run {
    /// Its name, and the host that opens it after it.
    #[must_use]
    pub fn told(&self) -> String {
        match &self.address {
            Some(address) => format!("{} \u{b7} {address}", self.name),
            None => self.name.clone(),
        }
    }
}

/// One pool of [`Figure::Store`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Pool {
    /// Its name.
    pub name: String,
    /// All it holds, in bytes.
    pub capacity: u64,
    /// What is in it, by kind.
    pub parts: Vec<Stored>,
    /// The percent from which it asks for attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// The percent it was at a month before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<f64>,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
}

/// One kind of thing a [`Pool`] holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Stored {
    /// Its name.
    pub name: String,
    /// The room it takes.
    pub bytes: u64,
}

/// The devices of one machine in [`Figure::Store`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeviceGroup {
    /// The name of the machine.
    pub machine: String,
    /// Its devices.
    pub devices: Vec<Device>,
}

/// One device of a [`DeviceGroup`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Device {
    /// Its state by its own report; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// The life it has left, from 0 to 1; absent when it does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<f64>,
}

/// One failure of a [`Figure::Day`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Span {
    /// What failed.
    pub name: String,
    /// When it began, seconds since 1970, UTC.
    pub from: u64,
    /// When it ended; absent while it lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u64>,
    /// Whether it is over and in order again.
    #[serde(default)]
    pub solved: bool,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// One thing of [`Figure::Reach`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Reached {
    /// Its name.
    pub name: String,
    /// From how far it answers.
    pub reach: Extent,
    /// How far it was declared to answer, when that is less than `reach`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Extent>,
    /// Whether that was declared.
    #[serde(default)]
    pub declared: bool,
    /// Whether it was measured: when not, `reach` is only what was declared.
    #[serde(default)]
    pub measured: bool,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// From how far a [`Reached`] thing answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Extent {
    /// Its own server only.
    Server,
    /// The local network.
    Network,
    /// The network and those that join it from outside by a VPN.
    Vpn,
    /// Anywhere outside it.
    Outside,
    /// A reach this build does not know, sent by a newer server; drawn as not
    /// measured. The kernel never uses it.
    #[serde(other)]
    Unknown,
}

/// One title that arrives, in [`Figure::Playing`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Arriving {
    /// Its name.
    pub title: String,
    /// Its picture: a path on this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// How much of it is here, from 0 to 1.
    pub share: f64,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// The job of a [`Figure::Phase`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Job {
    /// What it works on.
    pub name: String,
    /// The names of its steps, in order.
    pub steps: Vec<String>,
    /// The step it is at, counted from 0; the count of `steps` when all are
    /// done.
    pub at: u32,
    /// Whether it stopped at that step.
    #[serde(default)]
    pub failed: bool,
}

/// One thing to do, of [`Figure::Tasks`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Task {
    /// Its name.
    pub name: String,
    /// How much of it is done, from 0 to 1.
    pub share: f64,
    /// The same in words, such as `1.2 of 2 L`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Its state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
}

/// One agent of [`Figure::Workers`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Worker {
    /// Its name.
    pub name: String,
    /// Its state; absent when in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// The step of the job in hand, counted from 0; absent at rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// How many steps that job has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Whether it waits for a person.
    #[serde(default)]
    pub waits: bool,
    /// What it is there for, in the words of whoever declared it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How it is, in words, such as `1 of 1 up`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Whether it has pages of its own, which its row in the list opens.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opens: bool,
}

/// One job that runs, of [`Figure::Queue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Running {
    /// Its name.
    pub name: String,
    /// What it holds of the capacity.
    pub amount: f64,
}

/// One that offers capacity to a [`Figure::Queue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Provider {
    /// Its name.
    pub name: String,
    /// What it offers.
    pub amount: f64,
    /// What of it may still be given out; absent when nobody said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free: Option<f64>,
    /// Whether it takes new work.
    pub accepting: bool,
}

/// One set of [`Figure::Decks`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Deck {
    /// Its name.
    pub name: String,
    /// How many are due today, the done ones among them.
    pub due: u32,
    /// How many of them were done.
    pub done: u32,
}

/// One thing of [`Figure::Board`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Lane {
    /// Its name.
    pub name: String,
    /// What it goes towards, such as a milestone and its day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How much of what it holds is in each step, in the order of `steps`.
    pub counts: Vec<u32>,
    /// How many of those wait for somebody.
    #[serde(default)]
    pub waiting: u32,
    /// How many of those failed a check.
    #[serde(default)]
    pub failing: u32,
    /// Its state; absent when in order. One that was not read is unknown, and
    /// its counts say nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Health>,
    /// Where it leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

#[cfg(test)]
mod tests;
