//! What several painters put in a figure: the control of a part, a picture of
//! this server, the mark of a program, and how much room words take.

use super::svg::{area, circle, esc, f2, polar, text, Ids, Type, INK, NIGHT, SOFT};
use crate::shell::icons;
use paapeos_core::presentation::ui::Target;

/// The plate a program's own mark stands on: marks are drawn for a light one.
const PLATE: &str = "#f4f5f8";

/// Where the control of a part leads.
pub(super) enum Leads<'a> {
    /// A place.
    To(&'a Target),
    /// Its row of the list, by its number: what that row says of it.
    Row(usize),
    /// What its row of the list opens.
    Go(usize),
    /// The list.
    List,
}

/// The control of a part: `shape` is an SVG element without its end, `at` the
/// number of the part among those with one, `says` what it is called.
pub(super) fn button(shape: &str, at: usize, says: &str, leads: &Leads) -> String {
    let leads = match leads {
        Leads::To(target) => match serde_json::to_string(target) {
            Ok(target) => format!(r#"data-target="{}""#, esc(target)),
            Err(_) => return String::new(),
        },
        Leads::Row(row) => format!(r#"data-open="part:{row}""#),
        Leads::Go(row) => format!(r#"data-open="go:{row}""#),
        Leads::List => r#"data-open="list""#.to_string(),
    };
    let stop = if at == 0 { 0 } else { -1 };
    format!(
        r#"<{shape} role="button" tabindex="{stop}" aria-label="{}" {leads}/>"#,
        esc(says)
    )
}

/// A box, as the element of a [`button`] or of an area.
pub(super) fn slab((x, y, w, h): (f64, f64, f64, f64), round: f64) -> String {
    format!(
        r#"rect x="{}" y="{}" width="{}" height="{}" rx="{}""#,
        f2(x),
        f2(y),
        f2(w),
        f2(h),
        f2(round)
    )
}

/// A box of one colour. `more` are further attributes, empty for none.
pub(super) fn plane(place: (f64, f64, f64, f64), round: f64, colour: &str, more: &str) -> String {
    let gap = if more.is_empty() { "" } else { " " };
    format!(r#"<{} fill="{colour}"{gap}{more}/>"#, slab(place, round))
}

/// `drawn` seen only inside a box.
pub(super) fn within(
    ids: &mut Ids,
    place: (f64, f64, f64, f64),
    round: f64,
    drawn: &str,
) -> String {
    let id = ids.next();
    format!(
        r##"<clipPath id="{id}"><{}/></clipPath><g clip-path="url(#{id})">{drawn}</g>"##,
        slab(place, round)
    )
}

/// The picture at `path`, a path on this server, filling a box, over `under`:
/// what stands there while the picture is on its way, and when it does not
/// come. The shell shows the words of `under` in the second case alone.
pub(super) fn picture(
    ids: &mut Ids,
    path: &str,
    place: (f64, f64, f64, f64),
    round: f64,
    under: &str,
) -> String {
    let (x, y, w, h) = place;
    let image = format!(
        r#"<g class="cover">{under}<image class="pic" href="{}" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="xMidYMid slice"/></g>"#,
        esc(path),
        f2(x),
        f2(y),
        f2(w),
        f2(h)
    );
    within(ids, place, round, &image)
}

/// What is known by `name`, in the middle of a disc of `r`: the mark of the
/// program on its plate when the shell has it, else its first letter.
pub(super) fn mark_of(name: &str, (x, y, r): (f64, f64, f64), still: bool) -> String {
    if let Some(mark) = program(name, (x, y, r)) {
        return mark;
    }
    let Some(letter) = name.chars().find(|c| c.is_alphanumeric()) else {
        return String::new();
    };
    let letter: String = letter.to_uppercase().collect();
    let how = Type {
        size: r * 1.25,
        colour: if still { SOFT } else { INK },
        name: true,
        ..Type::default()
    };
    text(x, y + r * 0.44, &letter, how)
}

/// The mark of the program `name` on its plate; `None` for one the shell has
/// no mark of.
pub(super) fn program(name: &str, (x, y, r): (f64, f64, f64)) -> Option<String> {
    let stem = icons::logo_of(name)?;
    let side = r * 1.3;
    Some(
        area(&circle(x, y, r), PLATE, "")
            + &format!(
                r#"<image class="lg" href="/shell/logos/{stem}.svg" x="{}" y="{}" width="{side}" height="{side}"/>"#,
                f2(x - r * 0.65),
                f2(y - r * 0.65),
                side = f2(side),
            ),
    )
}

/// A cut out of the disc of what does not answer, and where its mark goes.
pub(super) fn gone((x, y, r): (f64, f64, f64)) -> (String, (f64, f64)) {
    let cut = super::svg::sector(x, y, 0.0, r, 20.0, 62.0);
    (
        area(&cut, NIGHT, r#"fill-opacity=".72""#),
        polar(x, y, r, 41.0),
    )
}

/// About how wide `words` are at `size`.
#[expect(clippy::cast_precision_loss, reason = "a few letters")]
pub(super) fn length(words: &str, size: f64) -> f64 {
    words.chars().count() as f64 * size * 0.56
}

/// `words` cut with `\u{2026}` to what fits in `room` at `size`.
pub(super) fn fitted(words: &str, room: f64, size: f64) -> String {
    // A room of a few hundred units.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let most = (room / (size * 0.56)).max(2.0) as usize;
    super::gauges::cut(words, most)
}

/// `words` in at most two lines of at most `room` characters each, whole and
/// without an ellipsis. A break falls where there is one, nearer the middle;
/// one word longer than a line is broken where it has to be.
pub(super) fn wrap_words(words: &str, room: usize) -> Vec<String> {
    let room = room.max(2);
    let chars: Vec<char> = words.chars().collect();
    let total = chars.len();
    if total <= room {
        return vec![words.to_string()];
    }
    let (low, high) = if total <= 2 * room {
        (total.saturating_sub(room).max(1), room.min(total - 1))
    } else {
        (1, total - 1)
    };
    let target = total.div_ceil(2);
    let allowed = (total / 6).max(1);
    let mut best: Option<(usize, usize)> = None;
    for (at, c) in chars.iter().take(total.saturating_sub(1)).enumerate() {
        let split = if *c == ' ' {
            at
        } else if matches!(c, '-' | '_' | '/' | '.' | '·' | ':' | ',') {
            at + 1
        } else {
            continue;
        };
        if split < low || split > high {
            continue;
        }
        let distance = split.abs_diff(target);
        // Where both lines hold their part, a break between words is better
        // than an even one.
        if distance > allowed && total > 2 * room {
            continue;
        }
        if best.is_none_or(|(_, was)| distance < was) {
            best = Some((split, distance));
        }
    }
    let split = best.map_or_else(|| target.clamp(low, high), |(split, _)| split);
    let first: String = chars[..split].iter().collect();
    let second: String = chars[split..].iter().collect();
    let first = first.trim_end();
    let second = second.trim_start();
    if first.is_empty() || second.is_empty() {
        vec![words.to_string()]
    } else {
        vec![first.to_string(), second.to_string()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_has_its_mark_and_another_its_letter() {
        let known = mark_of("Forgejo", (50.0, 50.0, 20.0), false);
        assert!(
            known.contains(r#"href="/shell/logos/forgejo.svg""#),
            "{known}"
        );
        let other = mark_of("memória", (50.0, 50.0, 20.0), false);
        assert!(
            other.ends_with(">M</text>") && !other.contains("<image"),
            "{other}"
        );
        assert_eq!(mark_of("…", (0.0, 0.0, 9.0), false), "");
    }

    #[test]
    fn a_picture_is_a_quoted_path() {
        let drawn = picture(
            &mut Ids::default(),
            "/a\"><script>",
            (0.0, 0.0, 9.0, 9.0),
            1.0,
            "",
        );
        assert!(!drawn.contains("<script"), "{drawn}");
    }

    #[test]
    fn words_are_cut_to_their_room() {
        assert_eq!(fitted("exemplo", 200.0, 14.0), "exemplo");
        let cut = fitted("exemplo/portal-do-sistema", 80.0, 14.0);
        assert!(cut.ends_with('…') && length(&cut, 14.0) <= 80.0, "{cut}");
    }
}
