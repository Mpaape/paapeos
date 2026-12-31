//! Where each thing of the network is joined, and what runs on it (ADR 92):
//! [`Figure::Map`](paapeos_core::presentation::figure::Figure::Map). On a
//! computer it goes from left to right, the machines in the last column with
//! what runs on them; on a telephone it is a tree, one thing a line.

use super::gauges::cut;
use super::mark::{mark, State};
use super::svg::{area, circle, esc, f2, line, sized, text, Anchor, Type, INK, NIGHT, NOW, SOFT};
use super::{Frame, Words};
use paapeos_core::model::Health;
use paapeos_core::presentation::figure::{Join, Run, Spot, What};
use paapeos_core::presentation::ui::Target;

/// The ground of a card, over the picture behind the figure.
const CARD: &str = "#141a30";
/// How wide a letter is, of the size of its text.
const LETTER: f64 = 0.58;
/// The height of the words under the drawing.
const LEGEND: f64 = 34.0;

/// The card of one thing.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Place {
    fn middle(&self) -> f64 {
        self.y + self.h / 2.0
    }
}

/// The things as a tree: what hangs from each, and how deep it stands.
struct Tree {
    below: Vec<Vec<usize>>,
    depth: Vec<usize>,
    /// Each after what it hangs from, and all of one branch together.
    order: Vec<usize>,
}

impl Tree {
    fn of(spots: &[Spot]) -> Tree {
        let at = |id: &String| spots.iter().position(|spot| spot.id == *id);
        let mut tree = Tree {
            below: vec![Vec::new(); spots.len()],
            depth: vec![0; spots.len()],
            order: Vec::new(),
        };
        let mut roots = Vec::new();
        for (i, spot) in spots.iter().enumerate() {
            // What it hangs from stands before it: the figure is clean.
            match spot.to.as_ref().and_then(at).filter(|to| *to < i) {
                Some(to) => {
                    tree.depth[i] = tree.depth[to] + 1;
                    tree.below[to].push(i);
                }
                None => roots.push(i),
            }
        }
        let mut left: Vec<usize> = roots.into_iter().rev().collect();
        while let Some(i) = left.pop() {
            tree.order.push(i);
            left.extend(tree.below[i].iter().rev());
        }
        tree
    }

    /// Whether it stands among what joins the others.
    fn joins(&self, i: usize, spots: &[Spot]) -> bool {
        !self.below[i].is_empty()
            || !matches!(
                spots[i].what,
                What::Machine
                    | What::Storage
                    | What::Printer
                    | What::Media
                    | What::Console
                    | What::Phone
                    | What::Devices
                    | What::Unknown
            )
    }
}

pub(super) fn paint(spots: &[Spot], frame: Frame, words: &Words) -> String {
    let (width, least) = frame.size();
    draw(
        spots,
        frame,
        (f64::from(width), f64::from(least)),
        false,
        words,
    )
}

/// The wide one for a box of `room`, in the units of the screen it is shown
/// on: all of it in sight while a line can still be read, the machines in two
/// columns before that, and only then taller than its box.
pub(super) fn paint_in(spots: &[Spot], room: (u32, u32), words: &Words) -> String {
    let room = (f64::from(room.0), f64::from(room.1));
    draw(spots, Frame::Wide, room, true, words)
}

fn draw(spots: &[Spot], frame: Frame, room: (f64, f64), fit: bool, words: &Words) -> String {
    let (width, least) = room;
    let tree = Tree::of(spots);
    let (mut places, tall, mut round) = if frame == Frame::Wide {
        across(spots, &tree, width, fit.then_some(least - LEGEND - 4.0))
    } else {
        let (places, tall) = down(spots, &tree, width);
        (places, tall, vec![None; spots.len()])
    };
    // What takes less than the box stands in the middle of it.
    let height = (tall + LEGEND).max(least);
    let free = (height - LEGEND - tall) / 2.0;
    for place in &mut places {
        place.y += free;
    }
    for (_, y) in round.iter_mut().flatten() {
        *y += free;
    }
    let (mut lines, mut cards, mut controls) = (String::new(), String::new(), String::new());
    for (i, spot) in spots.iter().enumerate() {
        let to = spot.to.as_ref();
        let to = to.and_then(|to| spots.iter().position(|one| one.id == *to));
        if let Some(to) = to {
            lines += &joined(spot, places[to], places[i], frame, round[i]);
        }
        let small = frame == Frame::Wide && tree.joins(i, spots);
        let told = to.map(|to| spots[to].name.as_str());
        let (card, over) = match (frame, small) {
            (Frame::Wide, true) => (knot(spot, places[i]), String::new()),
            (Frame::Wide, false) => leaf(spot, places[i], words),
            _ => (row(spot, places[i]), String::new()),
        };
        cards += &card;
        controls += &control((i, spot), places[i], told, words);
        controls += &over;
    }
    let legend = legend(spots, (width, height - 12.0), words);
    sized((width, height), &(lines + &cards + &legend), &controls)
}

/// How the last column is laid out.
#[derive(Clone, Copy)]
struct Grid {
    /// The height a line takes.
    step: f64,
    /// Two columns rather than one.
    two: bool,
}

impl Grid {
    /// The tallest line, and the shortest one that is still read.
    const MOST: f64 = 80.0;
    const LEAST: f64 = 44.0;

    /// For `lines` things: as tall as can be when nobody tells the room; in
    /// `room`, each its share of it, and two columns once that share is too
    /// little.
    fn of(lines: usize, room: Option<f64>) -> Grid {
        let Some(room) = room else {
            return Grid {
                step: Self::MOST,
                two: false,
            };
        };
        let share = |lines: usize| room / as_f64(lines.max(1));
        if share(lines) >= Self::LEAST {
            return Grid {
                step: share(lines).min(Self::MOST),
                two: false,
            };
        }
        // Over the first line of two columns a line goes round.
        let rows = as_f64(lines.div_ceil(2));
        Grid {
            step: ((room - 8.0) / rows).clamp(Self::LEAST, Self::MOST),
            two: true,
        }
    }

    /// The space between two cards, one over the other.
    fn gap(self) -> f64 {
        if self.step < 64.0 {
            8.0
        } else {
            12.0
        }
    }
}

/// The way of a line round the first column to a card of the second: where
/// it turns before that column, and how high it passes between two lines.
type Round = Option<(f64, f64)>;

/// From left to right: what joins the others by how deep it stands, and the
/// rest in the last column, a line each; in two columns when `room`, the
/// height there is for them, is too little for one.
fn across(
    spots: &[Spot],
    tree: &Tree,
    width: f64,
    room: Option<f64>,
) -> (Vec<Place>, f64, Vec<Round>) {
    const GAP: f64 = 26.0;
    let joins: Vec<bool> = (0..spots.len()).map(|i| tree.joins(i, spots)).collect();
    let levels = (0..spots.len()).filter(|i| joins[*i]);
    let levels = levels.map(|i| tree.depth[i] + 1).max().unwrap_or(0);
    let count = as_f64(levels.max(1));
    let leaves = joins.iter().filter(|joins| !**joins).count();
    let grid = Grid::of(leaves, room);
    // Between the two columns, the room of what is written on a cable.
    let told = (0..spots.len()).any(|i| !joins[i] && spots[i].label.is_some());
    let between = if told { 66.0 } else { GAP };
    let leaf = match (grid.two, room) {
        (true, _) => {
            let trunk = count * (72.0 + GAP);
            ((width - GAP - between - trunk) / 2.0).clamp(200.0, 380.0)
        }
        (false, Some(_)) => (width * 0.44).clamp(340.0, 520.0),
        (false, None) => 372.0,
    };
    let columns = if grid.two { 2.0 * leaf + between } else { leaf };
    let spare = width - columns - 2.0 * GAP;
    let wide = ((spare - GAP * (count - 1.0)) / count).clamp(72.0, 132.0);
    let step = wide + GAP;
    let mut places = vec![
        Place {
            x: 0.0,
            y: 0.0,
            w: wide,
            h: 72.0,
        };
        spots.len()
    ];
    let mut round = vec![None; spots.len()];
    let column = width - columns - 2.0;
    // Over the first line of two columns, the room of a line that goes round.
    let mut line = if grid.two { 8.0 } else { 2.0 };
    let mut second = false;
    for &i in &tree.order {
        if !joins[i] {
            places[i] = Place {
                x: if second { width - leaf - 2.0 } else { column },
                y: line,
                w: leaf,
                h: grid.step - grid.gap(),
            };
            if second {
                round[i] = Some((column - 12.0, line - grid.gap() / 2.0));
            }
            if second || !grid.two {
                line += grid.step;
            }
            second = grid.two && !second;
        } else if tree.below[i].is_empty() {
            // It joins nothing yet: a line of its own.
            if second {
                line += grid.step;
                second = false;
            }
            places[i].y = line;
            line += Grid::MOST + 8.0;
        }
        places[i].x = if joins[i] {
            as_f64(tree.depth[i]) * step + 2.0
        } else {
            places[i].x
        };
    }
    if second {
        line += grid.step;
    }
    // From the last to the first: each in the middle of what hangs from it.
    for &i in tree.order.iter().rev() {
        let (Some(first), Some(last)) = (tree.below[i].first(), tree.below[i].last()) else {
            continue;
        };
        let middle = f64::midpoint(places[*first].middle(), places[*last].middle());
        places[i].y = middle - places[i].h / 2.0;
    }
    (places, line, round)
}

/// One under the other, each a little further in than what it hangs from.
fn down(spots: &[Spot], tree: &Tree, width: f64) -> (Vec<Place>, f64) {
    const STEP: f64 = 60.0;
    const EDGE: f64 = 24.0;
    let mut places = vec![
        Place {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: STEP - 8.0,
        };
        spots.len()
    ];
    for (line, &i) in tree.order.iter().enumerate() {
        let x = EDGE + 20.0 * as_f64(tree.depth[i].min(4));
        places[i].x = x;
        places[i].y = STEP * as_f64(line);
        places[i].w = width - EDGE - x;
    }
    (places, STEP * as_f64(tree.order.len()))
}

#[expect(clippy::cast_precision_loss, reason = "small counts")]
fn as_f64(count: usize) -> f64 {
    count as f64
}

/// The line from what a thing hangs from: whole for a cable, thinner for what
/// was measured, thin and pale for the air, in pieces when nobody told how it is joined or it does not answer.
fn joined(spot: &Spot, from: Place, to: Place, frame: Frame, via: Round) -> String {
    let path = if frame == Frame::Wide {
        let (x0, y0) = (from.x + from.w, from.middle());
        // To a card of the second column it passes between two lines of the
        // first, and comes down before its own.
        let (x1, y1) = via.unwrap_or((to.x, to.middle()));
        let half = f64::midpoint(x0, x1);
        let reach = format!(
            "M{} {}C{h} {} {h} {} {} {}",
            f2(x0),
            f2(y0),
            f2(y0),
            f2(y1),
            f2(x1),
            f2(y1),
            h = f2(half),
        );
        match via {
            Some(_) => format!(
                "{reach}H{}V{}H{}",
                f2(to.x - 13.0),
                f2(to.middle()),
                f2(to.x)
            ),
            None => reach,
        }
    } else {
        let x = from.x + 12.0;
        format!(
            "M{} {}V{}H{}",
            f2(x),
            f2(from.y + from.h),
            f2(to.middle()),
            f2(to.x)
        )
    };
    let round = r#"stroke-linecap="round""#;
    let stopped = spot.state == Some(Health::Down);
    let drawn = match spot.by {
        _ if stopped => line(&path, SOFT, 1.6, r#"stroke-dasharray="1.5 5" opacity=".8""#),
        Some(Join::Wireless) => line(&path, SOFT, 1.6, ""),
        // Whole, and without the flow of a cable that somebody told of.
        Some(Join::Measured) => line(&path, NOW, 1.8, round),
        Some(_) => {
            // What goes through it, once after each reading.
            let flows = r#"class="flui" stroke-linecap="round" stroke-dasharray="1 25""#;
            line(&path, NOW, 2.6, round) + &line(&path, INK, 3.0, flows)
        }
        None => line(&path, SOFT, 1.4, r#"stroke-dasharray="6 6" opacity=".7""#),
    };
    let Some(label) = spot.label.as_ref().filter(|_| frame == Frame::Wide) else {
        return drawn;
    };
    let how = Type {
        size: 12.0,
        anchor: Anchor::End,
        name: true,
        outlined: true,
        ..Type::default()
    };
    // Beside the line that comes down to a card of the second column.
    let before = if via.is_some() { 19.0 } else { 8.0 };
    drawn + &text(to.x - before, to.middle() - 7.0, &cut(label, 10), how)
}

/// The ground of a card: hollow for what has no reading, darker for what
/// has stopped.
fn ground(place: Place, state: Option<Health>) -> String {
    let (fill, edge) = match state {
        Some(Health::Unknown) => (0.42, r#"stroke-dasharray="4 4" stroke-opacity=".6""#),
        Some(Health::Down) => (0.92, r#"stroke-opacity=".22""#),
        _ => (0.8, r#"stroke-opacity=".3""#),
    };
    let ground = if state == Some(Health::Down) {
        NIGHT
    } else {
        CARD
    };
    format!(
        r#"<rect x="{}" y="{}" width="{}" height="{}" rx="14" fill="{ground}" fill-opacity="{fill}" stroke="{SOFT}" {edge}/>"#,
        f2(place.x),
        f2(place.y),
        f2(place.w),
        f2(place.h)
    )
}

/// The sign of what a thing is, 24 wide, its middle at (`x`, `y`).
fn sign(what: What, x: f64, y: f64) -> String {
    let path = match what {
        What::Outside => "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18M3 12h18M12 3c3 2.6 4 5.600 4 9s-1 6.400-4 9c-3-2.600-4-5.600-4-9s1-6.400 4-9",
        What::Router => "M4 13h16v6h-16zM8 16h.01M12 16h4M7 13l-2-8M17 13l2-8",
        What::Switch => "M3 8h18v8h-18zM7 12h.01M10.300 12h.01M13.700 12h.01M17 12h.01",
        What::Wireless => "M3.500 9.500a12 12 0 0 1 17 0M6.500 13a8 8 0 0 1 11 0M9.500 16.300a4 4 0 0 1 5 0M12 19.500h.01",
        What::Point => "M12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6M12 9v-5M9.400 13.500l-4.600 3.500M14.600 13.500l4.600 3.500",
        What::Printer => "M7 9v-6h10v6M7 18h-3v-9h16v9h-3M7 14h10v7h-10z",
        What::Media => "M3 5h18v12h-18zM8 21h8M12 17v4",
        What::Console => "M7 8h10a5 5 0 0 1 0 10c-2 0-2.500-2-5-2s-3 2-5 2a5 5 0 0 1 0-10M8 11.500v3M6.500 13h3M16 12h.01M17.500 14h.01",
        What::Phone => "M8 3h8v18h-8zM11 18h2",
        What::Network => "M12 4.500a2 2 0 1 0 0 4a2 2 0 0 0 0-4M5.500 15.500a2 2 0 1 0 0 4a2 2 0 0 0 0-4M18.500 15.500a2 2 0 1 0 0 4a2 2 0 0 0 0-4M11 8.300l-4.500 7.400M13 8.300l4.500 7.400M7.500 17.500h9",
        What::Storage => "M5 6c0-1.700 3.100-3 7-3s7 1.300 7 3s-3.100 3-7 3s-7-1.300-7-3zM5 6v12c0 1.700 3.100 3 7 3s7-1.300 7-3v-12M5 12c0 1.700 3.100 3 7 3s7-1.300 7-3",
        What::Devices => "M8 3h8v18h-8zM11 18h2",
        _ => "M4 4h16v6.500h-16zM4 13.500h16v6.500h-16zM7.500 7.300h.01M7.500 16.800h.01M11 7.300h5M11 16.800h5",
    };
    let colour = match what {
        What::Machine
        | What::Storage
        | What::Printer
        | What::Media
        | What::Console
        | What::Phone
        | What::Devices
        | What::Unknown => INK,
        _ => NOW,
    };
    format!(
        r#"<g transform="translate({} {})">{}</g>"#,
        f2(x - 12.0),
        f2(y - 12.0),
        line(
            path,
            colour,
            1.7,
            r#"stroke-linecap="round" stroke-linejoin="round""#
        )
    )
}

fn name(size: f64, anchor: Anchor) -> Type {
    Type {
        size,
        anchor,
        name: true,
        ..Type::default()
    }
}

fn note(size: f64, anchor: Anchor) -> Type {
    Type {
        size,
        anchor,
        colour: SOFT,
        ..Type::default()
    }
}

/// The most letters of `size` that fit in `width`.
fn fits(width: f64, size: f64) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a width within the box"
    )]
    let count = (width.max(0.0) / (size * LETTER)) as usize;
    count.max(3)
}

fn length(words: &str, size: f64) -> f64 {
    as_f64(words.chars().count()) * size * LETTER
}

/// What is said after a name: how many it stands for.
fn called(spot: &Spot) -> String {
    match spot.count {
        Some(count) => format!("{} \u{b7} {count}", spot.name),
        None => spot.name.clone(),
    }
}

/// `name` on two lines of at most `most` letters, when one does not hold it
/// and it has a second word.
fn two_lines(name: &str, most: usize) -> Option<(&str, &str)> {
    if name.chars().count() <= most {
        return None;
    }
    let breaks = name.match_indices(' ').rev();
    breaks
        .map(|(at, _)| (&name[..at], &name[at + 1..]))
        .find(|(first, _)| first.chars().count() <= most)
}

/// What joins the others: its sign, and its name under it.
fn knot(spot: &Spot, place: Place) -> String {
    let middle = place.x + place.w / 2.0;
    let mut out = ground(place, spot.state) + &sign(spot.what, middle, place.y + 23.0);
    let has = spot.address.is_some();
    let (called, most) = (called(spot), fits(place.w - 6.0, 13.5));
    let mut write = |low: f64, words: &str| {
        let words = cut(words, most);
        out += &text(middle, place.y + low, &words, name(13.5, Anchor::Middle));
    };
    match two_lines(&called, most).filter(|_| !has) {
        Some((first, second)) => {
            write(47.0, first);
            write(63.0, second);
        }
        None => write(if has { 48.0 } else { 54.0 }, &called),
    }
    if let Some(address) = &spot.address {
        let address = cut(address, fits(place.w - 8.0, 12.0));
        out += &text(middle, place.y + 64.0, &address, note(12.0, Anchor::Middle));
    }
    if let Some(state) = State::of(spot.state) {
        out += &mark(place.x + place.w - 6.0, place.y + 6.0, state, 7.0);
    }
    out
}

/// A machine with what runs on it, and the controls of those that open
/// something. On a short card all of it stands on one line.
fn leaf(spot: &Spot, place: Place, words: &Words) -> (String, String) {
    let Place { x, y, w, h } = place;
    let short = h < 60.0;
    let sign_at = if short { 24.0 } else { 28.0 };
    let from = x + sign_at + 26.0;
    let mut out = ground(place, spot.state) + &sign(spot.what, x + sign_at, place.middle());
    let address = spot.address.as_deref().unwrap_or_default();
    let taken = length(address, 12.0);
    let written = cut(&called(spot), fits(w - 100.0 - taken, 15.0));
    let level = if short || spot.runs.is_empty() {
        place.middle() + 5.0
    } else {
        y + 25.0
    };
    out += &text(from, level, &written, name(15.0, Anchor::Start));
    let mut end = from + length(&written, 15.5);
    if let Some(state) = State::of(spot.state) {
        out += &mark(end + 13.0, level - 5.0, state, 7.5);
        end += 26.0;
    }
    if !address.is_empty() {
        out += &text(x + w - 14.0, level, address, note(12.0, Anchor::End));
    }
    let row = if short {
        (end + 12.0, place.middle() - 10.5, x + w - 24.0 - taken)
    } else {
        (from, y + 36.0, x + w - 12.0)
    };
    let (chips, controls) = chips(spot, row, words);
    (out + &chips, controls)
}

/// What runs on a machine, each a word with its state, as many as fit.
fn chips(spot: &Spot, (from, y, to): (f64, f64, f64), words: &Words) -> (String, String) {
    const SIZE: f64 = 12.0;
    let (mut out, mut controls, mut x) = (String::new(), String::new(), from);
    for (at, run) in spot.runs.iter().enumerate() {
        let left = spot.runs.len() - at;
        let written = cut(&run.name, 18);
        let wide = length(&written, SIZE) + 26.0;
        let more = if left > 1 { 34.0 } else { 0.0 };
        if x + wide + more > to {
            // How many more there are, where that at least is read.
            if x + 34.0 <= to {
                let rest = format!("+{left}");
                out += &text(x + 4.0, y + 14.5, &rest, note(SIZE, Anchor::Start));
            }
            break;
        }
        out += &format!(
            r#"<rect x="{}" y="{}" width="{}" height="21" rx="10.5" fill="{SOFT}" fill-opacity="{}"/>"#,
            f2(x),
            f2(y),
            f2(wide),
            if run.state == Some(Health::Down) {
                ".07"
            } else {
                ".16"
            },
        );
        out += &match State::of(run.state) {
            Some(state) => mark(x + 11.0, y + 10.5, state, 4.6),
            None => area(&circle(x + 11.0, y + 10.5, 3.0), "#ff3d63", ""),
        };
        out += &text(x + 19.0, y + 14.5, &written, name(SIZE, Anchor::Start));
        if let Some(service) = &run.service {
            controls += &format!(
                r#"<rect role="button" tabindex="-1" aria-label="{}" data-open="service:{}" x="{}" y="{}" width="{}" height="21" rx="10.5"/>"#,
                esc(told(run, words)),
                esc(service),
                f2(x),
                f2(y),
                f2(wide),
            );
        }
        x += wide + 6.0;
    }
    (out, controls)
}

/// One thing on a telephone: its sign, its name, its address, and how many
/// run on it, with the worst of their states.
fn row(spot: &Spot, place: Place) -> String {
    let Place { x, y, w, .. } = place;
    let mut out = ground(place, spot.state) + &sign(spot.what, x + 26.0, place.middle());
    let count = spot.runs.len();
    let end = if count > 0 { 56.0 } else { 14.0 };
    let written = cut(&called(spot), fits(w - 74.0 - end, 15.5));
    let level = if spot.address.is_some() {
        y + 23.0
    } else {
        place.middle() + 5.5
    };
    out += &text(x + 50.0, level, &written, name(15.5, Anchor::Start));
    if let Some(state) = State::of(spot.state) {
        let after = x + 50.0 + length(&written, 16.0) + 13.0;
        out += &mark(after, level - 5.0, state, 8.0);
    }
    if let Some(address) = &spot.address {
        out += &text(x + 50.0, y + 40.0, address, note(12.0, Anchor::Start));
    }
    if count > 0 {
        let (cx, cy) = (x + w - 24.0, place.middle());
        out += &area(&circle(cx, cy, 13.0), SOFT, r#"fill-opacity=".16""#);
        let number = count.to_string();
        out += &text(cx, cy + 4.5, &number, name(12.5, Anchor::Middle));
        let down = spot.runs.iter().map(|run| run.state);
        let down = down.filter(|state| matches!(state, Some(Health::Down | Health::Degraded)));
        let worst = down.min_by_key(|state| *state != Some(Health::Down));
        if let Some(state) = worst.and_then(State::of) {
            out += &mark(cx + 11.0, cy - 10.0, state, 6.0);
        }
    }
    out
}

fn state_word<'a>(state: Option<Health>, words: &Words<'a>) -> Option<&'a str> {
    Some(match State::of(state)? {
        State::Stopped => words.t("figure.part_silent"),
        State::NoReading => words.t("figure.part_unread"),
        _ => words.t("figure.part_over"),
    })
}

fn told(run: &Run, words: &Words) -> String {
    match state_word(run.state, words) {
        Some(state) => format!("{}: {state}", run.told()),
        None => run.told(),
    }
}

/// The control of one thing: what it opens, or its row of the list.
fn control((at, spot): (usize, &Spot), place: Place, to: Option<&str>, words: &Words) -> String {
    let runs: Vec<String> = spot.runs.iter().map(|run| told(run, words)).collect();
    let runs = (!runs.is_empty()).then(|| runs.join(", "));
    let state = state_word(spot.state, words).map(str::to_string);
    // What the line shows of how sure it is, in words.
    let sure = match spot.by {
        Some(Join::Measured) => format!(" ({})", words.t("map.by.measured")),
        None => format!(" ({})", words.t("map.by.unknown")),
        _ => String::new(),
    };
    let to = to.map(|to| format!("{} {to}{sure}", words.t("map.joined").to_lowercase()));
    let parts = [spot.address.clone(), state, to, runs];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    let says = if parts.is_empty() {
        called(spot)
    } else {
        format!("{}: {}", called(spot), parts.join("; "))
    };
    let opens = match &spot.target {
        Some(Target::Machine { machine, .. }) => {
            format!(r#"data-open="machine:{}""#, esc(machine))
        }
        Some(target) => match serde_json::to_string(target) {
            Ok(target) => format!(r#"data-target="{}""#, esc(target)),
            Err(_) => return String::new(),
        },
        None => format!(r#"data-open="part:{at}""#),
    };
    format!(
        r#"<rect role="button" tabindex="{}" aria-label="{}" {opens} data-ox="{}" data-oy="{}" x="{}" y="{}" width="{}" height="{}" rx="14"/>"#,
        if at == 0 { 0 } else { -1 },
        esc(says),
        f2((place.x + place.w / 2.0).round()),
        f2(place.middle().round()),
        f2(place.x),
        f2(place.y),
        f2(place.w),
        f2(place.h),
    )
}

/// What the lines and the marks mean: only those that are drawn.
fn legend(spots: &[Spot], (width, y): (f64, f64), words: &Words) -> String {
    const SIZE: f64 = 12.0;
    let hangs = || spots.iter().filter(|spot| spot.to.is_some());
    let by = |how: Option<Join>| hangs().any(|spot| spot.by == how);
    let states = || {
        let runs = spots.iter().flat_map(|spot| &spot.runs);
        let runs = runs.map(|run| run.state);
        spots.iter().map(|spot| spot.state).chain(runs)
    };
    let has = |state: Health| states().any(|one| one == Some(state));
    let stroke = |colour: &'static str, wide: f64, more: &'static str| {
        move |x: f64| {
            line(
                &format!("M{} {}h20", f2(x), f2(y - 4.0)),
                colour,
                wide,
                more,
            )
        }
    };
    let sign = |state: State| move |x: f64| mark(x + 13.0, y - 4.0, state, 6.0);
    type Drawn<'a> = Box<dyn Fn(f64) -> String + 'a>;
    let all: [(bool, &str, Drawn<'_>); 7] = [
        (
            by(Some(Join::Cable)),
            "map.by.cable",
            Box::new(stroke(NOW, 2.6, "")),
        ),
        (
            by(Some(Join::Measured)),
            "map.by.measured",
            Box::new(stroke(NOW, 1.8, "")),
        ),
        (
            by(Some(Join::Wireless)),
            "map.by.wireless",
            Box::new(stroke(SOFT, 1.6, "")),
        ),
        (
            by(None),
            "map.by.unknown",
            Box::new(stroke(SOFT, 1.4, r#"stroke-dasharray="6 6""#)),
        ),
        (
            has(Health::Degraded),
            "figure.part_over",
            Box::new(sign(State::Attention)),
        ),
        (
            has(Health::Down),
            "figure.part_silent",
            Box::new(sign(State::Stopped)),
        ),
        (
            has(Health::Unknown),
            "figure.part_unread",
            Box::new(sign(State::NoReading)),
        ),
    ];
    let said: Vec<(&str, &Drawn<'_>)> = all
        .iter()
        .filter(|(is, ..)| *is)
        .map(|(_, key, drawn)| (words.t(key), drawn))
        .collect();
    let wide = |words: &str| 26.0 + length(words, SIZE) + 16.0;
    let whole: f64 = said.iter().map(|(words, _)| wide(words)).sum();
    // On a telephone only as many as fit in one line.
    let mut x = ((width - whole) / 2.0).max(24.0);
    let mut out = String::new();
    for (words, drawn) in said {
        if x + wide(words) > width {
            break;
        }
        out += &drawn(x);
        out += &text(x + 26.0, y, words, note(SIZE, Anchor::Start));
        x += wide(words);
    }
    out
}

/// The one of an icon: what joins the others in the middle, and a point a
/// machine round it.
pub(super) fn small(spots: &[Spot]) -> Option<String> {
    let machines: Vec<&Spot> = spots
        .iter()
        .filter(|spot| matches!(spot.what, What::Machine | What::Storage))
        .take(8)
        .collect();
    if machines.is_empty() {
        return None;
    }
    let turn = 360.0 / as_f64(machines.len());
    let (mut whole, mut lit, mut dark) = (String::new(), String::new(), String::new());
    for (i, machine) in machines.iter().enumerate() {
        let (x, y) = super::svg::polar(20.0, 20.0, 14.0, as_f64(i) * turn);
        let point = circle(x, y, 3.4);
        if matches!(machine.state, Some(Health::Down | Health::Unknown)) {
            dark += &point;
        } else {
            whole += &format!("M20 20L{} {}", f2(x), f2(y));
            lit += &point;
        }
    }
    let edge = format!(r#"stroke="{SOFT}" stroke-width="1.3""#);
    let mut out = String::new();
    for drawn in [
        (!whole.is_empty()).then(|| line(&whole, NOW, 1.8, "")),
        (!lit.is_empty()).then(|| area(&lit, INK, "")),
        (!dark.is_empty()).then(|| area(&dark, NIGHT, &edge)),
    ] {
        out += &drawn.unwrap_or_default();
    }
    Some(out + &area(&circle(20.0, 20.0, 5.5), "#ff3d63", ""))
}

#[cfg(test)]
mod tests;
