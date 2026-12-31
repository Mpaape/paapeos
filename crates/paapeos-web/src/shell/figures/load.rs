//! One measure of one thing (ADR 88): a scale round the whole, and in it what
//! fills it, a part each, or how it went over time.

use super::gauges::{controls as things_controls, turbine, Turn};
use super::mark::{hatch_line, mark, State};
use super::pieces::wrap_words;
use super::svg::{
    arc, area, circle, dark, document, esc, f2, halo, line, lit, polar, ray, text, Ids, Type, INK,
    NIGHT, NOW, RIM, SOFT, WARN,
};
use super::{Frame, Words};
use lru::LruCache;
use paapeos_core::presentation::figure::{Figure, Gauged, History, Part};
use std::num::NonZeroUsize;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// The wall of a part's hollow, and its floor.
const WALL: &str = "#7d1c47";
const FLOOR: &str = "#1b0716";
/// The least size of a name in a part.
const READ: f64 = 10.5;
/// How much of the width is what was, when it is told when a store is full.
const PAST: f64 = 0.72;
/// Where the way from one of many to its own figure leaves their circle.
const LEAVES: f64 = 125.0;
/// The radius of the least place a finger finds.
const TOUCH: f64 = 22.0;

/// Where the figure stands, and the largest size of a name in it.
#[derive(Clone, Copy)]
struct Place {
    whole: (f64, f64, f64),
    size: f64,
}

fn place(frame: Frame) -> Place {
    match frame {
        Frame::Wide => Place {
            whole: (560.0, 340.0, 214.0),
            size: 24.0,
        },
        other => Place {
            whole: other.place(),
            size: 19.0,
        },
    }
}

pub(super) fn paint(figure: &Figure, frame: Frame, words: &Words) -> String {
    let mut ids = Ids::default();
    if frame == Frame::Mini {
        return document(frame, &small(figure), "");
    }
    let place = place(frame);
    let drawing = whole(&mut ids, figure, place, words);
    document(frame, &drawing, &controls(figure, place, words))
}

/// The figure of one thing beside the others it was chosen from, for a
/// computer: `at` is where it stands among them.
pub(super) fn beside(
    figure: &Figure,
    (measures, things, at): (&[String], &[Gauged], usize),
    words: &Words,
) -> String {
    let mut ids = Ids::default();
    let place = place(Frame::Wide);
    let (cx, cy, r) = place.whole;
    let turn = Turn {
        cx: 150.0,
        cy: 340.0,
        r: 112.0,
        name: 8,
        alone: false,
        // The scale round its own figure begins there, with its marks.
        wide: cx - r - 29.0,
        chosen: Some(at),
    };
    // From the one that is open to its own figure, round the others.
    let each = 360.0 / things.len().max(1) as f64;
    let angle = at as f64 * each;
    let round = |from, to| arc(turn.cx, turn.cy, turn.r + 8.0, from, to);
    let (turned, leaves) = match angle {
        angle if angle > 180.0 => (round(LEAVES, angle - each / 2.0), LEAVES),
        angle if angle < 60.0 && each < 180.0 => (round(angle + each / 2.0, LEAVES), LEAVES),
        _ => (String::new(), angle.min(90.0) + 34.0),
    };
    let (x, y) = polar(turn.cx, turn.cy, turn.r + 8.0, leaves);
    let (to, level) = polar(cx, cy, r + 34.0, 250.0);
    let way = format!(
        "{turned}M{} {}H{}L{} {}H{}",
        f2(x),
        f2(y),
        f2(x + (to - x) * 0.5),
        f2(x + (to - x) * 0.7),
        f2(level),
        f2(to)
    );
    let drawing = turbine(&mut ids, measures.len(), things, &turn)
        + &line(&way, NOW, 2.0, "")
        + &area(&circle(to, level, 4.0), NOW, "")
        + &whole(&mut ids, figure, place, words);
    let parts = controls(figure, place, words);
    let over = things_controls(measures, things, &turn, words)
        + &parts.replace(r#"tabindex="0""#, r#"tabindex="-1""#);
    document(Frame::Wide, &drawing, &over)
}

/// The one of an icon: how full it is.
fn small(figure: &Figure) -> String {
    let Figure::Load { percent, .. } = figure else {
        return String::new();
    };
    let (cx, cy, r) = Frame::Mini.place();
    let full = percent.unwrap_or(0.0).clamp(0.0, 100.0);
    let track = arc(cx, cy, r - 1.0, -130.0, 130.0);
    let mut out = area(&circle(cx, cy, r - 6.0), "#ff3d63", "") + &line(&track, SOFT, 1.2, "");
    if full > 0.0 {
        let to = -130.0 + 260.0 * full / 100.0;
        out += &line(&arc(cx, cy, r - 1.0, -130.0, to), NOW, 2.5, "");
    }
    out
}

fn whole(ids: &mut Ids, figure: &Figure, place: Place, words: &Words) -> String {
    let Figure::Load {
        percent,
        limit,
        before,
        parts,
        history,
        ..
    } = figure
    else {
        return String::new();
    };
    let (cx, cy, r) = place.whole;
    let Some(percent) = percent else {
        // No reading: the place of it, and whether the thing itself stopped.
        let ring = format!(r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6""#);
        let stopped = parts
            .iter()
            .any(|part| State::of(part.state) == Some(State::Stopped));
        if !parts.is_empty() && !stopped {
            // What fills it is known, and not out of how much: no scale.
            return halo(cx, cy, r, 0.8)
                + &lit(ids, place.whole, None, 1.0)
                + &filled(parts, place, words)
                + &line(&circle(cx, cy, r), RIM, 1.8, "");
        }
        let out = halo(cx, cy, r, 0.3)
            + &dark(ids, place.whole, 0.1)
            + &area(&circle(cx, cy, r), "none", &ring);
        return if stopped {
            out + &mark(cx, cy, State::Stopped, 24.0)
        } else {
            out
        };
    };
    let mut out = halo(cx, cy, r, 0.8);
    match history {
        _ if !parts.is_empty() => {
            out += &lit(ids, place.whole, None, 1.0);
            out += &filled(parts, place, words);
        }
        Some(history) => out += &over_time(ids, history, *percent, *limit, place.whole),
        None => out += &lit(ids, place.whole, None, 1.0),
    }
    out + &scale(*percent, *limit, *before, place.whole)
}

/// Where each part lies: its middle, from the middle of the whole, and its
/// radius; the largest first. The places are looked for on a grid, which
/// takes a while, so they are remembered by the shares they were found for.
fn places(parts: &[Part], r: f64) -> Arc<Vec<(usize, f64, f64, f64)>> {
    type Found = LruCache<Vec<u64>, Arc<Vec<(usize, f64, f64, f64)>>>;
    static FOUND: LazyLock<Mutex<Found>> =
        LazyLock::new(|| Mutex::new(LruCache::new(NonZeroUsize::new(128).expect("not zero"))));
    let shares: Vec<f64> = parts.iter().map(|part| part.share.max(0.0)).collect();
    let mut key: Vec<u64> = shares.iter().map(|share| share.to_bits()).collect();
    key.push(r.to_bits());
    let lock = || FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = lock().get(&key) {
        return known.clone();
    }
    let found = Arc::new(look(&shares, r));
    lock().put(key, found.clone());
    found
}

/// The largest first, then each as near the middle as it fits: 7 from the
/// rim, 5 from every other. All a little smaller until all of them fit.
fn look(shares: &[f64], r: f64) -> Vec<(usize, f64, f64, f64)> {
    const STEP: f64 = 3.0;
    let total: f64 = shares.iter().sum();
    let total = if total > 0.0 { total } else { 1.0 };
    let mut order: Vec<usize> = (0..shares.len()).collect();
    order.sort_by(|a, b| shares[*b].total_cmp(&shares[*a]));
    #[allow(clippy::cast_possible_truncation)]
    let steps = (2.0 * r / STEP) as u32;
    let grid = || (0..=steps).map(|at| f64::from(at) * STEP - r);
    let mut part = 0.66;
    for _ in 0..30 {
        let mut found: Vec<(usize, f64, f64, f64)> = Vec::new();
        for at in &order {
            let own = ((shares[*at] / total * part).sqrt() * r).max(5.0);
            let room = r - 7.0 - own;
            let mut best: Option<(f64, f64, f64)> = None;
            if found.is_empty() {
                // One that takes most of it stands nearer the middle.
                let y = -r * 0.02;
                let side = (room * room - y * y).max(0.0).sqrt();
                best = Some((-side.min(r * 0.3), y, 0.0));
            } else {
                for y in grid() {
                    for x in grid() {
                        let away = (x - r * 0.1).hypot(y);
                        let free = x.hypot(y) <= room
                            && best.is_none_or(|(_, _, least)| away < least)
                            && found
                                .iter()
                                .all(|(_, px, py, pr)| (px - x).hypot(py - y) >= pr + own + 5.0);
                        if free {
                            best = Some((x, y, away));
                        }
                    }
                }
            }
            let Some((x, y, _)) = best else {
                break;
            };
            found.push((*at, x, y, own));
        }
        if found.len() == order.len() {
            return found;
        }
        part *= 0.95;
    }
    Vec::new()
}

/// A hollow a part. The one without a name is all that had no room for a
/// hollow of its own, and says so.
fn filled(parts: &[Part], place: Place, words: &Words) -> String {
    let (cx, cy, r) = place.whole;
    let mut out = String::new();
    for (at, x, y, own) in places(parts, r).iter() {
        let (part, x, y, own) = (&parts[*at], cx + x, cy + y, *own);
        let state = State::of(part.state);
        let stopped = state == Some(State::Stopped);
        let warned = state == Some(State::Attention);
        if stopped {
            let edge = format!(r#"stroke="{INK}" stroke-width="1.2""#);
            out += &area(&circle(x, y, own), NIGHT, &edge);
            out += &mark(x, y, State::Stopped, (own * 0.5).min(11.0));
            continue;
        }
        out += &area(&circle(x, y, own), WALL, "");
        out += &area(&floor(x, y, own), FLOOR, "");
        out += &if warned {
            line(&circle(x, y, own), WARN, 2.5, "")
        } else {
            line(&circle(x, y, own), RIM, 1.2, r#"stroke-opacity=".75""#)
        };
        let lines = if part.name.is_empty() {
            vec![words.t("figure.others").to_string()]
        } else {
            wrap_words(&part.name, 11)
        };
        let widest = lines
            .iter()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(1);
        let long = widest.max(1) as f64 * 0.56;
        let two = part.value.as_ref().filter(|_| own > 30.0);
        let rows = lines.len() as f64 + if two.is_some() { 0.85 } else { 0.0 };
        let size = place
            .size
            .min(own * 0.36)
            .min(own * 1.72 / long)
            .min(own * 1.55 / rows);
        if size < READ {
            continue;
        }
        let how = Type {
            size,
            name: true,
            ..Type::default()
        };
        let start = if two.is_some() {
            y - ((lines.len() as f64 - 1.0) * 0.55 + 0.15) * size
        } else {
            y + ((1.0 - lines.len() as f64) * 0.55 + 0.3) * size
        };
        for (at, line) in lines.iter().enumerate() {
            let baseline = start + at as f64 * size * 1.08;
            out += &text(x, baseline, line, how);
        }
        if let Some(value) = two {
            let how = Type {
                size: (size * 0.8).max(11.0),
                colour: if warned { WARN } else { SOFT },
                ..Type::default()
            };
            let baseline =
                start + (lines.len().saturating_sub(1)) as f64 * size * 1.08 + size * 1.05;
            out += &text(x, baseline, value, how);
        }
    }
    out
}

/// The floor of a hollow: its circle, a little down and to the right, within
/// the hollow itself.
fn floor(x: f64, y: f64, r: f64) -> String {
    let (dx, dy) = (r * 0.1, r * 0.13);
    let far = dx.hypot(dy);
    let half = (r * r - far * far / 4.0).sqrt();
    let (mx, my) = (x + dx / 2.0, y + dy / 2.0);
    let (nx, ny) = (-dy / far * half, dx / far * half);
    let (from, to) = ((mx + nx, my + ny), (mx - nx, my - ny));
    let r = f2(r);
    format!(
        "M{} {}A{r} {r} 0 0 0 {} {}A{r} {r} 0 0 0 {} {}z",
        f2(from.0),
        f2(from.1),
        f2(to.0),
        f2(to.1),
        f2(from.0),
        f2(from.1)
    )
}

/// How the measure went, cut into the whole: lit under the trace, night where
/// nothing was read. For a store that fills, what was takes the left part and
/// the estimate goes on, dashed, to where it is full.
fn over_time(
    ids: &mut Ids,
    history: &History,
    now: f64,
    limit: Option<f64>,
    whole: (f64, f64, f64),
) -> String {
    let (cx, cy, r) = whole;
    let mut points = history.points.clone();
    if let Some(last) = points.last_mut() {
        *last = Some(now);
    }
    let count = points.len().saturating_sub(1).max(1) as f64;
    let wide = if history.full_in.is_some() { PAST } else { 1.0 };
    let step = 2.0 * r * wide / count;
    let left = cx - r;
    let level = |value: f64| cy + r - 2.0 * r * value.clamp(0.0, 100.0) / 100.0;
    let (mut under, mut trace) = (String::new(), String::new());
    let mut from: Option<f64> = None;
    let foot = f2(cy + r);
    for (at, value) in points.iter().enumerate() {
        let x = left + at as f64 * step;
        match value {
            Some(value) => {
                let point = format!("{} {}", f2(x), f2(level(*value)));
                if from.is_none() {
                    under += &format!("M{} {foot}L{point}", f2(x));
                    trace += &format!("M{point}");
                    from = Some(x);
                } else {
                    under += &format!("L{point}");
                    trace += &format!("L{point}");
                }
            }
            None if from.is_some() => {
                under += &format!("L{} {foot}z", f2(x - step));
                from = None;
            }
            None => {}
        }
    }
    let end = left + count * step;
    if from.is_some() {
        under += &format!("L{} {foot}z", f2(end));
    }
    let mut out = dark(ids, whole, 0.14);
    let clip = ids.next();
    out += &format!(
        r##"<clipPath id="{clip}"><path d="{}"/></clipPath><g clip-path="url(#{clip})">"##,
        circle(cx, cy, r)
    );
    out += &lit(ids, whole, Some(&under), 1.0);
    out += &line(&trace, RIM, 1.6, "");
    if let Some(limit) = limit {
        let over = format!("M{} {}H{}", f2(left), f2(level(limit)), f2(cx + r));
        out += &line(&over, WARN, 1.5, r#"stroke-dasharray="2 5""#);
    }
    if let Some(days) = history.full_in {
        let edge = format!("M{} {}V{foot}", f2(end), f2(cy - r));
        out += &line(&edge, NIGHT, 1.5, r#"opacity=".7""#);
        // At the pace it has, it is full `days` steps further on.
        let full = end + step * f64::from(days);
        let way = format!(
            "M{} {}L{} {}",
            f2(end),
            f2(level(now)),
            f2(full),
            f2(level(100.0))
        );
        out += &line(&way, INK, 2.2, r#"stroke-dasharray="6 5""#);
    }
    out += "</g>";
    out += &line(&circle(cx, cy, r), RIM, 1.3, r#"opacity=".7""#);
    let knob = format!(r#"stroke="{NIGHT}" stroke-width="2.5""#);
    out + &area(&circle(end, level(now), 6.0), NOW, &knob)
}

/// The scale round it: the value, what is past its limit, the value of a day
/// before, and the hand.
fn scale(
    percent: f64,
    limit: Option<f64>,
    before: Option<f64>,
    (cx, cy, r): (f64, f64, f64),
) -> String {
    let angle = |value: f64| -130.0 + 260.0 * value.clamp(0.0, 100.0) / 100.0;
    let ring = r + 12.0;
    let (mut minor, mut major) = (String::new(), String::new());
    for tick in 0..=50 {
        let value = f64::from(tick) * 2.0;
        if tick % 5 == 0 {
            major += &ray(cx, cy, ring + 4.0, ring + 14.0, angle(value));
        } else {
            minor += &ray(cx, cy, ring + 4.0, ring + 9.0, angle(value));
        }
    }
    let to = |from: f64, to: f64, r: f64| arc(cx, cy, r, angle(from), angle(to));
    let limit = limit.unwrap_or(100.0).min(100.0);
    let mut out = line(&minor, SOFT, 1.0, r#"opacity=".7""#) + &line(&major, INK, 1.6, "");
    out += &line(&to(0.0, 100.0, ring), SOFT, 1.2, r#"opacity=".6""#);
    if limit < 100.0 {
        out += &line(&to(limit, 100.0, ring), WARN, 2.0, "");
    }
    out += &line(&to(0.0, percent.min(limit), ring - 1.0), NOW, 4.0, "");
    if percent > limit {
        out += &hatch_line(&to(limit, percent, ring - 1.0), 5.0);
    }
    if let Some(before) = before {
        let tick = ray(cx, cy, ring + 3.0, ring + 17.0, angle(before));
        out += &line(&tick, INK, 3.0, r#"opacity=".45""#);
    }
    let at = angle(percent);
    let corners = [(1.0, 0.0), (21.0, -4.6), (21.0, 4.6)]
        .map(|(away, turn)| polar(cx, cy, ring + away, at + turn))
        .map(|(x, y)| format!("{} {}", f2(x), f2(y)));
    let hand = format!("M{}z", corners.join("L"));
    let edge = format!(r#"stroke="{NIGHT}" stroke-width="2" stroke-linejoin="round""#);
    out += &area(&hand, NOW, &edge);
    for value in [0.0, 50.0, 100.0] {
        let top = value == 50.0;
        let (x, y) = polar(cx, cy, ring + if top { 22.0 } else { 27.0 }, angle(value));
        let how = Type {
            size: 12.0,
            colour: SOFT,
            ..Type::default()
        };
        out += &text(x, y + if top { 0.0 } else { 4.0 }, &f2(value), how);
    }
    out
}

/// A button over each part, which opens its row of the list; the one that is
/// all the rest opens the list.
fn controls(figure: &Figure, place: Place, words: &Words) -> String {
    let Figure::Load { percent, parts, .. } = figure else {
        return String::new();
    };
    let stopped = |part: &Part| State::of(part.state) == Some(State::Stopped);
    if percent.is_none() && parts.iter().any(stopped) {
        return String::new();
    }
    let (cx, cy, r) = place.whole;
    let mut out = String::new();
    for (nth, (at, x, y, own)) in places(parts, r).iter().enumerate() {
        let part = &parts[*at];
        let state = match State::of(part.state) {
            Some(State::Attention) => Some(words.t("figure.part_attention")),
            Some(State::Stopped) => Some(words.t("figure.part_stopped")),
            Some(State::NoReading) => Some(words.t("figure.part_unread")),
            _ => None,
        };
        let said: Vec<&str> = [Some(&*part.name), part.value.as_deref(), state]
            .into_iter()
            .flatten()
            .collect();
        let open = match part.target {
            Some(_) => format!("part:{at}"),
            None => "list".to_string(),
        };
        out += &format!(
            r#"<circle role="button" tabindex="{}" aria-label="{}" data-open="{open}" cx="{}" cy="{}" r="{}"/>"#,
            if nth == 0 { 0 } else { -1 },
            esc(said.join(", ")),
            f2(cx + x),
            f2(cy + y),
            f2(own.max(TOUCH)),
        );
    }
    out
}

#[cfg(test)]
mod tests;
