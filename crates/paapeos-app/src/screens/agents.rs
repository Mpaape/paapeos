//! The agents (ADR 88): one disc each, by whether it answers. What an agent
//! has in hand is not known here, and so is not said.

use super::inside::sentence;
use super::states::rows;
use super::{Texts, AGENTS_HINT};
use paapeos_core::model::{Agent, Health, Module};
use paapeos_core::presentation::figure::{Figure, Worker, WORKERS_MAX};
use paapeos_core::presentation::ui::{Block, Card, Fact, Screen};
use paapeos_core::Section;

/// How the workload of `agent` is, in words: `1 of 1 up`.
fn workload(tx: &Texts, agent: &Agent) -> Option<String> {
    match (&agent.workload, &agent.workload_ref) {
        (Some(workload), _) => Some(tx.with(
            "agents.up_of",
            &[
                ("ready", &workload.ready.to_string()),
                ("desired", &workload.desired.to_string()),
            ],
        )),
        (None, Some(_)) if agent.health == Health::Down => Some(tx.t("agents.no_workload")),
        _ => None,
    }
}

/// The same with its state before it, when it is not in order.
fn value(tx: &Texts, agent: &Agent) -> String {
    let state = match agent.health {
        Health::Up => None,
        Health::Down => Some(tx.t("figure.part_stopped")),
        Health::Degraded => Some(tx.t("figure.part_attention")),
        Health::Unknown => Some(tx.t("figure.part_unread")),
    };
    match (state, workload(tx, agent)) {
        // Where it should run there is nothing: that says it stopped.
        (Some(_), Some(gone)) if agent.workload.is_none() => gone,
        (Some(state), Some(workload)) => format!("{state} · {workload}"),
        (Some(said), None) | (None, Some(said)) => said,
        (None, None) => tx.t("agents.answers"),
    }
}

/// The agents screen: every declared AI agent and whether it answers.
pub fn agents(tx: &Texts, data: &Section<Vec<Agent>>) -> Screen {
    let bare = || Figure::Workers {
        workers: Vec::new(),
    };
    let blocks = match data {
        Section::Ready(agents) if !agents.is_empty() => known(tx, agents),
        Section::Failed(failure) => {
            let said = (tx.t("agents.off"), Some(tx.t("agents.off_note")));
            tx.silent(bare(), said, failure, Some(Module::Agents))
        }
        _ => {
            let (none, note) = (tx.t("agents.none"), tx.t("agents.none_note"));
            let mut blocks = tx.nothing(bare(), none, note, false);
            blocks.push(tx.not_configured(String::new(), AGENTS_HINT.to_string()));
            blocks
        }
    };
    tx.screen(Module::Agents, blocks)
}

/// The worst first where not all of them have a disc.
fn drawn(agents: &[Agent]) -> Vec<&Agent> {
    let mut all: Vec<&Agent> = agents.iter().collect();
    if all.len() > WORKERS_MAX {
        all.sort_by_key(|agent| match agent.health {
            Health::Down => 0,
            Health::Degraded => 1,
            Health::Unknown => 2,
            Health::Up => 3,
        });
    }
    all
}

fn known(tx: &Texts, agents: &[Agent]) -> Vec<Block> {
    let order = drawn(agents);
    let worker = |agent: &&Agent| Worker {
        name: agent.name.clone(),
        state: (agent.health != Health::Up).then_some(agent.health),
        step: None,
        steps: None,
        waits: false,
        note: (!agent.role.is_empty()).then(|| agent.role.clone()),
        value: Some(value(tx, agent)),
        opens: agent.url.is_some(),
    };
    let figure = Figure::Workers {
        workers: order.iter().map(worker).collect(),
    };
    let answer = answer(tx, agents);
    let summary = match &answer {
        Block::Hero { headline, .. } => headline.clone(),
        _ => String::new(),
    };
    let card = |agent: &&Agent| Card {
        title: agent.name.clone(),
        subtitle: (!agent.role.is_empty()).then(|| agent.role.clone()),
        value: Some(value(tx, agent)),
        status: (agent.health != Health::Up).then(|| tx.status(agent.health)),
        url: agent.url.clone(),
        ..Card::default()
    };
    let title = tx.count("agents.count", agents.len() as u64);
    let mut blocks = vec![figure.block(&summary), answer];
    blocks.extend(rows(title, order.iter().map(card).collect()));
    blocks
}

/// How many answer, and which one does not.
fn answer(tx: &Texts, agents: &[Agent]) -> Block {
    let count = agents.len() as u64;
    let of = |health| agents.iter().filter(move |agent| agent.health == health);
    let up = of(Health::Up).count() as u64;
    if of(Health::Unknown).count() as u64 == count {
        // Nobody could be asked: no number says that better.
        return sentence(
            Health::Unknown,
            tx.t("agents.unread"),
            tx.t("agents.unread_note"),
        );
    }
    let named = |key: &str, agent: &Agent| tx.with(key, &[("name", &agent.name)]);
    let wrong = [
        (Health::Down, "place.off"),
        (Health::Degraded, "figure.thing_attention"),
        (Health::Unknown, "figure.unread"),
    ];
    let first = wrong
        .into_iter()
        .find_map(|(health, key)| Some((of(health).next()?, key)));
    let (headline, note) = match first {
        Some((agent, key)) => (
            named(key, agent),
            match (&agent.workload, workload(tx, agent)) {
                (Some(_), Some(said)) => tx.with("agents.its_workload", &[("said", &said)]),
                (None, Some(_)) => tx.t("agents.lost_workload"),
                _ => String::new(),
            },
        ),
        None => (tx.count("agents.all_answer", count), String::new()),
    };
    Block::Hero {
        eyebrow: note,
        headline,
        health: first.map_or(Health::Up, |(agent, _)| agent.health),
        facts: vec![Fact {
            value: up.to_string(),
            label: tx.with("place.of", &[("n", &count.to_string())]),
        }],
    }
}
