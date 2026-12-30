//! The marks of a state, the same everywhere (ADR 88): a shape first, a
//! colour second. What is in order has none.

use super::svg::{area, circle, f2, line, INK, NIGHT, SOFT, WARN};
use paapeos_core::model::Health;

/// The "×" of what has stopped.
pub(super) const STOP: &str = "#ff6b78";
/// The disc under it, dark on any ground.
const DISC: &str = "#1b0a14";

/// A state that is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// Past a limit, or degraded: nothing stopped.
    Attention,
    Stopped,
    /// Never measured, or too long ago.
    NoReading,
    /// It failed today, and is in order again.
    Solved,
}

impl State {
    /// What is said of a health; nothing when it is in order.
    pub(super) fn of(health: Option<Health>) -> Option<State> {
        match health? {
            Health::Up => None,
            Health::Degraded => Some(State::Attention),
            Health::Down => Some(State::Stopped),
            Health::Unknown => Some(State::NoReading),
        }
    }
}

/// The mark of `state` at (`x`, `y`), `r` from its middle to its rim.
pub(super) fn mark(x: f64, y: f64, state: State, r: f64) -> String {
    let k = |share: f64| f2(r * share);
    let from = |dx: f64, dy: f64| format!("{} {}", f2(x + r * dx), f2(y + r * dy));
    let disc = |share: f64| area(&circle(x, y, r * share), NIGHT, "");
    let round = r#"stroke-linecap="round" stroke-linejoin="round""#;
    match state {
        State::Attention => {
            let triangle = format!("M{}l{} {}h{}z", from(0.0, -1.02), k(1.05), k(1.85), k(-2.1));
            let edge = format!(
                r#"stroke="{WARN}" stroke-width="{}" stroke-linejoin="round""#,
                k(0.3)
            );
            let sign = format!("M{}v{}m0 {}v.1", from(0.0, -0.35), k(0.55), k(0.3));
            disc(1.3) + &area(&triangle, WARN, &edge) + &line(&sign, NIGHT, r * 0.27, round)
        }
        State::Stopped => {
            let rim = format!(
                r#"stroke="{INK}" stroke-width="{}""#,
                f2((r * 0.16).max(1.3))
            );
            let (one, back) = (k(0.8), k(-0.8));
            let cross = format!("M{}l{one} {one}m0 {back}l{back} {one}", from(-0.4, -0.4));
            disc(1.36) + &area(&circle(x, y, r), DISC, &rim) + &line(&cross, STOP, r * 0.3, round)
        }
        State::NoReading => {
            let ring = format!(
                r#"stroke="{SOFT}" stroke-width="{}" stroke-dasharray="{} {}""#,
                k(0.22),
                k(0.4),
                k(0.3)
            );
            area(&circle(x, y, r * 0.8), NIGHT, &ring)
        }
        State::Solved => {
            let ring = format!(r#"stroke="{SOFT}" stroke-width="{}""#, k(0.18));
            let tick = format!(
                "M{}l{} {}l{} {}",
                from(-0.38, 0.0),
                k(0.28),
                k(0.3),
                k(0.5),
                k(-0.56)
            );
            area(&circle(x, y, r * 0.86), NIGHT, &ring) + &line(&tick, SOFT, r * 0.2, round)
        }
    }
}

/// `path` as an area that asks for attention.
pub(super) fn hatch(path: &str) -> String {
    area(path, WARN, "") + &area(path, "url(#hach)", "")
}

/// `path` as a thick line that asks for attention.
pub(super) fn hatch_line(path: &str, width: f64) -> String {
    line(path, WARN, width, "") + &line(path, "url(#hach)", width, "")
}

/// A measure that has a sign of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Measure {
    Processor,
    Memory,
    Disk,
    Temperature,
}

/// The sign of `measure`, `size` wide, round (`x`, `y`).
pub(super) fn glyph(measure: Measure, x: f64, y: f64, size: f64, colour: &str) -> String {
    let half = size / 2.0;
    let ring = |stroke: &str| format!(r#"stroke="{stroke}" stroke-width="1.4""#);
    match measure {
        Measure::Processor => {
            // A chip: its corners are round, its core is not.
            let frame = format!(
                r#"<rect x="{}" y="{}" width="{side}" height="{side}" rx="1.5" fill="none" {}/>"#,
                f2(x - half),
                f2(y - half),
                ring(colour),
                side = f2(size),
            );
            let (from, core) = (size * 0.18, f2(size * 0.36));
            let core = format!("M{} {}h{core}v{core}h-{core}z", f2(x - from), f2(y - from));
            frame + &area(&core, colour, "")
        }
        Measure::Memory => {
            let bar = |dx: f64| format!("M{} {}v{}", f2(x + dx), f2(y - half), f2(size));
            let bars = bar(-size * 0.36) + &bar(0.0) + &bar(size * 0.36);
            line(&bars, colour, 1.8, "")
        }
        Measure::Disk => {
            area(&circle(x, y, half), "none", &ring(colour)) + &area(&circle(x, y, 1.4), colour, "")
        }
        Measure::Temperature => {
            let stem = format!("M{} {}v{}", f2(x), f2(y - half), f2(size * 0.55));
            line(&stem, colour, 1.8, r#"stroke-linecap="round""#)
                + &area(&circle(x, y + half * 0.55, size * 0.24), colour, "")
        }
    }
}

/// What the drawings refer to: the light, the hatch and the texture of what
/// is lit.
pub(super) fn defs() -> &'static str {
    concat!(
        r##"<defs><radialGradient id="halo"><stop offset=".5" stop-color="#ff3d63" stop-opacity=".42"/>"##,
        r##"<stop offset=".68" stop-color="#d12f7a" stop-opacity=".17"/>"##,
        r##"<stop offset="1" stop-color="#7a2a90" stop-opacity="0"/></radialGradient>"##,
        r##"<pattern id="hach" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">"##,
        r##"<rect width="1.8" height="5" fill="#08070f" fill-opacity=".62"/></pattern>"##,
        r##"<symbol id="tx" viewBox="0 0 640 640" preserveAspectRatio="none">"##,
        r##"<image width="640" height="640" href="/assets/moon.webp"/></symbol></defs>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [State; 4] = [
        State::Attention,
        State::Stopped,
        State::NoReading,
        State::Solved,
    ];

    #[test]
    fn stopped_does_not_depend_on_red() {
        let drawn = mark(12.0, 12.0, State::Stopped, 8.0);
        let disc = format!(r##"fill="#1b0a14" stroke="{INK}" stroke-width="1.3""##);
        let (disc, cross) = (drawn.find(&disc).unwrap(), drawn.find(STOP).unwrap());
        assert!(disc < cross, "the cross lies on the disc: {drawn}");
        // Each state is a shape of its own, whatever its colour.
        let shape = |state| {
            let mut drawn = mark(12.0, 12.0, state, 8.0);
            for colour in [STOP, WARN, INK, SOFT, NIGHT, DISC] {
                drawn = drawn.replace(colour, "");
            }
            drawn
        };
        for (i, one) in ALL.into_iter().enumerate() {
            for other in &ALL[i + 1..] {
                assert_ne!(shape(one), shape(*other), "{one:?} {other:?}");
            }
        }
    }

    #[test]
    fn a_mark_is_small_and_the_same_text_on_every_call() {
        for state in ALL {
            // The widest numbers a figure gives it.
            let drawn = mark(123.456, 234.567, state, 11.37);
            assert!(drawn.len() < 600, "{state:?}: {}", drawn.len());
            assert_eq!(drawn, mark(123.456, 234.567, state, 11.37));
        }
        assert!(defs().len() < 900, "{}", defs().len());
    }

    #[test]
    fn the_sign_of_the_processor_has_round_corners() {
        // As it was drawn.
        let drawn = glyph(Measure::Processor, 9.0, 9.0, 8.0, SOFT);
        let frame =
            r##"<rect x="5" y="5" width="8" height="8" rx="1.5" fill="none" stroke="#b4bfe6""##;
        assert!(drawn.starts_with(frame), "{drawn}");
        assert!(
            drawn.contains(r#"<path d="M7.56 7.56h2.88v2.88h-2.88z""#),
            "{drawn}"
        );
    }

    #[test]
    fn what_is_in_order_has_no_mark() {
        assert_eq!(State::of(None), None);
        assert_eq!(State::of(Some(Health::Up)), None);
        assert_eq!(State::of(Some(Health::Down)), Some(State::Stopped));
        assert_eq!(State::of(Some(Health::Unknown)), Some(State::NoReading));
    }
}
