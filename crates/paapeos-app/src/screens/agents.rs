//! The agents (ADR 88): one disc each, by whether it answers. What an agent
//! has in hand is not known here, and so is not said.

use super::inside::sentence;
use super::states::rows;
use super::{Texts, AGENTS_HINT};
use paapeos_core::model::{Agent, Health, Module};
use paapeos_core::presentation::figure::{Figure, Worker, WORKERS_MAX};
use paapeos_core::presentation::ui::{Block, Card, Fact, Screen, Target};
use paapeos_core::Section;

/// How the workload of `agent` is, in words: `1 of 1 up`. A count that says
/// every replica is up is left out when the agent itself is not, so the two
/// do not contradict each other.
fn workload(tx: &Texts, agent: &Agent) -> Option<String> {
    match (&agent.workload, &agent.workload_ref) {
        (Some(workload), _) if agent.health == Health::Up || workload.ready < workload.desired => {
            Some(tx.with(
                "agents.up_of",
                &[
                    ("ready", &workload.ready.to_string()),
                    ("desired", &workload.desired.to_string()),
                ],
            ))
        }
        (Some(_), _) => None,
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

/// Where an agent's card leads: the detail of its workload inside paapeOS,
/// when the workload is known. Its `url` is asked only to know whether it
/// answers, and is never a page a person opens.
fn detail(agent: &Agent) -> Option<Target> {
    agent.workload.as_ref().map(|workload| {
        let reference = workload.reference();
        Target::Workload {
            source: reference.source,
            scope: reference.scope,
            name: reference.name,
            logs: None,
        }
    })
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
        opens: detail(agent).is_some(),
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
        target: detail(agent),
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

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Workload, WorkloadKind};
    use paapeos_core::presentation::i18n::{I18n, Lang};

    fn screen(health: Health, ready: u64, desired: u64) -> Screen {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let agent = Agent {
            name: "Hermes".into(),
            role: "Answers questions".into(),
            url: None,
            workload_ref: Some("ai/hermes".into()),
            workload: Some(Workload {
                source: "cluster".into(),
                scope: "ai".into(),
                name: "hermes".into(),
                kind: WorkloadKind::Replicated,
                ready,
                desired,
                verbs: Vec::new(),
                rollout: None,
            }),
            health,
            checked_at: None,
        };
        let data: Section<Vec<Agent>> = Section::Ready(vec![agent]);
        agents(&tx, &data)
    }

    fn value(screen: &Screen) -> String {
        screen
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Cards { cards, .. } => cards[0].value.clone(),
                _ => None,
            })
            .unwrap()
    }

    fn note(screen: &Screen) -> String {
        screen
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Hero { eyebrow, .. } => Some(eyebrow.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_stopped_agent_does_not_say_its_workload_is_all_up() {
        let screen = screen(Health::Down, 1, 1);
        assert_eq!(value(&screen), "stopped");
        assert_eq!(note(&screen), "");
    }

    #[test]
    fn an_agent_that_answers_shows_its_workload_count() {
        let screen = screen(Health::Up, 1, 1);
        assert_eq!(value(&screen), "1 of 1 up");
    }

    #[test]
    fn a_stopped_agent_with_a_missing_replica_keeps_the_count() {
        let screen = screen(Health::Down, 0, 1);
        assert_eq!(value(&screen), "stopped · 0 of 1 up");
        assert_eq!(note(&screen), "Its workload has 0 of 1 up.");
    }

    #[test]
    fn a_card_leads_to_its_workload_and_never_to_its_health_address() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let agent = |name: &str, url: Option<&str>, found: bool| Agent {
            name: name.into(),
            role: String::new(),
            url: url.map(Into::into),
            workload_ref: found.then(|| "ai/memory".into()),
            workload: found.then(|| Workload {
                source: "cluster".into(),
                scope: "ai".into(),
                name: "memory".into(),
                kind: WorkloadKind::Replicated,
                ready: 1,
                desired: 1,
                verbs: Vec::new(),
                rollout: None,
            }),
            health: Health::Up,
            checked_at: None,
        };
        let data = Section::Ready(vec![
            agent("Memory", Some("http://example.org/healthz"), true),
            agent("Code", None, true),
            agent("Probe", Some("http://example.org/healthz"), false),
        ]);
        let screen = agents(&tx, &data);
        let cards: Vec<&Card> = screen
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Cards { cards, .. } => Some(cards.iter().collect()),
                _ => None,
            })
            .unwrap();
        assert_eq!(cards.len(), 3);
        for card in &cards[..2] {
            assert_eq!(
                card.target,
                Some(Target::Workload {
                    source: "cluster".into(),
                    scope: "ai".into(),
                    name: "memory".into(),
                    logs: None,
                })
            );
        }
        assert_eq!(cards[2].target, None);
        let workers = screen
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Figure {
                    figure: Figure::Workers { workers },
                    ..
                } => Some(workers),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            workers
                .iter()
                .map(|worker| worker.opens)
                .collect::<Vec<_>>(),
            [true, true, false]
        );
    }
}
