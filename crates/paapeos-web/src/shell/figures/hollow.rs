//! The place of a figure that has nothing in it (ADR 88): its outline, hollow
//! and dashed. When what it is read from does not answer, a part is cut from
//! it, with the "×".

use super::mark::{mark, State, STOP};
use super::svg::{arc, area, circle, document, line, polar, sector, NIGHT, SOFT};
use super::Frame;
use paapeos_core::presentation::figure::Figure;

/// What is cut from an outline, in degrees from the top.
const CUT: (f64, f64) = (300.0, 345.0);

/// The outline `path`, hollow.
fn dashed(path: &str) -> String {
    let edge = format!(r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6""#);
    area(path, "none", &edge)
}

/// A line inside it, fainter.
fn faint(path: &str) -> String {
    line(path, SOFT, 1.2, r#"stroke-dasharray="4 7" opacity=".55""#)
}

/// The part of the circle at (`x`, `y`) that is gone.
fn cut((x, y, r): (f64, f64, f64)) -> String {
    let (from, to) = CUT;
    let (at_x, at_y) = polar(x, y, r * 0.62, f64::midpoint(from, to));
    let gone = sector(x, y, 0.0, r, from, to);
    area(&gone, NIGHT, r#"opacity=".55""#)
        + &line(&arc(x, y, r, from, to), STOP, 3.0, "")
        + &mark(at_x, at_y, State::Stopped, (r * 0.11).max(12.0))
}

/// The place of `figure`; `off`: what it is read from does not answer.
pub(super) fn paint(figure: &Figure, frame: Frame, off: bool) -> String {
    if let Some(own) = super::outlines::paint(figure, frame, off) {
        return own;
    }
    let (x, y, r) = frame.place();
    let ring = |r: f64| circle(x, y, r);
    let (whole, inside) = match figure {
        Figure::Store { .. } => {
            let main = (x - r * 0.42, y - r * 0.2, r * 0.78);
            let devices: String = (0..4)
                .map(|at| {
                    let step = f64::from(at) * r * 0.24;
                    circle(x - r * 0.78 + step, y + r * 0.86, r * 0.08)
                })
                .collect();
            let more = circle(x + r * 0.88, y - r * 0.5, r * 0.42) + &devices;
            (main, dashed(&more))
        }
        Figure::Reach { .. } => ((x, y, r), faint(&(ring(r * 0.36) + &ring(r * 0.68)))),
        Figure::Queue { .. } => ((x, y, r), faint(&ring(r * 0.7))),
        _ => ((x, y, r), String::new()),
    };
    let mut out = dashed(&circle(whole.0, whole.1, whole.2)) + &inside;
    if off {
        out += &cut(whole);
    }
    document(frame, &out, "")
}

#[cfg(test)]
mod tests {
    use super::super::svg::CONTROLS;
    use super::*;
    use serde_json::json;

    fn bare() -> Vec<Figure> {
        [
            json!({ "kind": "gauges", "measures": [], "things": [] }),
            json!({ "kind": "store", "pools": [] }),
            json!({ "kind": "reach", "things": [] }),
            json!({ "kind": "phase", "total": 0, "behind": 0, "urgent": 0 }),
            json!({ "kind": "queue", "capacity": 0.0, "running": [], "waiting": 0, "done": 0,
                    "failed": 0 }),
        ]
        .into_iter()
        .map(|kind| serde_json::from_value(kind).unwrap())
        .collect()
    }

    #[test]
    fn nothing_and_no_answer_are_two_shapes_of_one_place() {
        for figure in bare() {
            assert!(figure.is_bare());
            let (empty, off) = (
                paint(&figure, Frame::Phone, false),
                paint(&figure, Frame::Phone, true),
            );
            // Hollow, nothing lit, no word, and nothing to press.
            assert!(empty.contains(r#"stroke-dasharray="6 6""#));
            assert!(!empty.contains(r##"href="#tx""##) && !empty.contains("<text"));
            assert!(empty.contains(&format!("{CONTROLS}</g>")));
            assert!(!empty.contains(STOP));
            // The same outline, with the cut and the mark.
            let outline = &empty[..empty.find("</g>").unwrap()];
            assert!(off.starts_with(outline), "{off}");
            assert!(off.contains(STOP));
            assert!(off.len() < 4096);
        }
    }
}
