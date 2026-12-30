//! The hollow of the figures that are no disc (ADR 88): the stage of what
//! plays, a disc an agent, the bars of the days, the columns of the decks to
//! come and the lanes of a board. What does not answer has the "×" in it.

use super::mark::{mark, State};
use super::pieces::plane;
use super::svg::{area, circle, document, f2, line, INK, SOFT};
use super::Frame;
use paapeos_core::presentation::figure::Figure;

/// The edge of what is hollow; `far` for what is only behind it.
fn edge(far: bool) -> String {
    let opacity = if far { ".5" } else { ".9" };
    format!(
        r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6" stroke-opacity="{opacity}""#
    )
}

fn slab(place: (f64, f64, f64, f64), round: f64, far: bool) -> String {
    plane(place, round, "none", &edge(far))
}

/// The hollow of `figure`; `None` for one whose place is a disc.
pub(super) fn paint(figure: &Figure, frame: Frame, off: bool) -> Option<String> {
    let wide = frame == Frame::Wide;
    let (drawing, (x, y)) = match figure {
        Figure::Playing { .. } => stage(wide),
        Figure::Workers { .. } => discs(wide),
        Figure::Trace { .. } => bars(wide),
        Figure::Decks { .. } => columns(wide, off),
        Figure::Board { .. } => lanes(wide),
        _ => return None,
    };
    let gone = if off {
        mark(x, y, State::Stopped, 18.0)
    } else {
        String::new()
    };
    Some(document(frame, &(drawing + &gone), ""))
}

type Drawn = (String, (f64, f64));

fn stage(wide: bool) -> Drawn {
    let (x, y, w, h) = if wide {
        (24.0, 96.0, 776.0, 300.0)
    } else {
        (22.0, 60.0, 346.0, 196.0)
    };
    let count = if wide { 6 } else { 4 };
    let step = w / f64::from(count);
    let mut out = slab((x, y, w, h), 24.0, false);
    for at in 0..count {
        let place = (
            x + f64::from(at) * step,
            y + h + 24.0,
            step - 14.0,
            (step - 14.0) * 1.5,
        );
        out += &slab(place, 12.0, true);
    }
    (out, (x + w / 2.0, y + h / 2.0))
}

fn discs(wide: bool) -> Drawn {
    let places: &[(f64, f64, f64)] = if wide {
        &[
            (137.0, 300.0, 104.0),
            (412.0, 300.0, 104.0),
            (687.0, 300.0, 104.0),
        ]
    } else {
        &[
            (105.0, 130.0, 66.0),
            (285.0, 130.0, 66.0),
            (195.0, 306.0, 66.0),
        ]
    };
    let all: String = places.iter().map(|(x, y, r)| circle(*x, *y, *r)).collect();
    let (x, y, _) = places[if wide { 1 } else { 0 }];
    (area(&all, "none", &edge(false)), (x, y))
}

fn bars(wide: bool) -> Drawn {
    let (x, foot, step) = if wide {
        (52.0, 480.0, 72.0)
    } else {
        (24.0, 330.0, 34.0)
    };
    let mut out = line(&format!("M{x} {foot}h{}", f2(step * 10.0)), SOFT, 1.2, "");
    for at in 0..10 {
        let tall = step * (0.6 + 0.35 * f64::from(at % 4) + 0.12 * f64::from(at));
        let from = x + step * (f64::from(at) + 0.2);
        out += &slab((from, foot - tall, step * 0.6, tall), 5.0, at % 2 == 1);
    }
    (out, (x + step * 5.0, foot - step * 1.6))
}

/// The columns to come over the line of the next days; in the first, where
/// one begins, the plus.
fn columns(wide: bool, off: bool) -> Drawn {
    let (x, foot, w, h) = if wide {
        (40.0, 540.0, 744.0, 400.0)
    } else {
        (28.0, 370.0, 334.0, 280.0)
    };
    let mut out = line(&format!("M{} {foot}h{}", x - 8.0, w + 16.0), SOFT, 1.2, "");
    let mut from = x;
    let shape = [
        (0.2, 0.95),
        (0.13, 0.5),
        (0.24, 0.72),
        (0.1, 0.36),
        (0.16, 0.6),
    ];
    for (at, (wide, tall)) in shape.into_iter().enumerate() {
        let (wide, tall) = (w * wide, h * tall);
        out += &slab((from, foot - tall, wide, tall), 14.0, at > 0);
        from += wide + w * 0.0425;
    }
    let first = w * 0.2;
    let at = (x + first / 2.0, foot - h * 0.95 + first / 2.0 + 8.0);
    if !off {
        let arm = first * 0.13;
        let ring = format!(r#"stroke="{INK}" stroke-width="1.4""#);
        out += &area(&circle(at.0, at.1, first * 0.28), "none", &ring);
        let plus = format!(
            "M{} {}h{}M{} {}v{}",
            f2(at.0 - arm),
            f2(at.1),
            f2(arm * 2.0),
            f2(at.0),
            f2(at.1 - arm),
            f2(arm * 2.0)
        );
        out += &line(&plus, INK, 2.6, r#"stroke-linecap="round""#);
    }
    (out, at)
}

fn lanes(wide: bool) -> Drawn {
    let (x, y, w, tall, step) = if wide {
        (12.0, 130.0, 800.0, 52.0, 164.0)
    } else {
        (22.0, 70.0, 346.0, 40.0, 100.0)
    };
    let mut out = String::new();
    for at in 0..3 {
        let place = (x, y + step * f64::from(at), w, tall);
        out += &slab(place, tall / 2.0, at > 0);
    }
    (out, (x + w / 2.0, y + tall / 2.0))
}

#[cfg(test)]
mod tests {
    use super::super::mark::STOP;
    use super::*;
    use serde_json::json;

    #[test]
    fn each_has_an_outline_of_its_own_and_a_cross_when_it_is_off() {
        let mut all: Vec<String> = Vec::new();
        for figure in [
            json!({ "kind": "playing" }),
            json!({ "kind": "workers", "workers": [] }),
            json!({ "kind": "trace", "points": [] }),
            json!({ "kind": "decks", "decks": [] }),
            json!({ "kind": "board", "steps": [], "things": [] }),
        ] {
            let figure: Figure = serde_json::from_value(figure).unwrap();
            assert!(figure.is_bare());
            for frame in [Frame::Phone, Frame::Wide] {
                let empty = paint(&figure, frame, false).unwrap();
                let off = paint(&figure, frame, true).unwrap();
                assert!(empty.contains(r#"stroke-dasharray="6 6""#));
                assert!(!empty.contains(STOP) && off.contains(STOP));
                assert!(!empty.contains("<text") && off.len() < 6 * 1024);
                assert!(!all.contains(&empty));
                all.push(empty);
            }
        }
        let load = json!({ "kind": "load", "measure": "a" });
        let load: Figure = serde_json::from_value(load).unwrap();
        assert_eq!(paint(&load, Frame::Wide, false), None);
    }
}
