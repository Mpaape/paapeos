//! Agents, and the job each has in hand:
//! [`Figure::Workers`](paapeos_core::presentation::figure::Figure::Workers).
//! One disc each: lit round its rim while it answers, cut when it does not,
//! hollow when nobody knows. What it is there for is said under it.

use super::mark::{hatch_line, mark, State};
use super::pieces::{button, fitted, gone, mark_of, plane, slab, Leads};
use super::svg::{arc, area, circle, document, halo, line, text, Type, INK, NOW, RIM, SOFT, WARN};
use super::{Frame, Words};
use paapeos_core::presentation::figure::Worker;

const LIT: &str = "#ff3d63";
const DARK: &str = "#461424";
/// The rim of one that does not answer.
const STOPPED: &str = "#ff6b78";

/// Where one stands: its disc, the room of its words, and whether all of them
/// are said.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    r: f64,
    room: f64,
    whole: bool,
}

/// The places of `count`, in rows: up to three a row on a computer, two on a
/// telephone, the last row in the middle.
#[expect(clippy::cast_precision_loss, reason = "at most six")]
fn places(count: usize, frame: Frame) -> Vec<Place> {
    let wide = frame == Frame::Wide;
    let (w, h) = frame.size();
    let (w, h) = (f64::from(w), f64::from(h));
    let a_row = count.min(if wide { 3 } else { 2 }).max(1);
    let rows = count.div_ceil(a_row).max(1);
    let tall = h / rows as f64;
    let (most, words) = if wide { (118.0, 142.0) } else { (92.0, 52.0) };
    let cell = (w / a_row as f64).min(if wide { 290.0 } else { 200.0 });
    let r = ((tall - words) / 2.0).min(cell * 0.41).min(most);
    let place = |at: usize| {
        let row = at / a_row;
        let here = if row + 1 == rows {
            count - row * a_row
        } else {
            a_row
        };
        let from = (w - cell * here as f64) / 2.0;
        Place {
            x: from + cell * ((at % a_row) as f64 + 0.5),
            y: tall * row as f64 + (tall - words) / 2.0,
            r,
            room: cell - 12.0,
            whole: wide,
        }
    };
    (0..count).map(place).collect()
}

pub(super) fn paint(workers: &[Worker], frame: Frame, words: &Words) -> String {
    let (mut drawing, mut controls) = (String::new(), String::new());
    for (at, (one, place)) in workers.iter().zip(places(workers.len(), frame)).enumerate() {
        drawing += &disc(one, place);
        let (said, open) = under(one, place, words);
        drawing += &said;
        let leads = if one.opens {
            Leads::Go(at)
        } else {
            Leads::Row(at)
        };
        let Place { x, y, r, .. } = place;
        let shape = match open {
            Some(pill) => slab(pill, pill.3 / 2.0),
            None => format!(r#"circle cx="{x:.1}" cy="{y:.1}" r="{r:.1}""#),
        };
        controls += &button(&shape, at, &told(one, words), &leads);
    }
    document(frame, &drawing, &controls)
}

/// The disc of one: what it is, its state, and how far its job is.
fn disc(one: &Worker, Place { x, y, r, .. }: Place) -> String {
    let state = match State::of(one.state) {
        None if one.waits => Some(State::Attention),
        state => state,
    };
    let inner = (x, y, r * 0.56);
    if state == Some(State::NoReading) {
        let hollow = format!(r#"stroke="{SOFT}" stroke-width="1.6" stroke-dasharray="6 7""#);
        return area(&circle(x, y, r), "none", &hollow) + &mark_of(&one.name, inner, true);
    }
    let stopped = state == Some(State::Stopped);
    let mut out = if stopped {
        String::new()
    } else {
        halo(x, y, r * 0.9, 0.5)
    };
    out += &area(&circle(x, y, r), DARK, "");
    let wide = (r * 0.085).max(5.0);
    let rim = r - wide / 2.0;
    match state {
        None => out += &line(&circle(x, y, rim), LIT, wide, ""),
        Some(State::Attention) => {
            out += &line(&arc(x, y, rim, 82.0, 360.0), LIT, wide, "");
            out += &hatch_line(&arc(x, y, rim, 0.0, 82.0), wide);
        }
        _ => {}
    }
    let (cut, tip) = gone((x, y, r));
    if stopped {
        out += &cut;
    }
    let rim = if stopped { STOPPED } else { RIM };
    out += &line(&circle(x, y, r), rim, 1.8, "");
    out += &mark_of(&one.name, inner, stopped);
    if let (Some(step), Some(steps)) = (one.step, one.steps.filter(|steps| *steps > 0)) {
        let done = (f64::from(step) / f64::from(steps)).clamp(0.0, 1.0);
        out += &line(&circle(x, y, r + 9.0), SOFT, 1.5, r#"opacity=".4""#);
        let to = (359.9 * done).max(8.0);
        out += &line(
            &arc(x, y, r + 9.0, 0.0, to),
            NOW,
            4.0,
            r#"stroke-linecap="round""#,
        );
    }
    if let Some(state) = state {
        out += &mark(tip.0, tip.1, state, (r * 0.16).max(9.0));
    }
    out
}

/// What is said under one, and where the button of its own pages is, on a
/// computer.
fn under(one: &Worker, place: Place, words: &Words) -> (String, Option<(f64, f64, f64, f64)>) {
    let Place { x, room, whole, .. } = place;
    let mut y = place.y + place.r + if whole { 40.0 } else { 24.0 };
    let (name, note) = if whole { (21.0, 14.5) } else { (15.0, 12.5) };
    let strong = Type {
        size: name,
        name: true,
        ..Type::default()
    };
    let mut out = text(x, y, &fitted(&one.name, room, name), strong);
    let soft = |colour| Type {
        size: note,
        colour,
        ..Type::default()
    };
    if let (Some(role), true) = (&one.note, whole) {
        y += 25.0;
        out += &text(x, y, &fitted(role, room, note), soft(SOFT));
    }
    if let Some(value) = &one.value {
        y += if whole { 24.0 } else { 19.0 };
        let colour = match State::of(one.state) {
            Some(State::Stopped) => STOPPED,
            Some(State::Attention) => WARN,
            _ => SOFT,
        };
        out += &text(x, y, &fitted(value, room, note), soft(colour));
    }
    if !(whole && one.opens) {
        return (out, None);
    }
    let pill = (x - 46.0, y + 18.0, 92.0, 36.0);
    let edge = format!(r#"fill-opacity=".1" stroke="{SOFT}" stroke-opacity=".35""#);
    out += &plane(pill, 18.0, SOFT, &edge);
    let how = Type {
        size: 14.5,
        colour: INK,
        name: true,
        ..Type::default()
    };
    out += &text(x, pill.1 + 23.0, words.t("agents.open"), how);
    (out, Some(pill))
}

fn told(one: &Worker, words: &Words) -> String {
    let state = match State::of(one.state) {
        Some(State::Stopped) => Some(words.t("figure.part_silent")),
        Some(State::NoReading) => Some(words.t("figure.part_unread")),
        Some(_) => Some(words.t("figure.part_attention")),
        None => None,
    };
    let more = [one.note.as_deref(), one.value.as_deref(), state];
    let more: Vec<&str> = more.into_iter().flatten().collect();
    if more.is_empty() {
        one.name.clone()
    } else {
        format!("{}: {}", one.name, more.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::figures::svg;
    use crate::shell::figures::tests::words;
    use paapeos_core::model::Health;

    fn one(name: &str, state: Option<Health>) -> Worker {
        Worker {
            name: name.into(),
            state,
            step: None,
            steps: None,
            waits: false,
            note: Some("Assistente".into()),
            value: Some("1 de 1 no ar".into()),
            opens: true,
        }
    }

    #[test]
    fn no_disc_and_no_word_leaves_its_room() {
        for frame in [Frame::Phone, Frame::Wide] {
            let (w, h) = frame.size();
            for count in 1..=6 {
                let all = places(count, frame);
                assert_eq!(all.len(), count);
                for (at, a) in all.iter().enumerate() {
                    assert!(a.r > 24.0, "{count} {frame:?}: {}", a.r);
                    assert!(a.x - a.r > 0.0 && a.x + a.r < f64::from(w));
                    let foot = a.y + a.r + if a.whole { 143.0 } else { 45.0 };
                    assert!(
                        a.y - a.r >= 0.0 && foot <= f64::from(h) + 1.0,
                        "{count} {foot}"
                    );
                    for b in &all[..at] {
                        assert!((a.x - b.x).hypot(a.y - b.y) >= 2.0 * a.r, "{count}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_state_is_a_shape_and_each_has_its_own_mark() {
        let drawn = |state| paint(&[one("Hermes", state)], Frame::Wide, &words());
        let (well, down) = (drawn(None), drawn(Some(Health::Down)));
        assert!(well.contains("/shell/logos/hermes.svg"));
        assert!(!well.contains(STOPPED) && down.contains(STOPPED));
        assert!(drawn(Some(Health::Degraded)).contains("url(#hach)"));
        assert!(drawn(Some(Health::Unknown)).contains(r#"stroke-dasharray="6 7""#));
        // Another has its own letter, never one drawing for all.
        let two = [one("Programador", None), one("Memória", None)];
        let two = paint(&two, Frame::Wide, &words());
        assert!(two.contains(">P</text>") && two.contains(">M</text>"));
    }

    #[test]
    fn the_button_of_its_pages_is_the_one_that_is_drawn() {
        let mut all = vec![one("Hermes", None), one("Memória", None)];
        all[1].opens = false;
        let wide = paint(&all, Frame::Wide, &words());
        let (drawing, controls) = wide.split_once(svg::CONTROLS).unwrap();
        assert_eq!(drawing.matches(">Abrir</text>").count(), 1);
        assert!(controls.contains(r#"data-open="go:0""#));
        assert!(controls.contains(r#"data-open="part:1""#));
        assert!(wide.len() < 12 * 1024, "{}", wide.len());
        // On a telephone there is no such button: the disc is it.
        let phone = paint(&all, Frame::Phone, &words());
        assert!(!phone.contains(">Abrir</text>") && phone.contains(r#"data-open="go:0""#));
    }
}
