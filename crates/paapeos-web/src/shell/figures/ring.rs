//! The ring round the moon of the approved wallpaper: one piece for each
//! thing the home watches, always in the same order. What is in order is a
//! thin line, what asks for attention a thick one, and what has stopped is
//! missing, with its mark in the gap.

use super::mark::{mark, State};
use super::svg::{self, arc, circle, esc, f2, line, polar};
use paapeos_core::model::Health;

/// The box: the picture's own size, so that the drawing lies over it at any
/// scale. The shell places both by the same rule.
const BOX: (u32, u32) = (1672, 941);
/// The moon of that picture: its middle and its radius.
const MOON: (f64, f64, f64) = (1222.0, 241.0, 226.0);
/// The radius of the ring.
const RING: f64 = MOON.2 + 7.0;
/// The ring goes this far to each side of the top; the shoulders of the
/// figure in the picture hide the rest.
const HALF: f64 = 124.0;
/// The largest angle left between two pieces.
const GAP: f64 = 1.1;

/// The marks of the scale inside the rim, `every` degrees.
fn scale(length: f64, every: f64) -> String {
    let r = MOON.2 - 5.0 - length / 2.0;
    let step = r * every.to_radians();
    let marks = format!(r#"stroke-dasharray="2 {}" opacity=".62""#, f2(step - 2.0));
    line(
        &arc(MOON.0, MOON.1, r, -HALF, HALF + 0.6),
        svg::NIGHT,
        length,
        &marks,
    )
}

/// The ring of `states`, as the button that opens the state of the system,
/// called `name`. Its lines have classes: the page keeps their width on the
/// screen and says with them that the readings are old.
pub(crate) fn ring(states: &[Health], name: &str) -> String {
    let (x, y, _) = MOON;
    #[expect(clippy::cast_precision_loss, reason = "a count of things")]
    let step = 2.0 * HALF / states.len().max(1) as f64;
    let gap = GAP.min(step / 4.0);
    let (mut fine, mut amber, mut unread) = (String::new(), String::new(), String::new());
    let mut stopped = String::new();
    let mut from = -HALF;
    // With nothing to watch, there is one piece without a reading.
    for state in states
        .iter()
        .copied()
        .chain(states.is_empty().then_some(Health::Unknown))
    {
        let piece = arc(x, y, RING, from + gap / 2.0, from + step - gap / 2.0);
        match state {
            Health::Up => fine += &piece,
            Health::Degraded => amber += &piece,
            Health::Unknown => unread += &piece,
            Health::Down => {
                let (cx, cy) = polar(x, y, RING, from + step / 2.0);
                stopped += &mark(cx, cy, State::Stopped, 10.0);
            }
        }
        from += step;
    }
    let mut drawn = scale(6.0, 4.0) + &scale(12.0, 20.0);
    for (path, colour, width, class) in [
        (
            &unread,
            svg::SOFT,
            1.5,
            r#"class="l un" stroke-dasharray="3 4""#,
        ),
        (&fine, svg::INK, 3.0, r#"class="l""#),
        (&amber, svg::WARN, 7.0, r#"class="l""#),
    ] {
        if !path.is_empty() {
            drawn += &line(path, colour, width, class);
        }
    }
    let (width, height) = BOX;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" id="ring" viewBox="0 0 {width} {height}" preserveAspectRatio="xMidYMid slice" role="button" tabindex="0" aria-haspopup="dialog" aria-label="{}"><g class="desenho" aria-hidden="true">{drawn}{stopped}</g><path class="hit" d="{}" fill="none"/></svg>"#,
        esc(name),
        circle(x, y, RING + 20.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn week() -> Vec<Health> {
        (0..34)
            .map(|i| match i {
                24 | 30 => Health::Down,
                9 | 20 | 28 => Health::Degraded,
                _ => Health::Up,
            })
            .collect()
    }

    /// How many pieces the line of `colour` has.
    fn pieces(ring: &str, colour: &str) -> usize {
        let of = format!(r#"stroke="{colour}""#);
        ring.split("<path ")
            .filter(|path| path.contains(&of) && path.contains(r#"class="l"#))
            .map(|path| path.matches('M').count())
            .sum()
    }

    #[test]
    fn each_thing_is_one_piece_and_what_stopped_is_missing() {
        let drawn = ring(&week(), "2 stopped");
        assert_eq!(pieces(&drawn, svg::INK), 29);
        assert_eq!(pieces(&drawn, svg::WARN), 3);
        assert_eq!(drawn.matches("#ff6b78").count(), 2);
        assert!(drawn.len() < 4096, "{}", drawn.len());
        let elements = drawn.matches('<').count() - drawn.matches("</").count();
        assert!(elements <= 15, "{elements}");
        assert_eq!(drawn, ring(&week(), "2 stopped"));
    }

    #[test]
    fn in_order_is_silence() {
        let drawn = ring(&[Health::Up; 34], "all in order");
        assert_eq!(pieces(&drawn, svg::INK), 34);
        assert!(!drawn.contains(svg::WARN) && !drawn.contains("#ff6b78"));
    }

    #[test]
    fn what_was_not_read_is_neither_in_order_nor_stopped() {
        for states in [&[][..], &[Health::Unknown]] {
            let drawn = ring(states, "no reading");
            assert_eq!(pieces(&drawn, svg::INK), 0);
            assert_eq!(pieces(&drawn, svg::SOFT), 1);
        }
    }

    #[test]
    fn a_name_is_text() {
        let drawn = ring(&[], "\"><script>");
        assert!(!drawn.contains("<script"), "{drawn}");
    }
}
