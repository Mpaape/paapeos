//! The small dial of an app's icon (ADR 88): the figure of its screen at 40
//! units, from the same readings. It is drawn with plain areas, without the
//! texture and without a `clipPath`: many stand on one page.

use super::svg::{arc, area, circle, f2, line, sector, INK, NIGHT, NOW, RIM, SOFT, WARN};
use super::Frame;
use paapeos_core::model::Health;
use paapeos_core::presentation::figure::{
    Arriving, Deck, Extent, Figure, Gauged, Lane, Link, Node, Part, Pool, Reached, Role, Running,
    Span, Task, Worker,
};

/// What there is.
const LIT: &str = "#ff3d63";
/// The same, missing or free.
const DARK: &str = "#461424";
/// A failure that lasts.
const FAILED: &str = "#ff6b78";
/// The floor of a part that takes room.
const FLOOR: &str = "#1b0716";
/// The middle of the box.
const C: f64 = 20.0;
/// The most parts of one figure that are told apart at this size.
const PARTS: usize = 8;
/// Rounded ends.
const ROUND: &str = r#"stroke-linecap="round""#;
/// Not known, or not begun.
const HOLLOW: &str = r#"stroke-dasharray="3 3""#;

/// The small dial of `figure`, as an SVG document; `None` when there is
/// nothing to draw, and for a kind this build does not know: the app keeps
/// its icon.
pub(crate) fn mini(figure: &Figure) -> Option<String> {
    let (width, height) = Frame::Mini.size();
    inside(figure).map(|drawn| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" aria-hidden="true">{drawn}</svg>"#
        )
    })
}

/// The same without its document, for a page that holds each once.
pub(crate) fn inside(figure: &Figure) -> Option<String> {
    match figure {
        Figure::Gauges { things, .. } => gauges(things),
        Figure::Load { percent, parts, .. } => load(*percent, parts),
        Figure::Links { nodes, links, .. } => paths(nodes, links),
        Figure::Map { spots } => super::map::small(spots),
        Figure::Store { pools, .. } => pools.first().and_then(store),
        Figure::Day { now, spans, .. } => Some(day(*now, spans)),
        Figure::Reach { things, .. } => reach(things),
        Figure::Playing {
            title,
            position,
            arriving,
            ..
        } => playing(title.is_some().then_some(position.unwrap_or(0.0)), arriving),
        Figure::Phase { total, behind, .. } => phase(*total, *behind),
        Figure::Tasks { tasks, .. } => bands(tasks),
        Figure::Trace {
            points,
            plan,
            range,
            ..
        } => trace(points, !plan.is_empty() && range.is_none()),
        Figure::Workers { workers } => crew(workers),
        Figure::Queue {
            capacity,
            running,
            waiting,
            ..
        } => queue(*capacity, running, *waiting),
        Figure::Decks { decks, .. } => columns(decks),
        Figure::Board { things, .. } => heaps(things),
        _ => None,
    }
}

#[expect(clippy::cast_precision_loss, reason = "small counts")]
fn n(count: usize) -> f64 {
    count as f64
}

/// A share as it can be drawn.
fn share(of: f64) -> f64 {
    if of.is_finite() {
        of.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn disc(x: f64, y: f64, r: f64, colour: &str) -> String {
    area(&circle(x, y, r), colour, "")
}

fn rim(x: f64, y: f64, r: f64, colour: &str, width: f64, more: &str) -> String {
    line(&circle(x, y, r), colour, width, more)
}

/// The things in at most [`PARTS`] runs, each spoken for by `worst` of it.
fn runs<T, U>(things: &[T], worst: impl Fn(&[T]) -> U) -> Vec<U> {
    things
        .chunks(things.len().div_ceil(PARTS).max(1))
        .map(worst)
        .collect()
}

/// One blade a thing, as long as its worst measure against its limit.
fn gauges(things: &[Gauged]) -> Option<String> {
    let blade = |some: &[Gauged]| {
        let of = |thing: &Gauged| {
            (thing.state != Some(Health::Down)).then(|| {
                let used = thing.values.iter().flatten();
                used.map(|value| share(value.percent / value.limit.unwrap_or(100.0).max(1.0)))
                    .reduce(f64::max)
            })?
        };
        some.iter().filter_map(of).reduce(f64::max)
    };
    let blades = runs(things, blade);
    if blades.is_empty() {
        return None;
    }
    let turn = 360.0 / n(blades.len());
    let gap = if blades.len() == 1 { 0.0 } else { 4.0 };
    let mut lit = String::new();
    for (i, length) in blades.iter().enumerate() {
        if let Some(length) = length {
            let middle = n(i) * turn;
            let (from, to) = (middle - turn / 2.0 + gap, middle + turn / 2.0 - gap);
            lit += &sector(C, C, 4.0, 4.0 + 13.0 * length, from, to);
        }
    }
    Some(if lit.is_empty() {
        rim(C, C, 16.0, SOFT, 1.5, HOLLOW)
    } else {
        disc(C, C, 17.0, DARK) + &area(&lit, LIT, r#"fill-rule="evenodd""#)
    })
}

/// What fills the whole, the largest part first; without parts, its share.
fn load(percent: Option<f64>, parts: &[Part]) -> Option<String> {
    let mut shares: Vec<f64> = parts.iter().map(|part| share(part.share)).collect();
    shares.sort_by(|a, b| b.total_cmp(a));
    let Some(largest) = shares.first().copied().filter(|largest| *largest > 0.0) else {
        let to = -130.0 + 260.0 * share(percent? / 100.0);
        return Some(
            disc(C, C, 11.0, LIT)
                + &line(
                    &arc(C, C, 16.0, -130.0, 130.0),
                    SOFT,
                    1.5,
                    r#"opacity=".6""#,
                )
                + &line(&arc(C, C, 16.0, -130.0, to), NOW, 2.5, ""),
        );
    };
    let places = [
        (14.0, 16.0, 7.0),
        (25.0, 25.0, 5.5),
        (26.0, 14.0, 4.5),
        (14.0, 28.0, 3.0),
    ];
    let mut holes = String::new();
    for ((x, y, r), share) in places.into_iter().zip(shares) {
        holes += &circle(x, y, (r * (share / largest).sqrt()).max(1.2));
    }
    let edge = format!(r#"stroke="{RIM}" stroke-width=".8""#);
    Some(disc(C, C, 16.0, LIT) + &area(&holes, FLOOR, &edge))
}

/// The outside above, and three of what it reaches: those with a problem
/// first, otherwise in their order.
fn paths(nodes: &[Node], links: &[Link]) -> Option<String> {
    let cut = |node: &Node| {
        node.state == Some(Health::Down)
            || links
                .iter()
                .any(|link| link.to == node.id && link.state == Some(Health::Down))
    };
    let outside = nodes.iter().find(|node| node.role == Role::Outside);
    let mut ends: Vec<(usize, bool)> = nodes
        .iter()
        .filter(|node| !matches!(node.role, Role::Outside | Role::Router))
        .map(cut)
        .enumerate()
        .collect();
    if nodes.is_empty() {
        return None;
    }
    ends.sort_by_key(|(at, cut)| (!cut, *at));
    ends.truncate(3);
    ends.sort_unstable();
    let mut out = if outside.is_some_and(cut) {
        rim(C, 13.0, 9.0, SOFT, 1.5, HOLLOW)
    } else {
        disc(C, 13.0, 9.0, LIT)
    };
    let (mut whole, mut broken) = ("M20 24v5".to_owned(), String::new());
    let mut dots = String::new();
    let first = C - 13.0 * (n(ends.len()) - 1.0).max(0.0) / 2.0;
    for (i, (_, cut)) in ends.into_iter().enumerate() {
        let x = first + 13.0 * n(i);
        let leg = format!("M20 29L{} 35", f2(x));
        if cut {
            broken += &leg;
            let edge = format!(r#"stroke="{SOFT}" stroke-width="1.3""#);
            dots += &area(&circle(x, 36.0, 2.4), NIGHT, &edge);
        } else {
            whole += &leg;
            dots += &disc(x, 36.0, 2.6, INK);
        }
    }
    if !broken.is_empty() {
        out += &line(&broken, SOFT, 1.5, r#"stroke-dasharray="1.5 2""#);
    }
    Some(out + &line(&whole, NOW, 2.2, ROUND) + &dots)
}

/// How high, from 0 at the foot to 1, a circle is filled when `used` of its
/// area is.
pub(super) fn level(used: f64) -> f64 {
    let filled = |height: f64| {
        let d = 1.0 - 2.0 * height;
        (d.acos() - d * (1.0 - d * d).sqrt()) / std::f64::consts::PI
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..20 {
        let middle = f64::midpoint(low, high);
        if filled(middle) < used {
            low = middle;
        } else {
            high = middle;
        }
    }
    f64::midpoint(low, high)
}

/// The first pool, filled as far as it is used.
#[expect(clippy::cast_precision_loss, reason = "a share of a capacity")]
fn store(pool: &Pool) -> Option<String> {
    if pool.capacity == 0 {
        return None;
    }
    let bytes: u64 = pool.parts.iter().map(|part| part.bytes).sum();
    let used = share(bytes as f64 / pool.capacity as f64);
    let r = 16.0;
    let mut out = disc(C, C, r, DARK);
    let y = C + r - 2.0 * r * level(used);
    let half = (r * r - (y - C) * (y - C)).max(0.0).sqrt();
    if used >= 0.995 {
        out = disc(C, C, r, LIT);
    } else if used > 0.0 {
        let far = u8::from(y < C);
        let filled = format!(
            "M{} {y}A{r} {r} 0 {far} 0 {} {y}z",
            f2(C - half),
            f2(C + half),
            y = f2(y)
        );
        out += &area(&filled, LIT, "");
    }
    Some(out + &rim(C, C, r, RIM, 1.0, "") + &line(&format!("M2 {}h36", f2(y)), NOW, 2.0, ""))
}

/// The day up to now, at the top; what fails and still does is cut from it.
#[expect(clippy::cast_precision_loss, reason = "seconds of one day")]
fn day(now: u64, spans: &[Span]) -> String {
    const DAY: f64 = 86_400.0;
    let since = spans
        .iter()
        .filter(|span| span.to.is_none() && !span.solved)
        .map(|span| now.saturating_sub(span.from))
        .max();
    let dots = r#"stroke-dasharray="1.5 2""#;
    let Some(since) = since else {
        return disc(C, C, 12.0, LIT) + &rim(C, C, 16.0, INK, 2.5, dots);
    };
    let cut = 360.0 * (1.0 - (since as f64 / DAY)).clamp(0.02, 0.94);
    area(&sector(C, C, 0.0, 12.0, 0.0, cut), LIT, "")
        + &line(&arc(C, C, 16.0, 3.0, (cut - 3.0).max(4.0)), INK, 2.5, dots)
        + &line(&arc(C, C, 16.0, cut + 2.0, 357.0), FAILED, 4.0, "")
}

/// What is protected, dark; a beam comes in where something answers from
/// outside and nobody declared it.
fn reach(things: &[Reached]) -> Option<String> {
    if things.is_empty() {
        return None;
    }
    let open = things.iter().any(|thing| {
        let beyond = thing.reach == Extent::Outside || thing.within.is_some();
        beyond && thing.measured && !thing.declared
    });
    let beam = if open {
        area("M35 13L20 20l13.5 6z", WARN, "")
    } else {
        String::new()
    };
    Some(disc(C, C, 16.0, LIT) + &disc(C, C, 12.5, NIGHT) + &beam + &disc(C, C, 3.0, INK))
}

/// A title as far as it has gone, else what arrives.
fn playing(position: Option<f64>, arriving: &[Arriving]) -> Option<String> {
    let bar = |from: f64, width: f64, colour: &str| {
        let path = format!("M{} 8h{}v24h-{}z", f2(from), f2(width), f2(width));
        area(&path, colour, "")
    };
    if let Some(position) = position {
        let gone = 34.0 * share(position);
        let head = format!("M{} 5v30", f2(3.0 + gone));
        return Some(bar(3.0, 34.0, DARK) + &bar(3.0, gone, LIT) + &line(&head, NOW, 2.0, ""));
    }
    let first = arriving.first()?;
    let here = format!("M3 35h{}", f2(34.0 * share(first.share)));
    Some(
        line("M3 8h34v22h-34z", SOFT, 1.5, HOLLOW)
            + &line("M3 35h34", SOFT, 1.5, r#"opacity=".6""#)
            + &line(&here, NOW, 2.2, ""),
    )
}

/// The part that is up to date, lit.
fn phase(total: u32, behind: u32) -> Option<String> {
    if total == 0 {
        return None;
    }
    let done = 1.0 - share(f64::from(behind) / f64::from(total));
    if behind == 0 {
        return Some(disc(C, C, 16.0, LIT));
    }
    let edge = 2.0 * done - 1.0;
    let lit = format!(
        "M20 4A16 16 0 0 1 20 36A{} 16 0 0 {} 20 4z",
        f2((16.0 * edge.abs()).max(0.01)),
        u8::from(edge > 0.0)
    );
    Some(disc(C, C, 16.0, DARK) + &area(&lit, LIT, ""))
}

/// One band a thing to do, lit as far as it is done.
fn bands(tasks: &[Task]) -> Option<String> {
    if tasks.is_empty() {
        return None;
    }
    let mean =
        |some: &[Task]| some.iter().map(|task| share(task.share)).sum::<f64>() / n(some.len());
    let done = runs(tasks, mean);
    let (r, step) = (16.0, 32.0 / n(done.len()));
    let half = |y: f64| (r * r - (y - C) * (y - C)).max(0.0).sqrt();
    let (mut dark, mut lit) = (String::new(), String::new());
    for (i, done) in done.into_iter().enumerate() {
        let top = C - r + n(i) * step + 0.7;
        let foot = top + step - 1.4;
        let (above, below) = (half(top), half(foot));
        // From the left edge of the circle to `to`, or to its right edge.
        let band = |to: f64| {
            let right = |half: f64| f2((C + half).min(to));
            format!(
                "M{} {top}A16 16 0 0 0 {} {foot}L{} {foot}{}{} {top}z",
                f2(C - above),
                f2(C - below),
                right(below),
                if to >= C + r { "A16 16 0 0 0 " } else { "L" },
                right(above),
                top = f2(top),
                foot = f2(foot),
            )
        };
        dark += &band(C + r);
        let to = C - r + 2.0 * r * done;
        if to > C - above.min(below) {
            lit += &band(to);
        }
    }
    let lit = if lit.is_empty() {
        lit
    } else {
        area(&lit, LIT, "")
    };
    Some(area(&dark, DARK, "") + &lit)
}

/// The values, and at their end the present one: against a plan that falls,
/// or in the range it is usually in.
fn trace(points: &[Option<f64>], planned: bool) -> Option<String> {
    let known: Vec<f64> = points
        .iter()
        .flatten()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    let some = runs(&known, |some| some.last().copied().unwrap_or_default());
    if some.is_empty() {
        return None;
    }
    let (low, high) = some.iter().fold((f64::MAX, f64::MIN), |(low, high), v| {
        (low.min(*v), high.max(*v))
    });
    let room = (high - low).max(f64::EPSILON);
    let last = points.iter().rposition(Option::is_some).unwrap_or(0) + 1;
    let gone = n(last) / n(points.len());
    let (from, to) = if planned {
        (4.0, 8.0 + 20.0 * gone)
    } else {
        (3.0, 25.0)
    };
    let step = (to - from) / n(some.len().max(2) - 1);
    let mut path = String::new();
    let (mut x, mut y) = (from, C);
    for (i, value) in some.iter().enumerate() {
        if i > 0 {
            x += step;
        }
        y = 26.0 - 18.0 * (value - low) / room;
        if high - low <= f64::EPSILON {
            y = C;
        }
        path += &format!("{}{} {}", if i == 0 { "M" } else { "L" }, f2(x), f2(y));
    }
    let join = r#"stroke-linejoin="round""#;
    Some(if planned {
        line(
            "M4 6L36 34",
            INK,
            1.6,
            r#"stroke-dasharray="1.5 4" stroke-linecap="round""#,
        ) + &line(&path, LIT, 2.5, join)
            + &disc(x, y, 8.0, LIT)
            + &line("M4 37h32", SOFT, 1.5, "")
    } else {
        disc(x, y, 11.0, LIT)
            + &line(&path, INK, 2.5, join)
            + &area(
                &circle(x, y, 3.5),
                NOW,
                &format!(r#"stroke="{NIGHT}" stroke-width="1.5""#),
            )
    })
}

/// Four who work, each with as much of a ring as of its job is done.
fn crew(workers: &[Worker]) -> Option<String> {
    let places: &[(f64, f64)] = match workers.len() {
        0 => return None,
        1 => &[(20.0, 20.0)],
        2 => &[(11.0, 20.0), (29.0, 20.0)],
        _ => &[(12.0, 12.0), (28.0, 12.0), (12.0, 28.0), (28.0, 28.0)],
    };
    // Who waits for a person or has stopped is among those drawn.
    let mut shown: Vec<(usize, &Worker)> = workers.iter().enumerate().collect();
    shown.sort_by_key(|(at, one)| (!one.waits && one.state.is_none(), *at));
    shown.truncate(places.len());
    shown.sort_by_key(|(at, _)| *at);
    let r = if workers.len() == 1 { 11.0 } else { 5.5 };
    let mut out = String::new();
    for ((_, one), (x, y)) in shown.into_iter().zip(places) {
        out += &if one.state == Some(Health::Down) {
            rim(*x, *y, r - 0.5, SOFT, 1.2, r#"stroke-dasharray="2 2""#)
        } else {
            disc(*x, *y, r, LIT)
        };
        let colour = if one.waits { WARN } else { NOW };
        if let Some(step) = one.step.or(one.waits.then_some(0)) {
            let steps = f64::from(one.steps.unwrap_or(4).max(1));
            let done = share(f64::from(step + 1) / steps);
            out += &line(
                &arc(*x, *y, r + 2.8, 0.0, (358.0 * done).max(20.0)),
                colour,
                2.0,
                "",
            );
        }
    }
    Some(out)
}

/// What runs, as slices of what there is; under it, who waits.
fn queue(capacity: f64, running: &[Running], waiting: u32) -> Option<String> {
    if !capacity.is_finite() || capacity <= 0.0 {
        return None;
    }
    let mut out = disc(C, 18.0, 15.0, DARK);
    let amounts = runs(running, |some| {
        some.iter().map(|one| one.amount).sum::<f64>()
    });
    let (mut slices, mut from) = (String::new(), 0.0);
    for amount in amounts {
        let turn = (360.0 * share(amount / capacity)).min(360.0 - from);
        if turn > 1.0 {
            let gap = (turn / 6.0).min(3.0);
            slices += &sector(C, 18.0, 0.0, 15.0, from + gap, from + turn - gap);
        }
        from += turn;
    }
    if !slices.is_empty() {
        out += &area(&slices, LIT, "");
    }
    out += &rim(C, 18.0, 15.0, RIM, 1.0, "");
    out += &line("M2 37h36", SOFT, 1.2, r#"opacity=".6""#);
    let mut who = String::new();
    for i in 0..waiting.min(3) {
        who += &circle(5.0 + 6.0 * f64::from(i), 37.0, 2.4);
    }
    if !who.is_empty() {
        let edge = format!(r#"stroke="{INK}" stroke-width="1.3""#);
        out += &area(&who, NIGHT, &edge);
    }
    Some(out)
}

/// A column a deck, as wide as what is due, lit as far as it was done.
fn columns(decks: &[Deck]) -> Option<String> {
    let due: Vec<(f64, f64)> = decks
        .iter()
        .filter(|deck| deck.due > 0)
        .take(5)
        .map(|deck| {
            let due = f64::from(deck.due);
            (due, share(f64::from(deck.done) / due))
        })
        .collect();
    let all: f64 = due.iter().map(|(due, _)| due).sum();
    if decks.is_empty() {
        return None;
    }
    if due.is_empty() {
        // Nothing is due: all of it was done.
        return Some(disc(C, C, 16.0, LIT));
    }
    let r = 16.0;
    let gap = 1.6;
    let room = 2.0 * r - gap * (n(due.len()) - 1.0);
    let half = |x: f64| (r * r - (x - C) * (x - C)).max(0.0).sqrt();
    let (mut dark, mut lit) = (String::new(), String::new());
    let mut left = C - r;
    for (due, done) in due {
        let right = left + room * due / all;
        // Across the circle, from the foot up to `top`.
        let column = |top: f64| {
            let up = |x: f64| f2((C - half(x)).max(top));
            let foot = |x: f64| f2(C + half(x));
            let (l, r) = (f2(left), f2(right));
            // A column over the middle meets the top of the circle between
            // its two edges.
            let arc = if top <= C - 16.0 {
                "A16 16 0 0 1 "
            } else {
                "L"
            };
            format!(
                "M{l} {}{arc}{r} {}L{r} {}A16 16 0 0 1 {l} {}z",
                up(left),
                up(right),
                foot(right),
                foot(left)
            )
        };
        dark += &column(C - r);
        if done >= 1.0 {
            lit += &column(C - r);
        } else if done > 0.0 {
            let tall = half(f64::midpoint(left, right));
            lit += &column(C + tall - 2.0 * tall * done);
        }
        left = right + gap;
    }
    let lit = if lit.is_empty() {
        lit
    } else {
        area(&lit, LIT, "")
    };
    Some(area(&dark, DARK, "") + &lit)
}

/// What all of them hold, a column a step, the end first and lit; amber on
/// top where something waits for somebody.
fn heaps(things: &[Lane]) -> Option<String> {
    let steps = things.iter().map(|lane| lane.counts.len()).max()?;
    let sum = |step: usize| -> f64 {
        let held = things.iter().filter_map(|lane| lane.counts.get(step));
        held.map(|held| f64::from(*held)).sum()
    };
    let sums: Vec<f64> = (0..steps).rev().map(sum).collect();
    let most = sums.iter().copied().fold(0.0, f64::max);
    if most <= 0.0 {
        return None;
    }
    let wide = 34.0 / n(steps);
    let mut out = String::new();
    for (at, held) in sums.into_iter().enumerate() {
        let (x, tall) = (3.0 + wide * n(at), 2.0 + 28.0 * held / most);
        let (width, tall) = (f2(wide - 3.0), f2(tall));
        let heap = format!("M{} 36v-{tall}h{width}v{tall}z", f2(x + 1.5));
        out += &area(&heap, if at == 0 { LIT } else { DARK }, "");
        out += &line(&heap, RIM, 0.8, r#"opacity=".7""#);
    }
    if things.iter().any(|lane| lane.waiting > 0) {
        out += &disc(33.0, 7.0, 4.0, WARN);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn drawn(figure: serde_json::Value) -> Option<String> {
        mini(&serde_json::from_value(figure).unwrap())
    }

    /// One of each kind, with as much as a server may hold.
    fn full() -> Vec<serde_json::Value> {
        let reading = |percent| json!({ "percent": percent, "limit": 85.0 });
        vec![
            json!({ "kind": "gauges", "measures": ["CPU", "Memory"], "things": (0..40).map(|i|
                json!({ "name": "alfa", "values": [reading(f64::from(i) * 2.3), reading(31.7)] })).collect::<Vec<_>>() }),
            json!({ "kind": "load", "measure": "Memory", "percent": 94.0, "parts":
                Vec::from([0.4, 0.21, 0.15, 0.07, 0.04].map(|share| json!({ "name": "alfa", "share": share }))) }),
            json!({ "kind": "links", "links": [{ "from": "r", "to": "2", "state": "down" }], "nodes":
                Vec::from([("o", "outside"), ("r", "router"), ("1", "resolver"), ("2", "resolver"), ("3", "machine"), ("4", "machine")]
                    .map(|(id, role)| json!({ "id": id, "name": id, "role": role }))) }),
            json!({ "kind": "map", "spots": (0..20).map(|i| json!({ "id": i.to_string(), "name": "alfa",
                "what": "machine", "state": if i % 3 == 0 { "down" } else { "up" } })).collect::<Vec<_>>() }),
            json!({ "kind": "store", "pools": [{ "name": "alfa", "capacity": 29, "parts": [{ "name": "a", "bytes": 21 }] }] }),
            json!({ "kind": "day", "now": 100_000, "spans": [{ "name": "alfa", "from": 86_800 }] }),
            json!({ "kind": "reach", "things": [{ "name": "alfa", "reach": "outside", "measured": true }] }),
            json!({ "kind": "playing", "title": "Alfa", "position": 0.58 }),
            json!({ "kind": "playing", "arriving": [{ "title": "Alfa", "share": 0.31 }] }),
            json!({ "kind": "phase", "total": 47, "behind": 9, "urgent": 2 }),
            json!({ "kind": "tasks", "tasks": (0..20).map(|i|
                json!({ "name": "alfa", "share": f64::from(i) / 19.0 })).collect::<Vec<_>>() }),
            json!({ "kind": "trace", "points": (0..31).map(|i| (i < 24).then(|| 4000.0 - 87.3 * f64::from(i))).collect::<Vec<_>>(),
                "plan": [4000.0, 0.0] }),
            json!({ "kind": "trace", "points": [74.1, 73.9, 73.2, null, 72.4], "range": [71.6, 73.6] }),
            json!({ "kind": "workers", "workers": (0..9).map(|i|
                json!({ "name": "alfa", "step": i % 4, "steps": 4, "waits": i == 7 })).collect::<Vec<_>>() }),
            json!({ "kind": "queue", "capacity": 29.0, "waiting": 9, "done": 1, "failed": 0, "running":
                Vec::from([2.5, 2.0, 0.9].map(|amount| json!({ "name": "alfa", "amount": amount }))) }),
            json!({ "kind": "decks", "decks": Vec::from([(21, 9), (8, 5), (6, 0), (3, 3)].map(|(due, done)|
                json!({ "name": "alfa", "due": due, "done": done }))) }),
            json!({ "kind": "board", "steps": ["To do", "Doing", "Done"], "things":
                Vec::from([[6, 3, 12], [0, 0, 21]].map(|counts| json!({ "name": "alfa", "counts": counts, "waiting": 1 }))) }),
        ]
    }

    #[test]
    fn a_small_dial_is_small_and_stands_alone() {
        for figure in full() {
            let kind = figure["kind"].clone();
            let dial = drawn(figure.clone()).unwrap_or_else(|| panic!("{kind}"));
            assert!(dial.len() < 1200, "{kind}: {}", dial.len());
            for refused in ["NaN", "inf", "clipPath", "url(", "href", "<text"] {
                assert!(!dial.contains(refused), "{kind}: {refused} in {dial}");
            }
            assert_eq!(Some(dial), drawn(figure), "{kind}");
        }
    }

    #[test]
    fn with_nothing_to_draw_the_app_keeps_its_icon() {
        for figure in [
            json!({ "kind": "gauges", "measures": [], "things": [] }),
            json!({ "kind": "load", "measure": "Memory" }),
            json!({ "kind": "links", "nodes": [], "links": [] }),
            json!({ "kind": "map", "spots": [] }),
            json!({ "kind": "store", "pools": [] }),
            json!({ "kind": "reach", "things": [] }),
            json!({ "kind": "playing" }),
            json!({ "kind": "phase", "total": 0, "behind": 0, "urgent": 0 }),
            json!({ "kind": "tasks", "tasks": [] }),
            json!({ "kind": "trace", "points": [null] }),
            json!({ "kind": "workers", "workers": [] }),
            json!({ "kind": "queue", "capacity": 0.0, "running": [], "waiting": 0, "done": 0, "failed": 0 }),
            json!({ "kind": "decks", "decks": [] }),
            json!({ "kind": "board", "steps": [], "things": [] }),
            json!({ "kind": "of_a_newer_server" }),
        ] {
            assert_eq!(drawn(figure.clone()), None, "{figure}");
        }
    }

    #[test]
    fn a_dial_has_the_colour_of_a_state_only_when_there_is_one() {
        let calm = [
            json!({ "kind": "day", "now": 100_000, "spans": [{ "name": "a", "from": 9, "to": 90, "solved": true }] }),
            json!({ "kind": "reach", "things": [{ "name": "a", "reach": "outside", "declared": true, "measured": true }] }),
            json!({ "kind": "workers", "workers": [{ "name": "a", "step": 1, "steps": 4 }] }),
        ];
        for figure in calm {
            let dial = drawn(figure).unwrap();
            assert!(!dial.contains(WARN) && !dial.contains(FAILED), "{dial}");
        }
        assert!(drawn(full().remove(5)).unwrap().contains(FAILED));
        assert!(drawn(full().remove(6)).unwrap().contains(WARN));
    }

    #[test]
    fn a_pool_is_lit_by_its_area() {
        for (used, height) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)] {
            assert!((level(used) - height).abs() < 1e-4, "{used}");
        }
        // A quarter of a circle's area stands higher than a quarter of it.
        assert!((level(0.25) - 0.298).abs() < 1e-3, "{}", level(0.25));
        assert!(level(0.25) > 0.25 && level(0.75) < 0.75);
    }
}
