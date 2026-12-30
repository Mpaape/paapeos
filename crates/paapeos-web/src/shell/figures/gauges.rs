//! Things against their limits (ADR 88): a sector a thing, a blade a measure.
//! A blade is as long as its value of its limit, the rim is the limit, and
//! what passes it breaks the rim.

use super::mark::{glyph, hatch, mark, Measure, State};
use super::svg::{
    arc, area, circle, dark, document, esc, f2, halo, line, lit, polar, sector, text, Anchor, Ids,
    Type, INK, NIGHT, NOW, RIM, SOFT, WARN,
};
use super::{Frame, Words};
use paapeos_core::presentation::figure::{Gauged, Reading};
use paapeos_core::presentation::ui::Target;

/// Past this many things each has one blade, of its worst measure, and only
/// the exceptions are named.
const SEVERAL: usize = 8;
/// How far past the rim a blade may go.
const FAR: f64 = 1.22;
/// How far from the middle what a thing opens grows from.
const ORIGIN: f64 = 95.0;
/// The size of a name, and how much of it a letter takes at most.
const SIZE: f64 = 15.0;
const LETTER: f64 = SIZE * 0.62;
/// What is left between a name and the edge of the box.
const EDGE: f64 = 6.0;
/// The least angle between a name and the next thing.
const WITHIN: f64 = 6.0;
const SIGNS: [Measure; 3] = [Measure::Processor, Measure::Memory, Measure::Disk];

/// Where the drawing stands, and how much of it is written.
pub(super) struct Turn {
    pub(super) cx: f64,
    pub(super) cy: f64,
    pub(super) r: f64,
    /// The most characters of a name.
    pub(super) name: usize,
    /// Whether the signs of the measures stand over the first thing.
    pub(super) alone: bool,
    /// How far to the right a name may go.
    pub(super) wide: f64,
    /// The one that is open.
    pub(super) chosen: Option<usize>,
}

impl Turn {
    fn few(count: usize) -> bool {
        count <= SEVERAL
    }

    /// The angle between two things.
    fn gap(count: usize) -> f64 {
        match count {
            1 => 0.0,
            _ if Turn::few(count) => 7.0,
            _ => 1.2,
        }
    }

    /// The angles of the thing at `at` of `count`, its gap left out: the first
    /// of a few has its middle at the top, of many its start.
    fn span(at: usize, count: usize) -> (f64, f64) {
        let whole = 360.0 / count.max(1) as f64;
        let gap = Turn::gap(count);
        let half = if Turn::few(count) { whole / 2.0 } else { 0.0 };
        let from = at as f64 * whole - half + gap / 2.0;
        (from, from + whole - gap)
    }
}

/// `value` of its limit.
fn far(value: &Reading) -> f64 {
    value.percent / value.limit.filter(|limit| *limit > 0.0).unwrap_or(100.0)
}

/// Where the worst of the measures of `thing` stands among them.
fn worst(thing: &Gauged) -> Option<(usize, &Reading)> {
    let known = thing.values.iter().enumerate();
    known
        .filter_map(|(at, value)| Some((at, value.as_ref()?)))
        .max_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))
}

pub(super) fn paint(measures: &[String], things: &[Gauged], frame: Frame, words: &Words) -> String {
    let (cx, cy, r) = frame.place();
    if frame == Frame::Mini {
        return document(frame, &small(things, (cx, cy)), "");
    }
    let turn = Turn {
        cx,
        cy,
        r,
        name: 11,
        alone: true,
        wide: f64::from(frame.size().0),
        chosen: None,
    };
    let drawing = turbine(&mut Ids::default(), measures.len(), things, &turn);
    document(frame, &drawing, &controls(measures, things, &turn, words))
}

/// The one of an icon: a blade a thing, no word and no clip.
fn small(things: &[Gauged], (cx, cy): (f64, f64)) -> String {
    let count = things.len();
    let mut blades = String::new();
    for (at, thing) in things.iter().enumerate() {
        let (from, to) = Turn::span(at, count);
        let stopped = State::of(thing.state) == Some(State::Stopped);
        if let Some((_, value)) = worst(thing).filter(|_| !stopped) {
            let to_rim = 4.0 + 12.0 * far(value).clamp(0.0, 1.0);
            blades += &sector(cx, cy, 4.0, to_rim, from, to);
        }
    }
    let ground = area(&circle(cx, cy, 16.0), "#ff3d63", r#"opacity=".25""#);
    ground + &area(&blades, "#ff3d63", r#"fill-rule="evenodd""#)
}

/// The drawing. The same things give the same elements in the same order.
pub(super) fn turbine(ids: &mut Ids, measures: usize, things: &[Gauged], turn: &Turn) -> String {
    let Turn { cx, cy, r, .. } = *turn;
    let (count, hub) = (things.len(), r * 0.24);
    let few = Turn::few(count);
    let mut out = halo(cx, cy, r, 0.8);
    out += &dark(ids, (cx, cy, r), if count == 0 { 0.2 } else { 0.1 });
    if count == 0 {
        let ring = format!(r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6""#);
        return out + &area(&circle(cx, cy, r), "none", &ring);
    }
    let (mut blades, mut past) = (String::new(), String::new());
    let (mut top, mut names) = (String::new(), String::new());
    let mut rim = String::new();
    if few && turn.alone && measures == SIGNS.len() {
        let (from, to) = Turn::span(0, count);
        let (wide, step) = blade(from, to, measures);
        for (at, sign) in SIGNS.into_iter().enumerate() {
            let (x, y) = polar(cx, cy, r + 13.0, from + at as f64 * step + wide / 2.0);
            names += &glyph(sign, x, y, 8.0, SOFT);
        }
    }
    for (at, thing) in things.iter().enumerate() {
        let (from, to) = Turn::span(at, count);
        let (middle, gap) = ((from + to) / 2.0, Turn::gap(count) / 2.0);
        let state = State::of(thing.state);
        // How far past the rim it goes, for its name to stand beyond it.
        let mut beyond = 0.0;
        if state == Some(State::Stopped) {
            let more = (gap - 0.4).max(0.0);
            let night = sector(cx, cy, hub, r + 2.0, from - more, to + more);
            out += &area(&night, NIGHT, "");
        } else if state == Some(State::NoReading) {
            out += &hollow((cx, cy), (hub, r), (from, to));
        } else {
            let one = [worst(thing).map(|(_, value)| *value)];
            let values = if few { &thing.values[..] } else { &one[..] };
            let (wide, step) = blade(from, to, values.len());
            for (at, value) in values.iter().enumerate() {
                let start = from + at as f64 * step;
                let end = start + wide;
                let Some(value) = value else {
                    out += &hollow((cx, cy), (hub, r), (start, end));
                    continue;
                };
                let long = hub + (r - hub) * far(value).clamp(0.02, FAR);
                blades += &sector(cx, cy, hub, long.min(r - 1.0), start, end);
                if long > r {
                    past += &hatch(&sector(cx, cy, r + 2.5, long + 4.0, start, end));
                    beyond = f64::max(beyond, long + 4.0 - r);
                }
            }
        }
        if state != Some(State::Stopped) {
            rim += &arc(cx, cy, r + 0.5, from, to.min(from + 359.9));
        }
        let size = if few { 10.0 } else { 8.0 };
        match state {
            Some(State::Attention) => {
                let at = worst(thing).map_or(0, |(at, _)| at);
                let (wide, step) = blade(from, to, if few { measures.max(1) } else { 1 });
                let middle = from + if few { at as f64 * step } else { 0.0 } + wide / 2.0;
                let (x, y) = polar(cx, cy, r * 0.8, middle);
                top += &mark(x, y, State::Attention, size);
            }
            Some(State::Stopped) => {
                let (x, y) = polar(cx, cy, r * 0.66, middle);
                let size = if few { size * 1.25 } else { size };
                top += &mark(x, y, State::Stopped, size);
            }
            _ => {}
        }
        if few || state.is_some() {
            let signs = at == 0 && few && turn.alone;
            let away = r + if signs { 30.0 } else { 16.0 } + beyond;
            names += &name(things, at, turn, away, (from, to));
        }
        if turn.chosen == Some(at) {
            let more = (gap - 1.0).max(0.0);
            let edge = sector(cx, cy, hub - 5.0, r + 5.0, from - more, to + more);
            top += &line(&edge, NOW, 2.5, r#"stroke-linejoin="round""#);
        }
    }
    out += &lit(ids, (cx, cy, r), Some(&blades), 1.0);
    let circles: String = [0.25, 0.5, 0.75]
        .map(|share| circle(cx, cy, hub + (r - hub) * share))
        .concat();
    out += &line(&circles, NIGHT, 1.2, r#"stroke-opacity=".5""#);
    out += &line(&rim, RIM, 2.0, "");
    let edge = format!(r#"stroke="{RIM}" stroke-opacity=".5" stroke-width="1.2""#);
    out += &area(&circle(cx, cy, hub - 6.0), NIGHT, &edge);
    out + &past + &top + &names
}

/// The width of each of `count` blades between two angles, and from the start
/// of one to the start of the next.
fn blade(from: f64, to: f64, count: usize) -> (f64, f64) {
    let gap = 1.6;
    let count = count.max(1) as f64;
    let wide = (to - from - gap * (count - 1.0)) / count;
    (wide, wide + gap)
}

/// A part of the ring that has no reading.
fn hollow((cx, cy): (f64, f64), (hub, r): (f64, f64), (from, to): (f64, f64)) -> String {
    let inset = ((to - from) / 4.0).min(1.5);
    let ground = sector(cx, cy, hub, r + 1.0, from, to);
    let edge = sector(cx, cy, hub + 3.0, r - 3.0, from + inset, to - inset);
    area(&ground, NIGHT, "") + &line(&edge, SOFT, 1.5, r#"stroke-dasharray="6 6""#)
}

/// How many letters of a name find room at `angle`, `away` from the middle:
/// between there and the edge of the box, on the side it is written to.
fn room(turn: &Turn, away: f64, angle: f64) -> usize {
    let x = turn.cx + away * angle.to_radians().sin();
    let wide = match side(angle) {
        Anchor::Start => turn.wide - EDGE - x,
        Anchor::End => x - EDGE,
        Anchor::Middle => turn.wide - 2.0 * EDGE,
    };
    (wide / LETTER).max(0.0) as usize
}

/// To which side a name at `angle` is written.
fn side(angle: f64) -> Anchor {
    match angle.to_radians().sin() {
        sin if sin > 0.35 => Anchor::Start,
        sin if sin < -0.35 => Anchor::End,
        _ => Anchor::Middle,
    }
}

/// The angle of a name of `long` letters beside what is its own from `from`
/// to `to`: the middle of it, or as near as there is room for the whole name
/// outside the rim; without any, where there is most.
fn stands(turn: &Turn, away: f64, (from, to): (f64, f64), long: usize) -> f64 {
    let middle = (from + to) / 2.0;
    let far = ((to - from) / 2.0 - WITHIN).max(0.0) as u32;
    // Upwards first: from the middle of the right side that is back.
    let up = if middle.to_radians().sin() < 0.0 {
        1.0
    } else {
        -1.0
    };
    let mut best = (room(turn, away, middle), middle);
    for step in 0..=far {
        for way in [up, -up] {
            let angle = middle + way * f64::from(step);
            let room = room(turn, away, angle);
            if room >= long {
                return angle;
            }
            if room > best.0 {
                best = (room, angle);
            }
        }
    }
    best.1
}

/// The name of the thing at `at`, level, outside the rim and `away` from the
/// middle, within the box and never over the drawing.
fn name(things: &[Gauged], at: usize, turn: &Turn, away: f64, own: (f64, f64)) -> String {
    let thing = &things[at];
    let long = thing.name.chars().count().min(turn.name);
    let angle = stands(turn, away, own, long);
    let mut most = room(turn, away, angle);
    if !Turn::few(things.len()) {
        // Of many there is no more place than its blade: it goes over the
        // rim, as far as the marks.
        most = most.max(room(turn, turn.r * MARKS, angle));
    }
    let most = most.clamp(LEAST, turn.name);
    let others = things.iter().map(|other| other.name.as_str());
    let written = told_apart(&thing.name, others, most);
    let wide = written.chars().count() as f64 * LETTER;
    let (x, y) = polar(turn.cx, turn.cy, away, angle);
    let anchor = side(angle);
    let x = match anchor {
        Anchor::End => x.max(wide + EDGE),
        Anchor::Start => x.min(turn.wide - EDGE - wide),
        Anchor::Middle => x.clamp(wide / 2.0 + EDGE, turn.wide - EDGE - wide / 2.0),
    };
    let level = match angle.to_radians().cos() {
        cos if cos > 0.5 => -2.0,
        cos if cos < -0.5 => 13.0,
        _ => 5.0,
    };
    let how = Type {
        size: SIZE,
        anchor,
        colour: if State::of(thing.state) == Some(State::Attention) {
            WARN
        } else {
            INK
        },
        name: true,
        ..Type::default()
    };
    text(x, y + level, &written, how)
}

/// The fewest letters a name is cut to.
const LEAST: usize = 3;
/// How far from the middle, of the radius, no mark reaches.
const MARKS: f64 = 0.9;

/// `name` in at most `most` characters: its beginning, or, when another of
/// `names` begins the same, what is its own with as much of the beginning as
/// there is room for, so that no two of them read alike.
fn told_apart<'a>(name: &str, names: impl Iterator<Item = &'a str>, most: usize) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= most {
        return name.to_string();
    }
    let alike = |other: &str| {
        let both = letters.iter().zip(other.chars());
        both.take_while(|(one, other)| **one == *other).count()
    };
    let alike = names.filter(|other| *other != name).map(alike).max();
    // The first letter that no other has there.
    let own = alike.unwrap_or(0).min(letters.len() - 1);
    if own + 1 < most {
        return cut(name, most);
    }
    // From the word it is in, else from its number, else from it.
    let word = letters[..=own].iter().rposition(|c| !c.is_alphanumeric());
    let digits = letters[..own].iter().rev();
    let number = own - digits.take_while(|c| c.is_ascii_digit()).count();
    for from in [word.unwrap_or(0), number, own] {
        let end = letters.len() - from;
        if end + 2 <= most {
            let begins: String = letters[..most - 1 - end].iter().collect();
            let begins = begins.trim_end_matches(|c: char| !c.is_alphanumeric());
            let end: String = letters[from..].iter().collect();
            return format!("{begins}\u{2026}{end}");
        }
    }
    let end: String = letters[own..].iter().collect();
    format!("\u{2026}{}", cut(&end, most - 1))
}

/// `name` in at most `most` characters, the last an ellipsis when it was cut.
pub(super) fn cut(name: &str, most: usize) -> String {
    if name.chars().count() <= most {
        return name.to_string();
    }
    let kept: String = name.chars().take(most - 1).collect();
    format!("{}\u{2026}", kept.trim_end())
}

/// A button over each sector, by the thing's name and what it measures.
pub(super) fn controls(
    measures: &[String],
    things: &[Gauged],
    turn: &Turn,
    words: &Words,
) -> String {
    let Turn { cx, cy, r, .. } = *turn;
    let count = things.len();
    let few = Turn::few(count);
    let first = turn.chosen.unwrap_or(0);
    let mut out = String::new();
    for (at, thing) in things.iter().enumerate() {
        let Some(Target::Machine { machine, .. }) = &thing.target else {
            continue;
        };
        let (from, to) = Turn::span(at, count);
        let half = Turn::gap(count) / 2.0;
        let place = sector(cx, cy, r * 0.12, r * 1.3, from - half, to + half);
        let (x, y) = polar(cx, cy, ORIGIN * r / 140.0, (from + to) / 2.0);
        let stop = if at == first { 0 } else { -1 };
        let open = if turn.chosen == Some(at) {
            r#" aria-current="true""#
        } else {
            ""
        };
        out += &format!(
            r#"<path role="button" tabindex="{stop}"{open} aria-label="{}" data-open="machine:{}" data-ox="{}" data-oy="{}" d="{place}"/>"#,
            esc(said(measures, thing, few, words)),
            esc(machine),
            f2(x.round()),
            f2(y.round()),
        );
    }
    out
}

/// `gama: processor 57%, memory 94%, disk 63%, over the limit`; of many, only
/// the worst measure.
fn said(measures: &[String], thing: &Gauged, few: bool, words: &Words) -> String {
    let state = match State::of(thing.state) {
        Some(State::Stopped) => {
            return format!("{}: {}", thing.name, words.t("figure.part_silent"))
        }
        Some(State::NoReading) => {
            return format!("{}: {}", thing.name, words.t("figure.part_unread"))
        }
        Some(State::Attention) => Some(words.t("figure.part_over").to_string()),
        _ => None,
    };
    let only = worst(thing).map(|(at, _)| at).filter(|_| !few);
    let read = measures.iter().zip(&thing.values).enumerate();
    let read = read.filter(|(at, _)| only.is_none_or(|only| only == *at));
    let parts: Vec<String> = read
        .map(|(_, (measure, value))| {
            let measure = measure.to_lowercase();
            match value {
                Some(value) => format!("{measure} {:.0}%", value.percent),
                None => format!("{measure} {}", words.t("figure.part_unread")),
            }
        })
        .chain(state)
        .collect();
    format!("{}: {}", thing.name, parts.join(", "))
}

#[cfg(test)]
pub(in super::super) mod tests;
