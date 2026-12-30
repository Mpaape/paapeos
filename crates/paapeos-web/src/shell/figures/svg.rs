//! What every painter draws with: places on a circle, paths, text, and the
//! lit and the dark of a figure. Angles are in degrees, clockwise from the
//! top. Every function is of its arguments alone.

use super::Frame;
use std::fmt::Display;

/// Night: the ground, what is missing, and text on what is lit.
pub(super) const NIGHT: &str = "#08070f";
/// Text, and the ticks of a scale.
pub(super) const INK: &str = "#f0f4ff";
/// Notes, tracks, and what has no reading.
pub(super) const SOFT: &str = "#b4bfe6";
/// Now, and what the finger holds.
pub(super) const NOW: &str = "#27e3ff";
/// Attention; an area or a thick line of it is hatched ([`super::mark`]).
pub(super) const WARN: &str = "#ffc24b";
/// The outline of what is lit.
pub(super) const RIM: &str = "#ffb3c1";
/// What is lit, where it is too small for its texture.
pub(super) const FLAT: &str = "#ff3d63";

/// The ids of one drawing, counted from one: two drawings of the same data
/// are the same text.
#[derive(Debug, Default)]
pub(super) struct Ids(u32);

impl Ids {
    /// The next one: `k1`, `k2`...
    pub(super) fn next(&mut self) -> String {
        self.0 += 1;
        format!("k{}", self.0)
    }
}

/// A number with at most two decimals and no trailing zero; `0` for one that
/// is not finite.
pub(super) fn f2(n: f64) -> String {
    let rounded = (n * 100.0).round() / 100.0;
    if rounded == 0.0 || !rounded.is_finite() {
        // Minus zero too.
        return "0".into();
    }
    rounded.to_string()
}

/// `text` as it is written in a document or in a quoted attribute.
pub(super) fn esc(text: impl Display) -> String {
    maud::html! { (text) }.into_string()
}

/// The point at `angle` on a circle.
pub(super) fn polar(cx: f64, cy: f64, r: f64, angle: f64) -> (f64, f64) {
    let t = (angle - 90.0).to_radians();
    (cx + r * t.cos(), cy + r * t.sin())
}

/// `x y`, as a path says a point.
fn at((x, y): (f64, f64)) -> String {
    format!("{} {}", f2(x), f2(y))
}

/// The path of a whole circle.
pub(super) fn circle(cx: f64, cy: f64, r: f64) -> String {
    let (start, radius, across) = (at((cx - r, cy)), f2(r), f2(2.0 * r));
    let back = f2(-2.0 * r);
    format!("M{start}a{radius} {radius} 0 1 1 {across} 0a{radius} {radius} 0 1 1 {back} 0z")
}

/// The path of a piece of a ring, from the radius `r0` to `r1` and from the
/// angle `a0` to `a1`. A whole turn is a ring, drawn with `evenodd`.
pub(super) fn sector(cx: f64, cy: f64, r0: f64, r1: f64, a0: f64, a1: f64) -> String {
    if a1 - a0 >= 359.9 {
        let inner = if r0 > 0.0 {
            circle(cx, cy, r0)
        } else {
            String::new()
        };
        return circle(cx, cy, r1) + &inner;
    }
    let far = u8::from(a1 - a0 > 180.0);
    let point = |r, a| at(polar(cx, cy, r, a));
    format!(
        "M{}A{o} {o} 0 {far} 1 {}L{}A{i} {i} 0 {far} 0 {}z",
        point(r1, a0),
        point(r1, a1),
        point(r0, a1),
        point(r0, a0),
        o = f2(r1),
        i = f2(r0),
    )
}

/// The path of an arc from the angle `a0` to `a1`, less than a whole turn.
pub(super) fn arc(cx: f64, cy: f64, r: f64, a0: f64, a1: f64) -> String {
    let far = u8::from(a1 - a0 > 180.0);
    let (from, to) = (at(polar(cx, cy, r, a0)), at(polar(cx, cy, r, a1)));
    format!("M{from}A{r} {r} 0 {far} 1 {to}", r = f2(r))
}

/// The path of a line outwards at `angle`, from the radius `r0` to `r1`.
pub(super) fn ray(cx: f64, cy: f64, r0: f64, r1: f64, angle: f64) -> String {
    let (from, to) = (polar(cx, cy, r0, angle), polar(cx, cy, r1, angle));
    format!("M{}L{}", at(from), at(to))
}

/// `path` as a line. `more` are further attributes, empty for none.
pub(super) fn line(path: &str, colour: &str, width: f64, more: &str) -> String {
    let (width, gap) = (f2(width), if more.is_empty() { "" } else { " " });
    format!(r#"<path d="{path}" fill="none" stroke="{colour}" stroke-width="{width}"{gap}{more}/>"#)
}

/// `path` as an area. `more` are further attributes, empty for none.
pub(super) fn area(path: &str, colour: &str, more: &str) -> String {
    let gap = if more.is_empty() { "" } else { " " };
    format!(r#"<path d="{path}" fill="{colour}"{gap}{more}/>"#)
}

/// Where the point of a [`text`] is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Anchor {
    Start,
    Middle,
    End,
}

/// How a [`text`] is written.
#[derive(Debug, Clone, Copy)]
pub(super) struct Type {
    pub(super) size: f64,
    pub(super) anchor: Anchor,
    pub(super) colour: &'static str,
    /// A name, heavier than a label.
    pub(super) name: bool,
    /// Over a line: outlined in night, so that it is read.
    pub(super) outlined: bool,
}

impl Default for Type {
    fn default() -> Type {
        Type {
            size: 13.0,
            anchor: Anchor::Middle,
            colour: INK,
            name: false,
            outlined: false,
        }
    }
}

/// A word on a figure.
pub(super) fn text(x: f64, y: f64, words: &str, how: Type) -> String {
    let anchor = match how.anchor {
        Anchor::Start => "start",
        Anchor::Middle => "middle",
        Anchor::End => "end",
    };
    let outline = if how.outlined {
        format!(
            r#" paint-order="stroke" stroke="{NIGHT}" stroke-width="4" stroke-linejoin="round""#
        )
    } else {
        String::new()
    };
    format!(
        r#"<text x="{}" y="{}" font-size="{}" text-anchor="{anchor}" fill="{}" class="{}"{outline}>{}</text>"#,
        f2(x),
        f2(y),
        f2(how.size),
        how.colour,
        if how.name { "t b" } else { "t" },
        esc(words),
    )
}

/// The one light of a screen, round what is lit.
pub(super) fn halo(cx: f64, cy: f64, r: f64, opacity: f64) -> String {
    format!(
        r#"<circle cx="{}" cy="{}" r="{}" fill="url(#halo)" opacity="{}"/>"#,
        f2(cx),
        f2(cy),
        f2(r * 1.75),
        f2(opacity)
    )
}

/// What there is: the circle at (`cx`, `cy`) lit, whole or only inside
/// `path`.
pub(super) fn lit(
    ids: &mut Ids,
    (cx, cy, r): (f64, f64, f64),
    path: Option<&str>,
    opacity: f64,
) -> String {
    let id = ids.next();
    let whole = circle(cx, cy, r);
    let side = f2(2.0 * r);
    format!(
        r##"<clipPath id="{id}"><path d="{}" clip-rule="evenodd"/></clipPath><g clip-path="url(#{id})" opacity="{}"><use href="#tx" x="{}" y="{}" width="{side}" height="{side}"/></g>"##,
        path.unwrap_or(&whole),
        f2(opacity),
        f2(cx - r),
        f2(cy - r),
    )
}

/// What is missing or free: the circle under night, the lit one showing
/// through at `opacity`.
pub(super) fn dark(ids: &mut Ids, (cx, cy, r): (f64, f64, f64), opacity: f64) -> String {
    area(&circle(cx, cy, r), NIGHT, r#"opacity=".72""#) + &lit(ids, (cx, cy, r), None, opacity)
}

/// Where the controls of a figure's parts begin, last in its document.
pub(super) const CONTROLS: &str = r#"<g class="alvos">"#;

/// The document of a figure: the drawing, hidden from who hears the screen,
/// and over it the controls of its parts, each with its name.
pub(super) fn document(frame: Frame, drawing: &str, controls: &str) -> String {
    let (width, height) = frame.size();
    sized((f64::from(width), f64::from(height)), drawing, controls)
}

/// The same in a box as tall as what it holds, for a figure that is a list.
pub(super) fn sized((width, height): (f64, f64), drawing: &str, controls: &str) -> String {
    let (width, height) = (f2(width), f2(height));
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}">{}<g class="desenho" aria-hidden="true">{drawing}</g>{CONTROLS}{controls}</g></svg>"#,
        super::mark::defs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_amber_of_a_drawing_is_the_one_of_the_page() {
        use paapeos_core::shell::theme::{builtin, Role};
        let approved = builtin("cyberpunk").expect("the approved theme");
        assert_eq!(approved.colors.get(Role::Attention).to_string(), WARN);
    }

    #[test]
    fn a_number_has_two_decimals_and_no_trailing_zero() {
        for (n, written) in [
            (1.0, "1"),
            (0.1 + 0.2, "0.3"),
            (-12.346, "-12.35"),
            (-0.001, "0"),
            (f64::NAN, "0"),
        ] {
            assert_eq!(f2(n), written);
        }
    }

    #[test]
    fn a_path_is_where_the_angle_says() {
        // Clockwise from the top.
        assert_eq!(ray(100.0, 100.0, 0.0, 50.0, 90.0), "M100 100L150 100");
        assert_eq!(arc(0.0, 0.0, 10.0, 0.0, 90.0), "M0 -10A10 10 0 0 1 10 0");
        assert_eq!(
            sector(0.0, 0.0, 5.0, 10.0, 0.0, 270.0),
            "M0 -10A10 10 0 1 1 -10 0L-5 0A5 5 0 1 0 0 -5z"
        );
        let ring = sector(0.0, 0.0, 5.0, 10.0, 0.0, 360.0);
        assert_eq!(ring, circle(0.0, 0.0, 10.0) + &circle(0.0, 0.0, 5.0));
    }

    #[test]
    fn a_name_is_text_never_markup() {
        let drawn = text(0.0, 0.0, "<a href=\"x\">&", Type::default());
        assert!(
            drawn.ends_with(">&lt;a href=&quot;x&quot;&gt;&amp;</text>"),
            "{drawn}"
        );
    }
}
