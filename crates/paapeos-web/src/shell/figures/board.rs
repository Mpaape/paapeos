//! Things by the steps that what they hold is in:
//! [`Figure::Board`](paapeos_core::presentation::figure::Figure::Board). One
//! lane each, what has ended first and lit; a flag for each that waits for
//! somebody, a cross where a check failed, and a hollow lane for what was not
//! read.

use super::mark::{mark, State};
use super::pieces::{button, fitted, length, plane, slab, within, Leads};
use super::svg::{f2, line, sized, text, Anchor, Ids, Type, INK, NIGHT, RIM, SOFT, WARN};
use super::{Frame, Words};
use paapeos_core::presentation::figure::Lane;

const LIT: &str = "#ff3d63";
const DARK: &str = "#461424";
/// Between two steps of a lane.
const GAP: f64 = 4.0;
/// The most flags of a lane; past them the words under it say how many.
const FLAGS: u32 = 6;

/// How the lanes stand in their box.
#[derive(Clone, Copy)]
struct Rows {
    /// The left edge and the width of a lane.
    x: f64,
    w: f64,
    /// From one lane to the next, and how tall one is.
    step: f64,
    tall: f64,
    /// Whether there is room for words under each.
    said: bool,
    large: bool,
}

#[expect(clippy::cast_precision_loss, reason = "at most twelve")]
fn rows(count: usize, frame: Frame) -> Rows {
    let wide = frame == Frame::Wide;
    let room: f64 = if wide { 600.0 } else { 430.0 };
    let step = (room / count.max(1) as f64).clamp(52.0, if wide { 168.0 } else { 108.0 });
    let said = step >= 96.0;
    Rows {
        x: if wide { 4.0 } else { 22.0 },
        w: if wide { 868.0 } else { 346.0 },
        step,
        tall: (step * 0.34).clamp(20.0, if wide { 56.0 } else { 40.0 }),
        said,
        large: wide,
    }
}

pub(super) fn paint(steps: &[String], things: &[Lane], frame: Frame, words: &Words) -> String {
    let rows = rows(things.len(), frame);
    let ids = &mut Ids::default();
    let (mut out, mut controls) = (String::new(), String::new());
    let mut y = 40.0;
    for (at, lane) in things.iter().enumerate() {
        out += &heading(lane, y - 13.0, rows, words);
        out += &filled(ids, lane, y, rows, words);
        if rows.said {
            out += &under(lane, y + rows.tall, rows, words);
        }
        let place = (rows.x, y - 30.0, rows.w, rows.tall + 34.0);
        let leads = lane.target.as_ref().map_or(Leads::List, Leads::To);
        controls += &button(&slab(place, 14.0), at, &told(lane, words), &leads);
        y += rows.step;
    }
    out += &legend(steps, y - 22.0, rows);
    let wide = rows.w + 2.0 * rows.x;
    sized((wide, y + 6.0), &out, &controls)
}

fn unread(lane: &Lane) -> bool {
    State::of(lane.state) == Some(State::NoReading)
}

fn whole(lane: &Lane) -> u32 {
    lane.counts.iter().sum()
}

fn done(lane: &Lane) -> u32 {
    lane.counts.last().copied().unwrap_or(0)
}

/// `12 of 21`, when there is something.
fn ended(lane: &Lane, words: &Words) -> Option<String> {
    (!unread(lane) && whole(lane) > 0).then(|| {
        words
            .t("figure.time_of")
            .replace("{done}", &done(lane).to_string())
            .replace("{total}", &whole(lane).to_string())
    })
}

/// The name of a lane over it, and at its end what it goes towards.
fn heading(lane: &Lane, y: f64, rows: Rows, words: &Words) -> String {
    let (size, small) = if rows.large {
        (18.0, 14.0)
    } else {
        (15.0, 13.0)
    };
    let note = lane.note.as_deref().filter(|_| rows.large && !unread(lane));
    let end = [note.map(str::to_string), ended(lane, words)];
    let end: Vec<String> = end.into_iter().flatten().collect();
    let end = end.join(" \u{b7} ");
    let room = rows.w - length(&end, small) - 24.0;
    let how = Type {
        size,
        anchor: Anchor::Start,
        name: true,
        ..Type::default()
    };
    let mut out = text(rows.x, y, &fitted(&lane.name, room, size), how);
    if !end.is_empty() {
        let how = Type {
            size: small,
            anchor: Anchor::End,
            colour: SOFT,
            ..Type::default()
        };
        out += &text(rows.x + rows.w, y, &end, how);
    }
    out
}

/// The lane itself, with its flags.
#[expect(clippy::cast_precision_loss, reason = "a few steps")]
fn filled(ids: &mut Ids, lane: &Lane, y: f64, rows: Rows, words: &Words) -> String {
    let Rows { x, w, tall, .. } = rows;
    let (place, round) = ((x, y, w, tall), tall / 2.0);
    let middle = y + tall / 2.0;
    if unread(lane) {
        let hollow = format!(r#"stroke="{SOFT}" stroke-width="1.6" stroke-dasharray="6 7""#);
        let size = if rows.large { 14.0 } else { 12.5 };
        let how = Type {
            size,
            colour: SOFT,
            ..Type::default()
        };
        let why = [Some(words.t("figure.part_unread")), lane.note.as_deref()];
        let why: Vec<&str> = why.into_iter().flatten().collect();
        let why = fitted(&why.join(" \u{b7} "), w - 40.0, size);
        return plane(place, round, "none", &hollow)
            + &text(x + w / 2.0, middle + size * 0.35, &why, how);
    }
    let all = f64::from(whole(lane).max(1));
    let last = lane.counts.len().saturating_sub(1);
    let steps = lane.counts.iter().filter(|held| **held > 0).count();
    let room = w - GAP * steps.saturating_sub(1) as f64;
    let mut pieces = plane(place, 0.0, DARK, r#"fill-opacity=".5""#);
    let (mut numbers, mut from, mut open) = (String::new(), x, None);
    let mut under_way = x + w;
    for (at, held) in lane
        .counts
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, held)| **held > 0)
    {
        let wide = room * f64::from(*held) / all;
        let piece = (from, y, wide, tall);
        // What is under way is half lit and hatched: in a theme whose light
        // is pale, its number is read by the outline it has.
        let (colour, outlined) = if at == last {
            pieces += &plane(piece, 0.0, LIT, "");
            (NIGHT, false)
        } else {
            open.get_or_insert(from);
            if at == 0 {
                pieces += &plane(piece, 0.0, DARK, "");
                (SOFT, false)
            } else {
                pieces += &plane(piece, 0.0, LIT, r#"fill-opacity=".5""#);
                pieces += &plane(piece, 0.0, "url(#hach)", "");
                under_way = from + wide;
                (INK, true)
            }
        };
        let size = (tall * 0.42).clamp(12.0, 22.0);
        if wide > length(&held.to_string(), size) + 12.0 {
            let how = Type {
                size,
                colour,
                name: true,
                outlined,
                ..Type::default()
            };
            numbers += &text(
                from + wide / 2.0,
                middle + size * 0.36,
                &held.to_string(),
                how,
            );
        }
        from += wide + GAP;
    }
    let mut out = within(ids, place, round, &pieces);
    let rim = format!(r#"stroke="{RIM}" stroke-width="1.6""#);
    out += &plane(place, round, "none", &rim);
    out += &numbers;
    out + &flags(lane, (y, tall), (open.unwrap_or(x), x + w, under_way))
}

/// A flag for each that waits, over what has not ended, and a cross where a
/// check failed, at the end of what is under way.
fn flags(lane: &Lane, (y, tall): (f64, f64), (open, end, under_way): (f64, f64, f64)) -> String {
    let mut out = String::new();
    let many = lane.waiting.min(FLAGS);
    let step = ((end - open - 28.0) / f64::from(many.max(1))).clamp(6.0, 32.0);
    for at in 0..many {
        let x = (open + 16.0 + f64::from(at) * step).min(end - 12.0);
        let pole = format!("M{} {}V{}", f2(x), f2(y - 3.0), f2(y + tall + 4.0));
        out += &line(&pole, WARN, 2.4, "");
        out += &mark(x, y - 9.0, State::Attention, 7.5);
    }
    if lane.failing > 0 {
        out += &mark(under_way.min(end) - 10.0, y + tall, State::Stopped, 8.0);
    }
    out
}

/// What waits and what failed, in words.
fn matters(lane: &Lane, words: &Words) -> Vec<String> {
    let count = |key: &str, many: u32| {
        (many > 0).then(|| words.i18n.count(words.lang, key, u64::from(many)))
    };
    [
        count("figure.board_waiting", lane.waiting),
        count("figure.board_failing", lane.failing),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn under(lane: &Lane, foot: f64, rows: Rows, words: &Words) -> String {
    if unread(lane) {
        return String::new();
    }
    let said = matters(lane, words);
    let (said, colour) = if said.is_empty() {
        (words.t("figure.board_calm").to_string(), SOFT)
    } else {
        (said.join(" \u{b7} "), WARN)
    };
    let how = Type {
        size: if rows.large { 14.0 } else { 12.5 },
        anchor: Anchor::Start,
        colour,
        ..Type::default()
    };
    text(rows.x, foot + 24.0, &said, how)
}

/// What each look of a piece means: the last step, those between and the
/// first.
fn legend(steps: &[String], y: f64, rows: Rows) -> String {
    let last = steps.len().saturating_sub(1);
    let (mut out, mut x) = (String::new(), rows.x);
    for (at, step) in steps.iter().enumerate().rev() {
        let place = (x, y, 22.0, 12.0);
        let edge = format!(r#"stroke="{RIM}" stroke-width="1""#);
        out += &if at == last {
            plane(place, 6.0, LIT, &edge)
        } else if at == 0 {
            plane(place, 6.0, DARK, &edge)
        } else {
            plane(place, 6.0, LIT, &format!(r#"fill-opacity=".5" {edge}"#))
                + &plane(place, 6.0, "url(#hach)", "")
        };
        let how = Type {
            size: 12.5,
            anchor: Anchor::Start,
            colour: SOFT,
            ..Type::default()
        };
        let step = step.to_lowercase();
        out += &text(x + 29.0, y + 10.5, &step, how);
        x += 29.0 + length(&step, 12.5) + 24.0;
    }
    out
}

fn told(lane: &Lane, words: &Words) -> String {
    let unread = unread(lane).then(|| words.t("figure.part_unread").to_string());
    let mut parts: Vec<String> = [unread, ended(lane, words), lane.note.clone()]
        .into_iter()
        .flatten()
        .collect();
    parts.extend(matters(lane, words));
    if parts.is_empty() {
        lane.name.clone()
    } else {
        format!("{}: {}", lane.name, parts.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::figures::tests::words;
    use paapeos_core::model::Health;

    fn lane(name: &str, counts: [u32; 3], waiting: u32, failing: u32) -> Lane {
        Lane {
            name: name.into(),
            note: Some("0.4".into()),
            counts: counts.to_vec(),
            waiting,
            failing,
            state: None,
            target: None,
        }
    }

    fn drawn(things: &[Lane], frame: Frame) -> String {
        let steps = ["A fazer", "Em andamento", "Feito"].map(String::from);
        paint(&steps, things, frame, &words())
    }

    #[test]
    fn a_lane_is_split_by_its_steps_and_what_waits_is_flagged() {
        let one = drawn(&[lane("exemplo/portal", [6, 3, 12], 2, 1)], Frame::Wide);
        for said in [
            ">12</text>",
            ">3</text>",
            ">6</text>",
            "0.4 \u{b7} 12 de 21",
        ] {
            assert!(one.contains(said), "{said}: {one}");
        }
        assert!(one.contains("2 esperam uma decisão") && one.contains("1 verificação falhou"));
        // Two flags, and the cross.
        assert_eq!(
            one.matches(&format!(r#"stroke="{WARN}" stroke-width="2.4""#))
                .count(),
            2
        );
        assert_eq!(one.matches("#ff6b78").count(), 1);
        // Only the number over the hatching has an outline to be read by.
        let outline = r#"paint-order="stroke""#;
        assert_eq!(one.matches(outline).count(), 1, "{one}");
        let before = one.split(">3</text>").next().unwrap_or_default();
        let its_own = before.rsplit("<text").next().unwrap_or_default();
        assert!(its_own.contains(outline), "{its_own}");
        let calm = drawn(&[lane("exemplo/loja", [0, 0, 21], 0, 0)], Frame::Wide);
        assert!(calm.contains("nada espera") && !calm.contains(WARN));
        assert!(!calm.contains("#ff6b78"));
    }

    #[test]
    fn what_was_not_read_is_hollow_and_has_no_number() {
        let mut one = lane("exemplo/lab", [0, 0, 0], 0, 0);
        one.state = Some(Health::Unknown);
        one.note = Some("o servidor recusou o acesso".into());
        let drawn = drawn(&[one], Frame::Wide);
        assert!(drawn.contains(r#"stroke-dasharray="6 7""#));
        assert!(drawn.contains("sem leitura \u{b7} o servidor recusou o acesso"));
        assert!(!drawn.contains(" de 0") && !drawn.contains("nada espera"));
    }

    #[test]
    fn twelve_of_them_fit_what_a_figure_may_weigh() {
        let all: Vec<Lane> = (0..12)
            .map(|at| lane(&format!("exemplo/projeto-{at}"), [6, 3, 12], 1, 1))
            .collect();
        for frame in [Frame::Phone, Frame::Wide] {
            let drawn = drawn(&all, frame);
            assert!(drawn.len() < 32 * 1024, "{}", drawn.len());
            assert_eq!(drawn.matches("role=\"button\"").count(), 12);
        }
        // One lane never reaches the next.
        for count in 1..=12 {
            for frame in [Frame::Phone, Frame::Wide] {
                let rows = rows(count, frame);
                let under = if rows.said { 28.0 } else { 6.0 };
                assert!(rows.tall + under + 24.0 <= rows.step, "{count} {frame:?}");
            }
        }
    }
}
