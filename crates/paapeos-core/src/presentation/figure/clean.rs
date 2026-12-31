//! The limits of a figure (ADR 88): counts, shares, percents and names.

use super::{Arriving, Figure, History, Job, Part, Pool, Reading, Span, Spot, Stored};
use crate::presentation::chart::{named_points, ordered};
use crate::presentation::format::clean_to;
use crate::presentation::ui::own_path;
use std::cmp::Reverse;

/// The most bytes of a block's `summary`.
pub const SUMMARY_MAX_BYTES: usize = 240;
/// The most bytes of a name, a value in words or an id.
pub const NAME_MAX_BYTES: usize = 128;
/// The most measures of `gauges`, and of the ones to choose in `load`.
pub const MEASURES_MAX: usize = 4;
/// The most things of `gauges` and of `reach`.
pub const THINGS_MAX: usize = 60;
/// The most parts of `load` and of a pool, before the smallest become one.
pub const PARTS_MAX: usize = 12;
/// The most points of a `history`.
pub const HISTORY_MAX: usize = 96;
/// The most nodes of `links`.
pub const NODES_MAX: usize = 12;
/// The most points of `received` and of `sent`: an hour of minutes.
pub const RATES_MAX: usize = 60;
/// The most things of `map`.
pub const SPOTS_MAX: usize = 48;
/// The most that is told to run on one of them.
pub const RUNS_MAX: usize = 24;
/// The most pools of `store`.
pub const POOLS_MAX: usize = 4;
/// The most devices of `store`, all machines together.
pub const DEVICES_MAX: usize = 64;
/// The most slots of `day`: the quarters of an hour of 24 hours.
pub const SLOTS_MAX: usize = 96;
/// The most failures of `day`.
pub const SPANS_MAX: usize = 24;
/// The most directions of `refused`.
pub const REFUSED_MAX: usize = 96;
/// The most titles that arrive.
pub const ARRIVING_MAX: usize = 4;
/// The most steps of a job.
pub const STEPS_MAX: usize = 8;
/// The most things of `tasks`.
pub const TASKS_MAX: usize = 8;
/// The most periods of `trace`: a quarter of a year of days.
pub const TRACE_MAX: usize = 92;
/// The most agents of `workers`.
pub const WORKERS_MAX: usize = 6;
/// The most jobs that run in `queue`.
pub const RUNNING_MAX: usize = 24;
/// The most that offer capacity to `queue`.
pub const PROVIDERS_MAX: usize = 24;
/// The most sets of `decks`.
pub const DECKS_MAX: usize = 12;
/// The most days of `ahead`.
pub const AHEAD_MAX: usize = 14;
/// The most things of `board`.
pub const LANES_MAX: usize = 12;
/// The most steps of `board`.
pub const LANE_STEPS_MAX: usize = 5;
/// The most bytes of the note of a thing of `board`.
pub const NOTE_MAX_BYTES: usize = 48;

const PERCENT_MAX: f64 = 999.0;
const WEEK: usize = 7;

fn name(text: &mut String) {
    *text = clean_to(text, NAME_MAX_BYTES);
}

fn share(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn amount(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// A percent within its limits; absent when it is not a number.
fn percent(value: Option<f64>) -> Option<f64> {
    finite(value).map(|value| value.clamp(0.0, PERCENT_MAX))
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

/// Drops all but the newest `max` of `points`, and gives each to `read`.
fn newest(points: &mut Vec<Option<f64>>, max: usize, read: impl Fn(Option<f64>) -> Option<f64>) {
    points.drain(..points.len().saturating_sub(max));
    for point in points {
        *point = read(*point);
    }
}

fn parts(parts: &mut Vec<Part>) {
    for part in parts.iter_mut() {
        name(&mut part.name);
        part.share = share(part.share);
        part.value.iter_mut().for_each(name);
    }
    if parts.len() > PARTS_MAX {
        parts.sort_by(|a, b| b.share.total_cmp(&a.share));
        let rest = parts.split_off(PARTS_MAX);
        parts.push(Part {
            name: String::new(),
            share: share(rest.iter().map(|part| part.share).sum()),
            value: None,
            state: None,
            target: None,
        });
    }
}

fn pool(pool: &mut Pool) {
    name(&mut pool.name);
    pool.limit = percent(pool.limit);
    pool.before = percent(pool.before);
    for part in &mut pool.parts {
        name(&mut part.name);
    }
    if pool.parts.len() > PARTS_MAX {
        pool.parts.sort_by_key(|part| Reverse(part.bytes));
        let rest = pool.parts.split_off(PARTS_MAX);
        pool.parts.push(Stored {
            name: String::new(),
            bytes: rest
                .iter()
                .fold(0, |sum: u64, part| sum.saturating_add(part.bytes)),
        });
    }
}

/// The ones that last first to be kept, then the newest; in order of time.
fn spans(spans: &mut Vec<Span>) {
    for span in spans.iter_mut() {
        name(&mut span.name);
        span.to = span.to.map(|to| to.max(span.from));
    }
    spans.sort_by_key(|span| (span.to.is_some(), Reverse(span.from)));
    spans.truncate(SPANS_MAX);
    spans.sort_by_key(|span| span.from);
}

/// What each is joined to stands before it: a tree without a loop, and what
/// is joined to nothing that is there hangs from nothing.
fn spots(spots: &mut Vec<Spot>) {
    spots.truncate(SPOTS_MAX);
    let mut known = Vec::new();
    for spot in spots.iter_mut() {
        name(&mut spot.id);
        name(&mut spot.name);
        spot.label.iter_mut().for_each(name);
        spot.address.iter_mut().for_each(name);
        spot.to.iter_mut().for_each(name);
        spot.to = spot.to.take().filter(|to| known.contains(to));
        spot.runs.truncate(RUNS_MAX);
        for run in &mut spot.runs {
            name(&mut run.name);
            run.service.iter_mut().for_each(name);
        }
        known.push(spot.id.clone());
    }
}

fn picture(path: &mut Option<String>) {
    *path = path.take().filter(|path| own_path(path));
}

fn job(job: &mut Job) {
    name(&mut job.name);
    job.steps.truncate(STEPS_MAX);
    job.steps.iter_mut().for_each(name);
    job.at = job.at.min(job.steps.len().try_into().unwrap_or(u32::MAX));
}

fn history(history: &mut History) {
    history.every = history.every.max(1);
    newest(&mut history.points, HISTORY_MAX, percent);
}

impl Figure {
    /// The figure within the limits of ADR 88. Nothing is refused: a list is
    /// cut (of points, the newest stay), a share is within 0 to 1 and a
    /// percent within 0 to 999, a number that is not finite is absent, a name
    /// is cut and has no control character, a picture is a path on this
    /// server, and a path between nodes that are not there is dropped.
    #[must_use]
    pub fn clean(mut self) -> Figure {
        match &mut self {
            Figure::Gauges { measures, things } => {
                measures.truncate(MEASURES_MAX);
                measures.iter_mut().for_each(name);
                things.truncate(THINGS_MAX);
                for thing in things {
                    name(&mut thing.name);
                    thing.values.resize(measures.len(), None);
                    for value in &mut thing.values {
                        *value = value.and_then(|value| {
                            Some(Reading {
                                percent: percent(Some(value.percent))?,
                                limit: percent(value.limit),
                            })
                        });
                    }
                }
            }
            Figure::Load {
                measure,
                unit,
                percent: now,
                limit,
                before,
                parts: held,
                history: past,
                others,
            } => {
                name(measure);
                name(unit);
                for value in [now, limit, before] {
                    *value = percent(*value);
                }
                parts(held);
                past.iter_mut().for_each(history);
                others.truncate(MEASURES_MAX);
                for other in others {
                    name(&mut other.id);
                    name(&mut other.name);
                    other.percent = percent(other.percent);
                    other.limit = percent(other.limit);
                }
            }
            Figure::Links {
                nodes,
                links,
                received,
                sent,
                disagree,
            } => {
                nodes.truncate(NODES_MAX);
                for node in nodes.iter_mut() {
                    name(&mut node.id);
                    name(&mut node.name);
                }
                let known = |id: &String| nodes.iter().any(|node| node.id == *id);
                links.iter_mut().for_each(|link| {
                    name(&mut link.from);
                    name(&mut link.to);
                    link.rate = finite(link.rate).map(amount);
                });
                links.retain(|link| known(&link.from) && known(&link.to));
                links.truncate(NODES_MAX * NODES_MAX);
                disagree.iter_mut().for_each(name);
                disagree.retain(known);
                disagree.truncate(NODES_MAX);
                for rates in [received, sent] {
                    newest(rates, RATES_MAX, |rate| finite(rate).map(amount));
                }
            }
            Figure::Map { spots: all } => spots(all),
            Figure::Store { pools, devices } => {
                pools.truncate(POOLS_MAX);
                pools.iter_mut().for_each(pool);
                let mut room = DEVICES_MAX;
                for group in devices.iter_mut() {
                    name(&mut group.machine);
                    group.devices.truncate(room);
                    room -= group.devices.len();
                    for device in &mut group.devices {
                        device.life = finite(device.life).map(share);
                    }
                }
                devices.retain(|group| !group.devices.is_empty());
            }
            Figure::Day {
                now,
                since,
                program,
                slots,
                spans: failed,
            } => {
                *since = since.filter(|since| *since <= *now);
                program.iter_mut().for_each(name);
                newest(slots, SLOTS_MAX, |slot| finite(slot).map(amount));
                spans(failed);
            }
            Figure::Reach { things, refused } => {
                things.truncate(THINGS_MAX);
                things.iter_mut().for_each(|thing| name(&mut thing.name));
                refused.truncate(REFUSED_MAX);
            }
            Figure::Playing {
                title,
                picture: still,
                place,
                position,
                left: _,
                arriving,
            } => {
                title.iter_mut().for_each(name);
                place.iter_mut().for_each(name);
                picture(still);
                *position = finite(*position).map(share);
                arriving.truncate(ARRIVING_MAX);
                for one in arriving {
                    let Arriving {
                        title,
                        picture: poster,
                        share: here,
                        ..
                    } = one;
                    name(title);
                    picture(poster);
                    *here = share(*here);
                }
            }
            Figure::Phase {
                total,
                behind,
                urgent,
                job: running,
            } => {
                *behind = (*behind).min(*total);
                *urgent = (*urgent).min(*behind);
                running.iter_mut().for_each(job);
            }
            Figure::Tasks { tasks, week } => {
                tasks.truncate(TASKS_MAX);
                for task in tasks {
                    name(&mut task.name);
                    task.share = share(task.share);
                    task.value.iter_mut().for_each(name);
                }
                week.truncate(WEEK);
                for day in week.iter_mut().flatten() {
                    day.truncate(TASKS_MAX);
                    day.iter_mut().for_each(|one| *one = share(*one));
                }
            }
            Figure::Trace {
                points,
                plan,
                range,
                target,
                days,
                whole,
                axis,
                named,
                over,
            } => {
                let longest = points.len().max(plan.len()).max(days.len());
                let dropped = longest.saturating_sub(TRACE_MAX);
                for series in [points, plan, days] {
                    series.drain(..dropped.min(series.len()));
                    series.iter_mut().for_each(|point| *point = finite(*point));
                }
                if dropped > 0 {
                    // It names the first period, which went.
                    *axis = None;
                }
                *range = ordered(*range);
                *target = finite(*target);
                *whole = finite(*whole);
                *named = named_points(std::mem::take(named), dropped, longest);
                over.iter_mut().for_each(name);
            }
            Figure::Workers { workers } => {
                workers.truncate(WORKERS_MAX);
                for worker in workers {
                    name(&mut worker.name);
                    worker.note.iter_mut().for_each(name);
                    worker.value.iter_mut().for_each(name);
                    worker.step = worker
                        .step
                        .map(|step| step.min(worker.steps.unwrap_or(step)));
                }
            }
            Figure::Queue {
                capacity,
                running,
                providers,
                ..
            } => {
                *capacity = amount(*capacity);
                running.truncate(RUNNING_MAX);
                for one in running {
                    name(&mut one.name);
                    one.amount = amount(one.amount);
                }
                providers.truncate(PROVIDERS_MAX);
                for one in providers {
                    name(&mut one.name);
                    one.amount = amount(one.amount);
                    one.free = finite(one.free).map(|free| free.clamp(0.0, one.amount));
                }
            }
            Figure::Decks { decks, ahead } => {
                decks.truncate(DECKS_MAX);
                for deck in decks {
                    name(&mut deck.name);
                    deck.done = deck.done.min(deck.due);
                }
                ahead.truncate(AHEAD_MAX);
            }
            Figure::Board { steps, things } => {
                steps.truncate(LANE_STEPS_MAX);
                steps.iter_mut().for_each(name);
                things.truncate(LANES_MAX);
                for lane in things {
                    name(&mut lane.name);
                    if let Some(note) = &mut lane.note {
                        *note = clean_to(note, NOTE_MAX_BYTES);
                    }
                    lane.counts.resize(steps.len(), 0);
                }
            }
            Figure::Unknown => {}
        }
        self
    }
}
