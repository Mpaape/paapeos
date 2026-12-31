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
/// The radius of the middle, of that of the whole.
const HUB: f64 = 0.24;
/// The size of a name, and the width of one of its characters.
const NAME: f64 = 15.0;
const CHAR: f64 = NAME * 0.62;
/// The most characters of a name with room on both sides.
const LONG: usize = 26;
/// The least characters that stay of the end of a name whose beginning is
/// cut, which others have too.
const TAIL: usize = 6;
/// How far from the middle what a thing opens grows from.
const ORIGIN: f64 = 95.0;
const SIGNS: [Measure; 3] = [Measure::Processor, Measure::Memory, Measure::Disk];

/// Where the drawing stands, and how much of it is written.
pub(super) struct Turn {
    pub(super) cx: f64,
    pub(super) cy: f64,
    pub(super) r: f64,
    /// The most characters of a name.
    pub(super) name: usize,
    /// Whether the names keep within the box on every side, and the signs of
    /// the measures stand over the first thing.
    pub(super) alone: bool,
    /// The width of the box: how far to the right a name may go.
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

impl Turn {
    /// The things that are named, by their place among `things`, and the
    /// characters each has room for: from where its name begins to the edge.
    fn named(&self, things: &[Gauged]) -> Vec<(usize, usize)> {
        let count = things.len();
        let some =
            |(_, thing): &(usize, &Gauged)| Turn::few(count) || State::of(thing.state).is_some();
        let room = |(at, thing): (usize, &Gauged)| {
            let (from, to) = Turn::span(at, count);
            let middle = f64::midpoint(from, to);
            let (x, _) = polar(self.cx, self.cy, self.away(at, thing, count), middle);
            let units = match side(middle) {
                Anchor::Start => self.wide - 6.0 - x,
                // Beside another figure only that one is in the way.
                _ if !self.alone => return (at, self.name),
                Anchor::End => x - 6.0,
                Anchor::Middle => 2.0 * (x - 6.0).min(self.wide - 6.0 - x),
            };
            (at, ((units / CHAR).max(3.0) as usize).min(self.name))
        };
        things.iter().enumerate().filter(some).map(room).collect()
    }

    /// How far from the middle the name of `thing` begins: beyond the signs
    /// of the measures, and beyond what breaks the rim there.
    fn away(&self, at: usize, thing: &Gauged, count: usize) -> f64 {
        let few = Turn::few(count);
        let signs = at == 0 && few && self.alone;
        let known = thing.values.iter().flatten().map(far);
        let most = match State::of(thing.state) {
            Some(State::Stopped | State::NoReading) => 0.0,
            _ => known.fold(0.0, f64::max),
        };
        let long = self.reach(most);
        let beyond = if long > self.r {
            long + 4.0 - self.r
        } else {
            0.0
        };
        self.r + if signs { 30.0 } else { 16.0 } + beyond
    }

    /// How long a blade of `share` of its limit is.
    fn reach(&self, share: f64) -> f64 {
        let hub = self.r * HUB;
        hub + (self.r - hub) * share.clamp(0.02, FAR)
    }
}

/// On which side of its place a name at `angle` stands.
fn side(angle: f64) -> Anchor {
    match angle.to_radians().sin() {
        sin if sin > 0.35 => Anchor::Start,
        sin if sin < -0.35 => Anchor::End,
        _ => Anchor::Middle,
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
    let mut turn = Turn {
        cx,
        cy,
        r,
        name: LONG,
        alone: true,
        wide: f64::from(frame.size().0),
        chosen: None,
    };
    // As large as the names at its sides leave it: they are outside the rim,
    // whole where the least it may be has the room.
    let whole = |turn: &Turn| {
        let named = turn.named(things);
        named
            .iter()
            .all(|(at, room)| things[*at].name.chars().count().min(LONG) <= *room)
    };
    while !whole(&turn) && turn.r > r * 0.76 {
        // By fives: the numbers of its paths stay short.
        turn.r -= 5.0;
    }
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
    let (count, hub) = (things.len(), r * HUB);
    let few = Turn::few(count);
    let mut out = halo(cx, cy, r, 0.8);
    out += &dark(ids, (cx, cy, r), if count == 0 { 0.2 } else { 0.1 });
    if count == 0 {
        let ring = format!(r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6""#);
        return out + &area(&circle(cx, cy, r), "none", &ring);
    }
    let (mut blades, mut past) = (String::new(), String::new());
    let (mut top, mut names) = (String::new(), String::new());
    let named = turn.named(things);
    // Those without a name are there all the same: one that begins as they
    // do is told from them too.
    let silent = |at: &usize| !named.iter().any(|(named, _)| named == at);
    let others: Vec<&str> = (0..count)
        .filter(silent)
        .map(|at| things[at].name.as_str())
        .collect();
    let short = labels_among(
        &named
            .iter()
            .map(|(at, room)| (things[*at].name.as_str(), *room))
            .collect::<Vec<_>>(),
        &others,
    );
    let mut short = named.iter().map(|(at, _)| *at).zip(short).peekable();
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
                let long = turn.reach(far(value));
                blades += &sector(cx, cy, hub, long.min(r - 1.0), start, end);
                if long > r {
                    past += &hatch(&sector(cx, cy, r + 2.5, long + 4.0, start, end));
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
        if let Some((_, short)) = short.next_if(|(named, _)| *named == at) {
            let place = polar(cx, cy, turn.away(at, thing, count), middle);
            names += &name(&short, turn, place, middle, state);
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

/// The name of a thing, level, outside the rim at `angle`, within the box.
fn name(short: &str, turn: &Turn, (x, y): (f64, f64), angle: f64, state: Option<State>) -> String {
    let wide = short.chars().count() as f64 * CHAR;
    let anchor = side(angle);
    let x = match anchor {
        Anchor::Start => x.min(turn.wide - 6.0 - wide),
        _ if !turn.alone => x,
        Anchor::End => x.max(wide + 6.0),
        Anchor::Middle => x.clamp(wide / 2.0 + 6.0, turn.wide - 6.0 - wide / 2.0),
    };
    let level = match angle.to_radians().cos() {
        cos if cos > 0.5 => -2.0,
        cos if cos < -0.5 => 13.0,
        _ => 5.0,
    };
    let how = Type {
        size: NAME,
        anchor,
        colour: if state == Some(State::Attention) {
            WARN
        } else {
            INK
        },
        name: true,
        ..Type::default()
    };
    text(x, y + level, short, how)
}

/// Each name in at most as many characters as it has room for. Where names of
/// one beginning do not fit, the beginning is what is cut, at the same place
/// in all of them, since what tells them apart is their end; one alone is cut
/// at its end. No two that differ are written the same.
pub(super) fn labels(names: &[(&str, usize)]) -> Vec<String> {
    labels_among(names, &[])
}

/// The same among `others`, which are there and are not written: a name that
/// begins as one of them does keeps its end as well.
pub(super) fn labels_among(names: &[(&str, usize)], others: &[&str]) -> Vec<String> {
    let long = |(name, room): &(&str, usize)| name.chars().count() > *room;
    // The characters two names have in common, from the first.
    let common = |a: &str, b: &str| a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let mut out: Vec<String> = names.iter().map(|(name, _)| (*name).to_string()).collect();
    for (at, one) in names.iter().enumerate().filter(|(_, one)| long(one)) {
        let (name, room) = *one;
        let family = names
            .iter()
            .filter(|other| long(other))
            .map(|other| other.0)
            .chain(others.iter().copied())
            .filter(|other| *other != name && common(name, other) >= 2)
            .map(|other| (common(name, other), other));
        let family: Vec<_> = family.collect();
        out[at] = match family.iter().map(|(common, _)| *common).min() {
            None => cut(name, room),
            Some(shared) => {
                let least = family
                    .iter()
                    .map(|(_, other)| other.chars().count())
                    .chain([name.chars().count()])
                    .min()
                    .unwrap_or_default();
                let count = name.chars().count();
                let from = shared.min(least.saturating_sub(TAIL));
                let from = from.max((count + 1).saturating_sub(room)).max(1);
                format!("\u{2026}{}", name.chars().skip(from).collect::<String>())
            }
        };
    }
    // Names that differ only where they were cut: by their place in the list.
    for at in 0..out.len() {
        let same = |other: usize| out[other] == out[at] && names[other].0 != names[at].0;
        if (0..out.len()).any(|other| other != at && same(other)) {
            out[at] = format!(
                "{} {}",
                at + 1,
                cut(&out[at], names[at].1.saturating_sub(2).max(2))
            );
        }
    }
    out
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
