//! Sets of things due today, and how far each was done:
//! [`Figure::Decks`](paapeos_core::presentation::figure::Figure::Decks).
//! One column a set, over the line of the day: as tall as what is due in it,
//! lit from the line up as far as it was done, with what is left written over
//! it. A set with nothing due is low and hollow.

use super::pieces::{button, fitted, plane, slab, Leads};
use super::svg::{document, f2, line, text, Type, RIM, SOFT};
use super::{Frame, Words};
use paapeos_core::presentation::figure::Deck;

const LIT: &str = "#ff3d63";
const DARK: &str = "#461424";

/// The line of the day, from its left end, and the room over it: those of the
/// hollow of the place.
fn room(frame: Frame) -> (f64, f64, f64, f64) {
    if frame == Frame::Wide {
        (40.0, 540.0, 744.0, 400.0)
    } else {
        (28.0, 370.0, 334.0, 280.0)
    }
}

#[expect(clippy::cast_precision_loss, reason = "at most twelve")]
pub(super) fn paint(decks: &[Deck], frame: Frame, words: &Words) -> String {
    let wide = frame == Frame::Wide;
    let (x, foot, w, h) = room(frame);
    let (name, number) = if wide { (17.0, 30.0) } else { (13.0, 22.0) };
    let count = decks.len().max(1) as f64;
    let cell = (w / count).min(if wide { 190.0 } else { 120.0 });
    let from = x + (w - cell * count) / 2.0;
    let most = decks.iter().map(|deck| deck.due).max().unwrap_or(0).max(1);
    let day = format!("M{} {}h{}", f2(x - 8.0), f2(foot), f2(w + 16.0));
    let mut drawing = line(&day, SOFT, 1.2, "");
    let mut controls = String::new();
    for (at, deck) in decks.iter().enumerate() {
        let across = cell * 0.76;
        let left = from + cell * at as f64 + (cell - across) / 2.0;
        let middle = left + across / 2.0;
        let round = (across / 5.0).min(14.0);
        let tall = if deck.due == 0 {
            h * 0.12
        } else {
            h * (0.2 + 0.72 * f64::from(deck.due) / f64::from(most))
        };
        let place = (left, foot - tall, across, tall);
        if deck.due == 0 {
            let edge = format!(r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6""#);
            drawing += &plane(place, round, "none", &edge);
        } else {
            let done = tall * f64::from(deck.done.min(deck.due)) / f64::from(deck.due);
            drawing += &plane(place, round, DARK, "");
            if done > 0.0 {
                let lit = (left, foot - done, across, done);
                drawing += &plane(lit, round.min(done / 2.0), LIT, "");
            }
            let edge = format!(r#"stroke="{RIM}" stroke-width="1.8""#);
            drawing += &plane(place, round, "none", &edge);
            let to_do = deck.due.saturating_sub(deck.done);
            let how = Type {
                size: number,
                name: true,
                ..Type::default()
            };
            drawing += &text(middle, foot - tall - 12.0, &to_do.to_string(), how);
        }
        let how = Type {
            size: name,
            name: true,
            ..Type::default()
        };
        let called = fitted(&deck.name, cell - 8.0, name);
        drawing += &text(middle, foot + name + 12.0, &called, how);
        // As tall as a finger, also where nothing is due.
        let touch = tall.max(44.0);
        let shape = slab((left, foot - touch, across, touch), round);
        controls += &button(&shape, at, &told(deck, words), &Leads::Go(at));
    }
    document(frame, &drawing, &controls)
}

/// A set in words: what is left to do in it, and what was done.
fn told(deck: &Deck, words: &Words) -> String {
    let left = deck.due.saturating_sub(deck.done);
    let done = if deck.done > 0 {
        format!(", {} {}", deck.done, words.t("study.done_unit"))
    } else {
        String::new()
    };
    format!("{}: {left} {}{done}", deck.name, words.t("study.left"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::figures::gauges::tests::{drawing, elements};
    use crate::shell::figures::tests::words;

    fn deck(name: &str, due: u32, done: u32) -> Deck {
        Deck {
            name: name.into(),
            due,
            done,
        }
    }

    #[test]
    fn a_column_is_as_tall_as_what_is_due_and_lit_as_far_as_it_was_done() {
        let decks = [
            deck("Castellano B1", 8, 2),
            deck("Redes", 4, 4),
            deck("Um baralho de nome muito comprido mesmo", 0, 0),
        ];
        for frame in [Frame::Phone, Frame::Wide] {
            let svg = paint(&decks, frame, &words());
            assert_eq!(svg, paint(&decks, frame, &words()));
            let drawn = drawing(&svg);
            // What is left over each that has something due, and every name.
            assert!(drawn.contains(">6<") && drawn.contains(">0<"), "{drawn}");
            assert!(drawn.contains(">Castellano B1<"), "{drawn}");
            assert!(!drawn.contains("comprido mesmo"), "{drawn}");
            // Two are lit as far as they were done; the third is hollow.
            assert_eq!(drawn.matches(&format!(r#"fill="{LIT}""#)).count(), 2);
            assert_eq!(drawn.matches("stroke-dasharray").count(), 1);
            assert!(elements(drawn) <= 20, "{}", elements(drawn));
            // Each opens its deck, by the row it has in the list.
            let controls = &svg[svg.find("alvos").unwrap()..];
            assert_eq!(controls.matches(r#"role="button""#).count(), 3);
            assert!(controls.contains(
                r#"aria-label="Castellano B1: 6 para revisar, 2 feitos hoje" data-open="go:0""#
            ));
            assert!(controls.contains(r#"aria-label="Redes: 0 para revisar, 4 feitos hoje""#));
            // Nothing leaves the box.
            let (wide, _) = frame.size();
            for rect in drawn.split("<rect ").skip(1) {
                let value = |key: &str| -> f64 {
                    let text = rect.split(key).nth(1).unwrap();
                    text.split('"').next().unwrap().parse().unwrap()
                };
                let (from, across) = (value("x=\""), value("width=\""));
                assert!(from >= 0.0 && from + across <= f64::from(wide), "{rect}");
            }
        }
    }

    #[test]
    fn twelve_decks_stand_side_by_side() {
        let decks: Vec<Deck> = (0..12)
            .map(|at| deck(&format!("d{at}"), at + 1, at / 2))
            .collect();
        for frame in [Frame::Phone, Frame::Wide] {
            let svg = paint(&decks, frame, &words());
            let controls = &svg[svg.find("alvos").unwrap()..];
            assert_eq!(controls.matches(r#"role="button""#).count(), 12);
            assert!(svg.len() < 16 * 1024, "{}", svg.len());
        }
    }
}
