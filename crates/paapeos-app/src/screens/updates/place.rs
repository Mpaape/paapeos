//! The Updates place (ADR 34, ADR 88): how much is behind, and whether any of
//! it fixes something serious. The figure is the phase of the whole; the rows
//! are what waits, what is held back, and the rest.

use super::super::states::{rows, Answer};
use super::{
    call, confirm_text, coverage_text, current, day_and_time, index_blocks, may_act, schedule_form,
    sources_block, when_text, why_text, worst, Texts, TURN_ON,
};
use paapeos_core::model::Health;
use paapeos_core::presentation::figure::{Figure, Job};
use paapeos_core::presentation::ui::{Block, Card, CardCommand, Mark, Status, Target, Tone};
use paapeos_core::updates::index::Fit;
use paapeos_core::updates::policy::When;
use paapeos_core::updates::products::{products, Product};
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::view::{ItemStatus, Overview, Refusal};
use paapeos_core::updates::{ImageRef, Installed, ItemKind, ItemRef, Severity};
use serde_json::json;
use std::collections::BTreeSet;

/// `22-bookworm` of `22-bookworm@7c400d78`: nobody reads a digest. The page
/// of the item has it.
fn plain(version: &str) -> &str {
    let short = version.split_once('@').map_or(version, |(tag, _)| tag);
    if short.starts_with("sha256:") {
        ""
    } else {
        short
    }
}

/// What a person calls `item`.
pub(super) fn called(tx: &Texts<'_>, item: &ItemRef) -> String {
    match (item.kind, &item.part) {
        (ItemKind::Packages, _) => tx.t("updates.system_of").replace("{name}", &item.name),
        (_, Some(part)) if *part != item.name => format!("{} · {part}", item.name),
        _ => item.name.clone(),
    }
}

/// What a person calls `product`.
pub(super) fn product_title(tx: &Texts<'_>, product: &Product<'_>) -> String {
    product.title_or(|one| called(tx, &one.installed.item))
}

/// From which version to which, in the words of a person.
fn change(tx: &Texts<'_>, status: &ItemStatus) -> String {
    let next = status.candidate.as_ref().map_or("", |one| &one.version);
    if let Installed::Packages(_) = status.installed.installed {
        let count = next.split(' ').next().and_then(|n| n.parse().ok());
        return count.map_or_else(
            || next.to_string(),
            |count| tx.count("updates.packages", count),
        );
    }
    let from = current(status);
    match (plain(&from), plain(next)) {
        (from, to) if from == to => tx.t("updates.rebuilt"),
        ("", to) => to.to_string(),
        (from, to) => format!("{from} \u{2192} {to}"),
    }
}

/// When `status` goes in, short: the day and the hour, UTC.
fn when_short(tx: &Texts<'_>, status: &ItemStatus) -> String {
    match (status.decision.when, status.next) {
        (When::Tonight | When::Window, Some(next)) => day(tx, next, "updates.day_at"),
        _ => when_text(tx, status),
    }
}

/// `unix` in the words of `key`, which has the month, the day and the time.
fn day(tx: &Texts<'_>, unix: u64, key: &str) -> String {
    let (day, at) = day_and_time(unix);
    tx.t(key)
        .replace("{month}", &day[5..7])
        .replace("{day}", &day[8..10])
        .replace("{time}", &at)
}

/// Whether `status` has a newer version that is not the one it runs.
fn waits(status: &ItemStatus) -> bool {
    status.candidate.is_some()
        && !status.candidate_is_same()
        && status.decision.when != When::UpToDate
}

/// One product with what of it waits, what is held back and the rest.
struct Standing<'a> {
    product: Product<'a>,
    pending: Vec<&'a ItemStatus>,
    held: Vec<&'a ItemStatus>,
}

impl<'a> Standing<'a> {
    fn pending_one(&self) -> &'a ItemStatus {
        self.pending
            .iter()
            .copied()
            .find(|one| one.decision.urgent)
            .unwrap_or(self.pending[0])
    }

    fn held_one(&self) -> &'a ItemStatus {
        self.held
            .iter()
            .copied()
            .find(|one| one.decision.urgent)
            .unwrap_or(self.held[0])
    }
}

/// The products of `items`, each with what of it waits and what is held.
fn standing(items: &[ItemStatus]) -> Vec<Standing<'_>> {
    products(items.iter())
        .into_iter()
        .map(|product| {
            let mut pending = Vec::new();
            let mut held = Vec::new();
            for one in product.items.iter().copied() {
                if waits(one) {
                    if one.fit == Fit::Fits {
                        pending.push(one);
                    } else {
                        held.push(one);
                    }
                }
            }
            Standing {
                product,
                pending,
                held,
            }
        })
        .collect()
}

/// The rows of what waits: the urgent first, then what goes in by itself.
fn waiting(
    tx: &Texts<'_>,
    overview: &Overview,
    pending: &[&Standing<'_>],
    acts: &dyn Fn(&ItemRef) -> bool,
) -> Vec<Card> {
    let mut groups: Vec<&Standing<'_>> = pending.to_vec();
    let running = overview.running.as_ref();
    let runs = |group: &Standing<'_>| {
        running.is_some_and(|run| {
            group
                .product
                .items
                .iter()
                .any(|one| one.installed.item == run.item)
        })
    };
    let order = |group: &&Standing<'_>| {
        let one = group.pending_one();
        let by_itself = matches!(one.decision.when, When::Tonight | When::Window);
        (!runs(*group), !one.decision.urgent, !by_itself)
    };
    groups.sort_by_key(order);
    groups
        .iter()
        .map(|group| {
            let one = group.pending_one();
            let item = &one.installed.item;
            let fixes: BTreeSet<&String> = group
                .product
                .items
                .iter()
                .flat_map(|one| &one.fixes)
                .collect();
            let mut says = vec![change(tx, one)];
            if group.product.items.len() > 1 {
                says.push(tx.count("updates.parts", group.product.items.len() as u64));
            }
            if !fixes.is_empty() {
                says.push(tx.count("updates.fixes", fixes.len() as u64));
            }
            let urgent = Status {
                health: Health::Degraded,
                label: tx.t("figure.attention"),
            };
            let runs = runs(*group);
            Card {
                title: product_title(tx, &group.product),
                subtitle: Some(says.join(" · ")),
                value: Some(match running.filter(|_| runs) {
                    Some(run) => tx.t(&format!("updates.run.{}", run.state.as_str())),
                    None => when_short(tx, one),
                }),
                mark: runs.then_some(Mark::Active),
                status: (group.pending.iter().any(|one| one.decision.urgent) && !runs)
                    .then_some(urgent),
                // The pieces are on the page one opens.
                lines: Vec::new(),
                command: (overview.apply
                    && one.appliable
                    && acts(item)
                    && group.product.items.len() == 1)
                    .then(|| CardCommand {
                        label: tx.t("updates.action.update"),
                        command: call("updates_apply", json!({"item": item.to_string()}))
                            .confirmed(confirm_text(tx, one)),
                    }),
                target: Some(Target::UpdatesItem {
                    item: item.to_string(),
                }),
                ..Card::default()
            }
        })
        .collect()
}

/// A row for a product nobody has to update: its version, and what is known
/// of its flaws.
fn settled(tx: &Texts<'_>, group: &Standing<'_>, focus: &ItemStatus) -> Card {
    let product = &group.product;
    let item = &focus.installed.item;
    let version = current(focus);
    let severity = product.items.iter().filter_map(|one| worst(*one)).max();
    let known = severity.map(|severity| Status {
        health: if severity >= Severity::High {
            Health::Down
        } else {
            Health::Degraded
        },
        label: tx.t(&format!("updates.severity.{}", severity.as_str())),
    });
    let advisories: usize = product.items.iter().map(|one| one.advisories.len()).sum();
    let mut says = vec![match &focus.installed.installed {
        Installed::Packages(report) => format!("{} {}", report.os.id, report.os.version_id),
        _ => plain(&version).to_string(),
    }];
    if product.items.len() > 1 {
        says.push(tx.count("updates.parts", product.items.len() as u64));
    }
    if known.is_some() {
        says.push(tx.count("updates.flaws", advisories as u64));
    }
    says.retain(|part| !part.is_empty());
    Card {
        title: product_title(tx, product),
        subtitle: Some(says.join(" · ")),
        status: known,
        lines: if product.items.len() == 1 {
            vec![coverage_text(tx, &focus.coverage)]
        } else {
            Vec::new()
        },
        target: Some(Target::UpdatesItem {
            item: item.to_string(),
        }),
        ..Card::default()
    }
}

/// The job that brings one forward, by its steps.
fn job(tx: &Texts<'_>, run: &Run) -> Job {
    let at = match run.state {
        RunState::Planned | RunState::Checked => 0,
        RunState::Snapshotting => 1,
        RunState::Applying => 2,
        RunState::Verifying | RunState::Restoring => 3,
        _ => 4,
    };
    // Of an image the journal has the whole reference: its tag is read.
    let image = run.from.parse::<ImageRef>().ok();
    let from = match image.as_ref().filter(|_| run.item.kind == ItemKind::Image) {
        Some(image) => image.tag.as_deref().unwrap_or_default(),
        None => plain(&run.from),
    };
    let to = plain(&run.version);
    let name = called(tx, &run.item);
    Job {
        name: if from.is_empty() || from == to {
            format!("{name} · {to}")
        } else {
            format!("{name} · {from} \u{2192} {to}")
        },
        steps: ["check", "copy", "apply", "verify"]
            .map(|step| tx.t(&format!("updates.step.{step}")))
            .into(),
        at,
        failed: matches!(run.state, RunState::Restoring | RunState::Failed),
    }
}

/// How many products wait and what becomes of them, as numbers and words.
fn answer(
    tx: &Texts<'_>,
    overview: &Overview,
    total: usize,
    pending: &[&Standing<'_>],
    held: usize,
) -> Answer {
    let held_back = (held > 0).then(|| tx.count("updates.sentence.held", held as u64));
    if pending.is_empty() {
        let current = tx.t("updates.headline.up_to_date");
        return Answer {
            number: Some(((total - held).to_string(), tx.t("updates.unit_current"))),
            sentence: held_back.unwrap_or(current),
            detail: String::new(),
            health: Health::Up,
        };
    }
    let mut detail = Vec::new();
    let fixing = pending
        .iter()
        .filter(|group| group.product.items.iter().any(|one| !one.fixes.is_empty()))
        .count() as u64;
    if fixing > 0 {
        detail.push(tx.count("updates.detail_fixes", fixing));
    }
    let by_itself = |one: &ItemStatus| matches!(one.decision.when, When::Tonight | When::Window);
    let first = pending
        .iter()
        .flat_map(|group| group.pending.iter().copied())
        .filter(|one| by_itself(*one))
        .filter_map(|one| one.next)
        .min();
    if let Some(first) = first {
        let planned = pending
            .iter()
            .filter(|group| {
                group
                    .pending
                    .iter()
                    .any(|one| by_itself(*one) && one.next == Some(first))
            })
            .count() as u64;
        let scheduled = pending
            .iter()
            .filter(|group| group.pending.iter().any(|one| by_itself(*one)))
            .count() as u64;
        let later = scheduled - planned;
        let text = tx.count("updates.detail_planned", planned);
        detail.push(text.replace("{when}", &day(tx, first, "updates.day_then")));
        if planned + later < pending.len() as u64 {
            detail.push(tx.t("updates.detail_others"));
        } else if later > 0 {
            detail.push(tx.t("updates.detail_later"));
        }
    } else {
        detail.push(tx.t("updates.detail_choose"));
    }
    detail.extend(held_back.map(|text| format!("{text}.")));
    if !overview.apply {
        detail.push(tx.t("updates.detail_read_only"));
    }
    Answer {
        number: Some((
            pending.len().to_string(),
            tx.t("updates.unit_of")
                .replace("{total}", &total.to_string()),
        )),
        sentence: tx.count("updates.wait", pending.len() as u64),
        detail: detail.join(" "),
        health: Health::Degraded,
    }
}

/// "Check now": asks the sources at once, then shows the updates again.
fn check_now(tx: &Texts<'_>) -> [Block; 2] {
    let scan = call("updates_scan", json!({})).then(Target::Updates);
    tx.press(tx.t("updates.action.scan"), scan)
}

/// [`updates_blocks`](super::updates_blocks), with the button that updates an
/// item only for those `acts` says the reader acts on (ADR 49).
pub(crate) fn updates_blocks_by(
    tx: &Texts<'_>,
    overview: &Result<Overview, Refusal>,
    acts: &dyn Fn(&ItemRef) -> bool,
) -> Vec<Block> {
    let title = tx.t("updates.title");
    let overview = match overview {
        Ok(overview) => overview,
        Err(refusal) => {
            return vec![Block::Notice {
                title,
                tone: Tone::Failed,
                text: tx.t("state.failed"),
                detail: None,
                code: Some(refusal.message.clone()),
            }]
        }
    };
    let figure = |total: usize, behind: usize, urgent: usize, job| Figure::Phase {
        total: total.try_into().unwrap_or(u32::MAX),
        behind: behind.try_into().unwrap_or(u32::MAX),
        urgent: urgent.try_into().unwrap_or(u32::MAX),
        job,
    };
    if !overview.enabled {
        let (off, hint) = (tx.t("updates.off"), tx.t("updates.off_hint"));
        let mut blocks = tx.closed(figure(0, 0, 0, None), off.clone(), hint.clone());
        blocks.push(Block::Notice {
            title,
            tone: Tone::NotConfigured,
            text: off,
            detail: Some(hint),
            code: Some(TURN_ON.to_string()),
        });
        return blocks;
    }
    let acting = may_act(tx);
    let Some(scan) = &overview.scan else {
        let sentence = tx.t("updates.headline.not_scanned");
        let hint = tx.t("updates.not_scanned_hint");
        let mut blocks = tx.hollow(figure(0, 0, 0, None), sentence, hint);
        if acting {
            blocks.extend(check_now(tx));
        }
        if !overview.indexes.is_empty() {
            blocks.extend(index_blocks(tx, overview));
        }
        return blocks;
    };
    let items = &scan.items;
    let all = standing(items);
    let pending: Vec<&Standing<'_>> = all.iter().filter(|one| !one.pending.is_empty()).collect();
    let held: Vec<&Standing<'_>> = all
        .iter()
        .filter(|one| one.pending.is_empty() && !one.held.is_empty())
        .collect();
    let current: Vec<&Standing<'_>> = all
        .iter()
        .filter(|one| one.pending.is_empty() && one.held.is_empty())
        .collect();
    let urgent = pending
        .iter()
        .filter(|one| one.pending.iter().any(|one| one.decision.urgent))
        .count();
    let running = overview.running.as_ref().filter(|run| !run.state.ended());
    let drawn = figure(
        all.len(),
        pending.len(),
        urgent,
        running.map(|run| job(tx, run)),
    );
    let mut answer = answer(tx, overview, all.len(), &pending, held.len());
    // The figure in words: how many of each.
    let settled_count = all.len() - pending.len() - held.len();
    let summary = [
        (settled_count, "updates.count_current"),
        (pending.len(), "updates.count_waiting"),
        (held.len(), "updates.count_held"),
    ];
    let summary = summary.into_iter().filter(|(count, _)| *count > 0);
    let summary = summary.map(|(count, key)| tx.count(key, count as u64));
    let summary = summary.collect::<Vec<_>>().join(" · ");
    let mut buttons = Vec::new();
    if overview.stopped.is_some() {
        // Said without a number: nothing else goes in until somebody looks.
        answer = Answer {
            number: None,
            sentence: tx.t("updates.stopped"),
            detail: tx.t("updates.stopped_note"),
            health: Health::Down,
        };
        if acting && overview.apply {
            let resume = call("updates_resume", json!({}));
            buttons.extend(tx.press(tx.t("updates.action.resume"), resume));
        }
    }
    if acting {
        buttons.extend(check_now(tx));
    }
    let mut blocks = vec![drawn.block(&summary), answer.block()];
    blocks.extend(buttons);
    blocks.extend(overview.stopped.as_ref().map(|why| Block::Notice {
        title: tx.t("updates.stopped"),
        tone: Tone::Failed,
        text: tx.t("updates.stopped_note"),
        detail: None,
        code: Some(why.clone()),
    }));

    let title = tx.count("updates.count_waiting", pending.len() as u64);
    blocks.extend(rows(title, waiting(tx, overview, &pending, acts)));
    let cards = held.iter().map(|group| {
        let one = group.held_one();
        let mut card = settled(tx, group, one);
        card.subtitle = Some(format!("{} · {}", change(tx, one), why_text(tx, one)));
        card
    });
    let title = tx.count("updates.count_held", held.len() as u64);
    blocks.extend(rows(title, cards.collect()));

    let mut rest = current;
    rest.sort_by_key(|one| {
        std::cmp::Reverse(one.product.items.iter().filter_map(|one| worst(*one)).max())
    });
    let title = tx.count("updates.count_current", rest.len() as u64);
    let unread = all
        .iter()
        .filter(|group| {
            group
                .product
                .items
                .iter()
                .any(|one| !one.coverage.checked())
        })
        .count();
    let unread = (unread > 0).then(|| Card {
        title: tx.t("updates.not_covered"),
        subtitle: Some(tx.count("updates.not_covered_items", unread as u64)),
        status: Some(Status {
            health: Health::Unknown,
            label: tx.t("figure.no_reading"),
        }),
        lines: vec![tx.t("updates.all_note")],
        ..Card::default()
    });
    let rest = rest
        .into_iter()
        .map(|group| settled(tx, group, group.product.items[0]));
    blocks.extend(rows(title, unread.into_iter().chain(rest).collect()));
    blocks.extend(sources_block(tx, scan));
    blocks.extend(index_blocks(tx, overview));
    if acting {
        blocks.push(schedule_form(tx, overview));
    }
    blocks
}
