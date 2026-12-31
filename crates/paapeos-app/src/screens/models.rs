//! The models (ADR 88): which are stored here and how much each takes, as a
//! whole and its parts, and what is arriving.

use super::inside::site;
use super::states::rows;
use super::{speed, Texts};
use crate::{MachineLearning, ModelSource};
use paapeos_core::model::{
    Health, Model, ModelTransfer, ModelTransferState, ModelTransfers, Module,
};
use paapeos_core::presentation::figure::{Figure, Part};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Card, Fact, Mark, Meter, Screen, Target};
use paapeos_core::section::Failure;
use paapeos_core::service::Capability;
use paapeos_core::Section;

/// The figure of a source: what is stored, by model.
fn load(tx: &Texts, percent: Option<f64>, parts: Vec<Part>) -> Figure {
    Figure::Load {
        measure: tx.t("ml.stored"),
        unit: "%".into(),
        percent,
        limit: None,
        before: None,
        parts,
        history: None,
        others: Vec::new(),
    }
}

fn stored(models: &[Model]) -> u64 {
    models.iter().filter_map(|model| model.stored_bytes).sum()
}

/// `part` of `whole`, from 0 to 1.
fn share(part: u64, whole: u64) -> f64 {
    // The precision lost above 2^53 bytes does not show in a share.
    #[allow(clippy::cast_precision_loss)]
    let share = part as f64 / whole.max(1) as f64;
    share.min(1.0)
}

/// `owner/name` without its owner.
fn short(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// Whether only some of `model` is here.
fn partial(model: &Model) -> bool {
    let here = model.stored_bytes.filter(|here| *here > 0);
    here.zip(model.total_bytes)
        .is_some_and(|(here, all)| here < all)
}

/// `3.1 of 5 GB`, or the one size that is known.
fn sizes(tx: &Texts, here: Option<u64>, all: Option<u64>) -> Option<String> {
    let bytes = |size| format::bytes(tx.lang, size);
    match (here, all) {
        (Some(here), Some(all)) if here < all => Some(tx.with(
            "place.part_of",
            &[("part", &bytes(here)), ("whole", &bytes(all))],
        )),
        (Some(size), _) | (None, Some(size)) => Some(bytes(size)),
        (None, None) => None,
    }
}

/// The models screen: the models of every model server and hub.
pub fn machine_learning(tx: &Texts, data: &MachineLearning) -> Screen {
    let blocks = blocks(tx, &data.sources);
    let again = Target::Module { module: Module::Ml };
    let blocks = tx.settle_failures(blocks, "ml.off_what", again);
    tx.screen(Module::Ml, blocks)
}

fn blocks(tx: &Texts, sources: &[ModelSource]) -> Vec<Block> {
    let bare = || load(tx, None, Vec::new());
    let read = |source: &&ModelSource| source.models.ready().is_some();
    let holds = |source: &&ModelSource| source.models.ready().is_some_and(|all| stored(all) > 0);
    let main = sources
        .iter()
        .find(holds)
        .or_else(|| sources.iter().find(read));
    let Some(main) = main else {
        let failures: Vec<(&ModelSource, &Failure)> = sources
            .iter()
            .filter_map(|source| {
                source
                    .models
                    .failure()
                    .or_else(|| source.transfers.failure())
                    .map(|failure| (source, failure))
            })
            .collect();
        let Some((_, failure)) = failures.first() else {
            let (none, note) = (tx.t("ml.no_source"), tx.t("ml.no_source_note"));
            let mut blocks = tx.nothing(bare(), none, note, true);
            blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Models)));
            return blocks;
        };
        // Its queue does not answer either: that is the same failure.
        let mut blocks = tx.silent(bare(), (tx.t("ml.off"), None), failure, Some(Module::Ml));
        for (source, failure) in failures.iter().skip(1) {
            blocks.push(tx.failed_source(&source.name, failure));
        }
        let again = Target::Module { module: Module::Ml };
        return tx.settle_failures(blocks, "ml.off_what", again);
    };
    let models = main.models.ready().map_or(&[][..], Vec::as_slice);
    let queue = main.transfers.ready();
    let mut blocks = if stored(models) > 0 {
        vec![figure(tx, models), answer(tx, models, queue)]
    } else if models.iter().any(|model| model.stored_bytes.is_none()) {
        offered(tx, &main.name, models)
    } else {
        tx.nothing(bare(), tx.t("ml.none"), tx.t("ml.none_note"), false)
    };
    if let Some(url) = &main.url {
        blocks.extend(site(&main.name, tx.t("ml.open"), url));
    }
    blocks.extend(arriving(tx, main));
    blocks.extend(listed(tx, None, models));
    for other in sources.iter().filter(|other| !std::ptr::eq(*other, main)) {
        match &other.models {
            Section::Ready(models) => {
                blocks.extend(arriving(tx, other));
                blocks.extend(listed(tx, Some(&other.name), models));
            }
            Section::Failed(failure) => {
                blocks.push(tx.failed_source(&other.name, failure));
            }
            Section::NotConfigured => {}
        }
    }
    blocks
}

fn figure(tx: &Texts, models: &[Model]) -> Block {
    let all = stored(models);
    let mut held: Vec<&Model> = models
        .iter()
        .filter(|model| model.stored_bytes.is_some_and(|bytes| bytes > 0))
        .collect();
    held.sort_by_key(|model| std::cmp::Reverse(model.stored_bytes));
    let part = |model: &&Model| {
        let here = model.stored_bytes.unwrap_or(0);
        Part {
            name: short(&model.id).to_string(),
            share: share(here, all),
            value: Some(format::bytes(tx.lang, here)),
            state: partial(model).then_some(Health::Degraded),
            target: None,
        }
    };
    let parts = held.iter().map(part).collect();
    let summary = tx.with(
        "ml.summary",
        &[
            ("size", &format::bytes(tx.lang, all)),
            ("models", &tx.count("ml.count", held.len() as u64)),
        ],
    );
    let percent = here(models).map(|here| here * 100.0);
    load(tx, percent, parts).block(&summary)
}

/// A server that says what it can run, and not how much that takes: each is
/// one of them, and none is larger than another.
fn offered(tx: &Texts, source: &str, models: &[Model]) -> Vec<Block> {
    let count = models.len() as u64;
    let part = |model: &Model| Part {
        name: short(&model.id).to_string(),
        share: share(1, count),
        value: None,
        state: None,
        target: None,
    };
    let headline = tx.with("ml.listed", &[("name", source)]);
    let figure = load(tx, None, models.iter().map(part).collect());
    vec![
        figure.block(&format!("{} {headline}", tx.count("ml.count", count))),
        Block::Hero {
            eyebrow: tx.t("ml.sizeless"),
            headline,
            health: Health::Up,
            facts: vec![Fact {
                value: count.to_string(),
                label: tx.count("ml.models", count),
            }],
        },
    ]
}

/// How much of what is listed is stored, when all of its sizes are known.
fn here(models: &[Model]) -> Option<f64> {
    let all: Option<u64> = models.iter().map(|model| model.total_bytes).sum();
    let all = all.filter(|all| *all > 0)?;
    Some(share(stored(models), all))
}

fn answer(tx: &Texts, models: &[Model], queue: Option<&ModelTransfers>) -> Block {
    let held = models
        .iter()
        .filter(|model| model.stored_bytes.is_some_and(|bytes| bytes > 0))
        .count() as u64;
    let failed = queue.map_or(0, |queue| queue.failed);
    let mut note = Vec::new();
    if let Some(here) = here(models) {
        let percent = format::percent(here * 100.0);
        note.push(tx.with("ml.here", &[("percent", &percent)]));
    }
    let running = queue.and_then(|queue| {
        let mut items = queue.items.iter();
        items.find(|item| item.state == ModelTransferState::Running)
    });
    if let Some(item) = running {
        let name = short(&item.model);
        note.push(match item.eta_seconds {
            Some(eta) => tx.with(
                "ml.arrives_in",
                &[("model", name), ("time", &tx.lasting(eta))],
            ),
            None => tx.with("ml.arrives", &[("model", name)]),
        });
    }
    Block::Hero {
        eyebrow: note.join(" "),
        headline: if failed > 0 {
            tx.count("ml.failed", failed)
        } else {
            tx.count("ml.in_models", held)
        },
        health: if failed > 0 {
            Health::Degraded
        } else {
            Health::Up
        },
        facts: vec![Fact {
            value: format::bytes(tx.lang, stored(models)),
            label: String::new(),
        }],
    }
}

/// What a source is fetching: nothing without a queue, or with an empty one;
/// that it does not answer when only the queue failed.
fn arriving(tx: &Texts, source: &ModelSource) -> Vec<Block> {
    let queue = match &source.transfers {
        Section::NotConfigured => return Vec::new(),
        // The source answered: only its queue is what does not.
        Section::Failed(failure) => {
            return vec![tx.failed_source(&tx.t("ml.queue"), failure)];
        }
        Section::Ready(queue) => queue,
    };
    let mut cards: Vec<Card> = queue.items.iter().map(|item| transfer(tx, item)).collect();
    // The hub holds more than it was asked for: how many of each, in words.
    if queue.total > queue.items.len() as u64 || !queue.complete {
        let counts = [
            ("ml.transfers_running", queue.running),
            ("ml.transfers_queued", queue.queued),
            ("ml.transfers_deferred", queue.deferred),
            ("ml.transfers_failed", queue.failed),
            ("ml.transfers_done", queue.done),
        ];
        let counts = counts.iter().filter(|(_, count)| *count > 0);
        let counts: Vec<String> = counts.map(|(key, count)| tx.count(key, *count)).collect();
        cards.push(Card {
            title: tx.with("ml.of_all", &[("total", &queue.total.to_string())]),
            subtitle: Some(counts.join(" · ")),
            footer: (!queue.complete).then(|| tx.t("ml.transfers_partial")),
            ..Card::default()
        });
    }
    let left = queue.running + queue.queued + queue.deferred;
    let title = if left > 0 {
        tx.count("ml.arriving", left)
    } else {
        tx.t("ml.transfers")
    };
    rows(title, cards).into_iter().collect()
}

fn issue_words(tx: &Texts, issue: &str) -> String {
    let issue = issue.to_lowercase();
    let key = if issue.contains("lease") || issue.contains("renew") {
        "ml.reason.lease"
    } else if issue.contains("timeout") || issue.contains("timed out") {
        "ml.reason.timeout"
    } else if issue.contains("memory") || issue.contains("oom") {
        "ml.reason.memory"
    } else if issue.contains("disk")
        || issue.contains("space")
        || issue.contains("storage")
        || issue.contains("quota")
    {
        "ml.reason.storage"
    } else if issue.contains("not found")
        || issue.contains("missing")
        || issue.contains("no such file")
    {
        "ml.reason.missing"
    } else if issue.contains("connect")
        || issue.contains("unreachable")
        || issue.contains("network")
        || issue.contains("resolve")
    {
        "ml.reason.unreachable"
    } else if issue.contains("auth")
        || issue.contains("denied")
        || issue.contains("permission")
        || issue.contains("forbidden")
    {
        "ml.reason.auth"
    } else {
        "ml.reason.other"
    };
    tx.t(key)
}

fn transfer(tx: &Texts, item: &ModelTransfer) -> Card {
    use ModelTransferState as State;
    let started = item.done_bytes.is_some_and(|done| done > 0);
    let done = item
        .done_bytes
        .filter(|_| started && item.state != State::Done);
    let said = [
        (!matches!(item.state, State::Running)).then(|| {
            let state = tx.t(&format!("ml.transfer.{}", item.state.slug()));
            state.to_lowercase()
        }),
        item.issue.as_deref().map(|issue| issue_words(tx, issue)),
        sizes(tx, done, item.total_bytes),
        item.bytes_per_second.map(|rate| speed(tx, rate)),
        item.eta_seconds.map(|eta| tx.lasting(eta)),
        item.finished_at.as_deref().map(format::timestamp),
    ];
    let said: Vec<String> = said.into_iter().flatten().collect();
    let running = item.state == State::Running;
    let percent = item.progress_percent().filter(|_| started || running);
    let health = item.state.health();
    let mut lines: Vec<String> = item.file.iter().cloned().collect();
    lines.extend(item.issue.clone());
    Card {
        title: short(&item.model).to_string(),
        subtitle: Some(said.join(" · ")),
        lines,
        value: percent.map(format::percent),
        mark: match item.state {
            State::Running => Some(Mark::Active),
            State::Queued | State::Deferred => Some(Mark::Waiting),
            State::Done => Some(Mark::Done),
            _ => None,
        },
        status: (health != Health::Up).then(|| tx.status(health)),
        meters: percent
            .filter(|_| running)
            .map(|percent| Meter {
                label: tx.t("media.progress"),
                percent: Some(percent),
                ..Meter::default()
            })
            .into_iter()
            .collect(),
        url: item.url.clone(),
        ..Card::default()
    }
}

/// Each model, the largest first: whose it is, and how much of it is here.
fn listed(tx: &Texts, source: Option<&str>, models: &[Model]) -> Option<Block> {
    let mut models: Vec<&Model> = models.iter().collect();
    models.sort_by_key(|model| std::cmp::Reverse(model.stored_bytes));
    let card = |model: &&Model| {
        let owner = model.owner.clone().or_else(|| {
            let (owner, _) = model.id.rsplit_once('/')?;
            Some(owner.to_string())
        });
        let copy = match (model.stored_bytes, model.total_bytes) {
            (Some(0), _) => Some(tx.t("ml.not_here")),
            (Some(_), Some(_)) if partial(model) => Some(tx.t("ml.part_here")),
            (Some(_), Some(_)) => Some(tx.t("ml.whole_here")),
            _ => None,
        };
        let said: Vec<String> = [owner, copy].into_iter().flatten().collect();
        Card {
            title: short(&model.id).to_string(),
            subtitle: (!said.is_empty()).then(|| said.join(" · ")),
            value: model
                .stored_bytes
                .filter(|bytes| *bytes > 0)
                .and_then(|bytes| sizes(tx, Some(bytes), model.total_bytes)),
            status: partial(model).then(|| tx.status(Health::Degraded)),
            url: model.url.clone(),
            ..Card::default()
        }
    };
    let count = tx.count("ml.count", models.len() as u64);
    let title = match source {
        Some(source) => format!("{count} · {source}"),
        None => count,
    };
    rows(title, models.iter().map(card).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::presentation::ui::Tone;
    use paapeos_core::section::{Failure, FailureKind};

    const GB: u64 = 1024 * 1024 * 1024;

    fn with<R>(lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn item(state: ModelTransferState, file: &str, done: u64, total: u64) -> ModelTransfer {
        ModelTransfer {
            model: "example/big-model".to_string(),
            file: Some(file.to_string()),
            state,
            done_bytes: Some(done),
            total_bytes: Some(total),
            bytes_per_second: (state == ModelTransferState::Running).then_some(2_000_000),
            eta_seconds: (state == ModelTransferState::Running).then_some(240),
            issue: (state == ModelTransferState::Failed).then(|| "lease expired".to_string()),
            finished_at: (state == ModelTransferState::Done)
                .then(|| "2026-12-01T12:30:00.5Z".to_string()),
            url: Some("https://hub.example.org/example/big-model".to_string()),
        }
    }

    fn model(id: &str, stored: Option<u64>, total: Option<u64>) -> Model {
        Model {
            id: id.to_string(),
            stored_bytes: stored,
            total_bytes: total,
            ..Model::default()
        }
    }

    fn hub(models: Vec<Model>, transfers: Section<ModelTransfers>) -> MachineLearning {
        MachineLearning {
            sources: vec![ModelSource {
                name: "Hub".to_string(),
                url: Some("https://hub.example.org".to_string()),
                models: Section::Ready(models),
                transfers,
            }],
            read: None,
        }
    }

    fn some() -> Vec<Model> {
        vec![
            model("example/small", Some(5 * GB), Some(5 * GB)),
            model("example/large", Some(30 * GB), Some(40 * GB)),
            model("example/listed", Some(0), Some(5 * GB)),
        ]
    }

    fn queue() -> ModelTransfers {
        use ModelTransferState as State;
        ModelTransfers {
            items: vec![
                item(State::Running, "part-2.gguf", 250, 1000),
                item(State::Failed, "part-9.gguf", 10, 1000),
                item(State::Done, "part-1.gguf", 1000, 1000),
                item(State::Queued, "part-3.gguf", 0, 1000),
                item(State::Unknown, "part-4.gguf", 0, 0),
            ],
            running: 1,
            queued: 40,
            deferred: 0,
            failed: 1,
            done: 1,
            total: 44,
            complete: false,
        }
    }

    fn cards<'a>(screen: &'a Screen, starts: &str) -> &'a [Card] {
        let found = screen.blocks.iter().find_map(|block| match block {
            Block::Cards { title, cards, .. } if title.starts_with(starts) => Some(cards),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("{starts}: {:?}", screen.blocks))
    }

    #[test]
    fn what_is_stored_is_the_figure_and_the_number() {
        let screen = with(Lang::En, |tx| {
            machine_learning(tx, &hub(some(), Section::NotConfigured))
        });
        let Block::Figure { figure, .. } = &screen.blocks[0] else {
            panic!("{:?}", screen.blocks)
        };
        let Figure::Load { percent, parts, .. } = figure else {
            panic!("{figure:?}")
        };
        // 35 of the 50 GB that are listed; what is only listed takes nothing.
        assert_eq!(*percent, Some(70.0));
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["large", "small"]);
        assert_eq!(parts[0].value.as_deref(), Some("30 GB"));
        assert_eq!(parts[0].state, Some(Health::Degraded));
        assert_eq!(parts[1].state, None);
        let Block::Hero {
            headline,
            facts,
            eyebrow,
            ..
        } = &screen.blocks[1]
        else {
            panic!("the answer")
        };
        assert_eq!(facts[0].value, "35 GB");
        assert_eq!(headline, "in 2 models stored");
        assert_eq!(eyebrow, "70% of what the catalogue lists is here.");
        // The way to the hub, then every model, the one that is not here too.
        let hub = cards(&screen, "")[0].action.as_ref().unwrap();
        assert_eq!(hub.url, "https://hub.example.org");
        let all = cards(&screen, "3 models");
        assert_eq!(all[0].value.as_deref(), Some("30 GB of 40 GB"));
        assert_eq!(all[0].subtitle.as_deref(), Some("example · partial copy"));
        assert_eq!(all[1].subtitle.as_deref(), Some("example · whole copy"));
        assert_eq!(
            all[2].subtitle.as_deref(),
            Some("example · listed, no copy")
        );
        assert_eq!(all[2].value, None);
    }

    #[test]
    fn what_arrives_is_said_with_how_far_it_is() {
        let screen = with(Lang::Pt, |tx| {
            machine_learning(tx, &hub(some(), Section::Ready(queue())))
        });
        let Block::Hero {
            headline,
            health,
            eyebrow,
            ..
        } = &screen.blocks[1]
        else {
            panic!("the answer")
        };
        // What failed comes first.
        assert_eq!(
            (headline.as_str(), *health),
            ("1 download falhou", Health::Degraded)
        );
        assert!(
            eyebrow.contains("big-model está chegando, faltam 4 min."),
            "{eyebrow}"
        );
        let all = cards(&screen, "41 chegando");
        assert_eq!(all.len(), 6);
        assert_eq!(all[0].value.as_deref(), Some("25%"));
        assert_eq!(all[0].meters[0].percent, Some(25.0));
        assert_eq!(all[0].mark, Some(Mark::Active));
        assert_eq!(all[0].lines, ["part-2.gguf"]);
        assert_eq!(all[1].lines, ["part-9.gguf", "lease expired"]);
        assert_eq!(
            all[0].subtitle.as_deref(),
            Some("250 B de 1000 B · 1,9 MB/s · 4 min")
        );
        assert_eq!(
            all[0].url.as_deref(),
            Some("https://hub.example.org/example/big-model")
        );
        assert!(all[1]
            .subtitle
            .as_deref()
            .unwrap()
            .contains("O processo que executava a tarefa parou de responder"));
        assert_eq!(all[1].status.as_ref().map(|s| s.health), Some(Health::Down));
        assert_eq!(all[2].mark, Some(Mark::Done));
        assert!(all[2]
            .subtitle
            .as_deref()
            .unwrap()
            .ends_with("2026-12-01 12:30 UTC"));
        // Waiting, nothing fetched: no bar, the size alone.
        assert!(all[3].meters.is_empty() && all[3].value.is_none());
        assert_eq!(all[3].subtitle.as_deref(), Some("na fila · 1000 B"));
        assert_eq!(
            all[4].status.as_ref().map(|s| s.health),
            Some(Health::Unknown)
        );
        // There are more than were read, and that is said.
        assert_eq!(
            all[5].subtitle.as_deref(),
            Some("1 baixando · 40 na fila · 1 com falha · 1 concluído recentemente")
        );
        assert!(all[5].footer.as_deref().unwrap().contains("mínimo"));
    }

    #[test]
    fn an_empty_queue_adds_nothing_and_a_failed_one_is_said_once() {
        let empty = ModelTransfers {
            items: Vec::new(),
            running: 0,
            queued: 0,
            deferred: 0,
            failed: 0,
            done: 0,
            total: 0,
            complete: true,
        };
        let of = |transfers| with(Lang::En, |tx| machine_learning(tx, &hub(some(), transfers)));
        assert_eq!(
            of(Section::Ready(empty)).blocks,
            of(Section::NotConfigured).blocks
        );
        let failed = Failure::new(FailureKind::NotFound, "Hub: HTTP 404: no job list");
        let screen = of(Section::Failed(failed));
        let json = serde_json::to_string(&screen).unwrap();
        assert_eq!(json.matches("no job list").count(), 1, "{json}");
        assert!(json.contains("The queue of downloads does not answer"));
        // The models still show.
        assert_eq!(cards(&screen, "3 models").len(), 3);
    }

    #[test]
    fn a_catalogue_that_does_not_answer_is_one_sentence() {
        let failed = || Failure::new(FailureKind::Unreachable, "Hub: connection failed");
        let data = MachineLearning {
            sources: vec![ModelSource {
                name: "Hub".into(),
                url: None,
                models: Section::Failed(failed()),
                transfers: Section::Failed(failed()),
            }],
            read: None,
        };
        let screen = with(Lang::Pt, |tx| machine_learning(tx, &data));
        let json = serde_json::to_string(&screen).unwrap();
        assert_eq!(json.matches("connection failed").count(), 1, "{json}");
        assert!(matches!(&screen.blocks[0], Block::Figure { figure, .. } if figure.is_bare()));
        assert!(matches!(&screen.blocks[1],
            Block::Hero { headline, health: Health::Down, facts, .. }
                if headline == "O catálogo de modelos não responde" && facts.is_empty()));
    }

    #[test]
    fn nothing_stored_nothing_known_and_nothing_configured_differ() {
        let answer = |models| {
            let screen = with(Lang::En, |tx| {
                machine_learning(tx, &hub(models, Section::NotConfigured))
            });
            let hero = screen.blocks.iter().find_map(|block| match block {
                Block::Hero {
                    headline, facts, ..
                } => Some((headline.clone(), facts.len())),
                _ => None,
            });
            hero.unwrap()
        };
        assert_eq!(answer(Vec::new()), ("No model stored yet".into(), 0));
        // A server that does not say how much its models take claims none.
        let sizeless = vec![model("example/a", None, None)];
        assert_eq!(answer(sizeless), ("offered by Hub".into(), 1));
        let none = with(Lang::En, |tx| {
            machine_learning(
                tx,
                &MachineLearning {
                    sources: Vec::new(),
                    read: None,
                },
            )
        });
        assert!(matches!(
            none.blocks.last(),
            Some(Block::Notice {
                tone: Tone::NotConfigured,
                code: Some(_),
                ..
            })
        ));
    }
}
