//! The last 24 hours, and what failed in them:
//! [`Figure::Day`](paapeos_core::presentation::figure::Figure::Day). The day
//! ends at the top, now, and goes round by the clock: what answered is lit,
//! what failed is cut out of it, and what nobody read is hollow.

use super::mark::{mark, State};
use super::pieces::{button, program, Leads};
use super::svg::{
    arc, area, circle, document, halo, line, lit, polar, ray, sector, text, Anchor, Ids, Type, INK,
    NIGHT, NOW, RIM, SOFT,
};
use super::{Frame, Words};
use paapeos_core::presentation::figure::Span;

const DAY: u64 = 86_400;
/// The floor of what is cut out.
const FLOOR: &str = "#1b0716";
/// The rim of a failure that lasts.
const LASTS: &str = "#ff6b78";
/// The least angle a failure is drawn with: five minutes of a day.
const LEAST: f64 = 2.4;

/// The day itself.
#[derive(Clone, Copy)]
pub(super) struct Day<'a> {
    pub(super) now: u64,
    pub(super) since: Option<u64>,
    pub(super) program: Option<&'a str>,
    pub(super) spans: &'a [Span],
}

impl Day<'_> {
    /// Where an instant is round the day.
    #[expect(clippy::cast_precision_loss, reason = "seconds of one day")]
    fn angle(&self, unix: u64) -> f64 {
        let ago = self.now.saturating_sub(unix).min(DAY);
        360.0 * (1.0 - ago as f64 / DAY as f64)
    }

    /// The angles of a failure; `None` for one that ended before the day.
    fn piece(&self, span: &Span) -> Option<(f64, f64)> {
        let to = span.to.unwrap_or(self.now);
        if to + DAY <= self.now {
            return None;
        }
        let (from, to) = (self.angle(span.from), self.angle(to));
        let more = ((LEAST - (to - from)) / 2.0).max(0.0);
        let from = (from - more).max(0.0);
        Some((from, (to + more).max(from + LEAST).min(359.9)))
    }
}

pub(super) fn paint(day: Day, frame: Frame, words: &Words) -> String {
    let (cx, cy, r) = match frame {
        Frame::Wide => (412.0, 340.0, 216.0),
        _ => (195.0, 236.0, 118.0),
    };
    let mut ids = Ids::default();
    let known = day.since.map_or(0.0, |since| day.angle(since));
    let mut out = String::new();
    if known > 0.5 {
        let hollow = format!(r#"stroke="{SOFT}" stroke-width="1.6" stroke-dasharray="6 7""#);
        out += &area(&circle(cx, cy, r), "none", &hollow);
    }
    if known < 359.0 {
        let piece = (known > 0.5).then(|| sector(cx, cy, 0.0, r, known, 360.0));
        out += &halo(cx, cy, r, 0.7);
        out += &lit(&mut ids, (cx, cy, r), piece.as_deref(), 1.0);
        let rim = if known > 0.5 {
            arc(cx, cy, r, known, 359.9)
        } else {
            circle(cx, cy, r)
        };
        out += &line(&rim, RIM, 1.8, "");
    }
    let mut controls = String::new();
    let failed = day
        .spans
        .iter()
        .filter_map(|span| Some((span, day.piece(span)?)));
    for (at, (span, (from, to))) in failed.enumerate() {
        let lasts = span.to.is_none() && !span.solved;
        out += &area(&sector(cx, cy, r * 0.42, r, from, to), FLOOR, "");
        let colour = if lasts { LASTS } else { RIM };
        out += &line(&arc(cx, cy, r + 7.0, from, to), colour, 5.0, "");
        if lasts {
            let (x, y) = polar(cx, cy, r * 0.74, f64::midpoint(from, to));
            out += &mark(x, y, State::Stopped, r * 0.075);
        }
        let shape = format!(
            r#"path d="{}""#,
            sector(
                cx,
                cy,
                r * 0.42,
                r + 14.0,
                (from - 3.0).max(0.0),
                (to + 3.0).min(359.9)
            )
        );
        let leads = span.target.as_ref().map_or(Leads::List, Leads::To);
        let state = if lasts {
            "figure.part_silent"
        } else {
            "figure.solved"
        };
        let says = format!("{}: {}", span.name, words.t(state).to_lowercase());
        controls += &button(&shape, at, &says, &leads);
    }
    out += &scale((cx, cy, r));
    out += &hours((cx, cy, r), words);
    out += &hub(day, (cx, cy, r), known >= 359.0);
    document(frame, &out, &controls)
}

/// A tick every quarter of an hour, longer at the hour and longest at each
/// quarter of the day.
fn scale((cx, cy, r): (f64, f64, f64)) -> String {
    let (mut quarters, mut whole, mut four) = (String::new(), String::new(), String::new());
    let out = r + 13.0;
    for at in 1..96_u32 {
        let angle = f64::from(at) * 3.75;
        let (path, long) = if at % 24 == 0 {
            (&mut four, 15.0)
        } else if at % 4 == 0 {
            (&mut whole, 10.0)
        } else {
            (&mut quarters, 6.0)
        };
        *path += &ray(cx, cy, out, out + long, angle);
    }
    line(&quarters, SOFT, 1.2, r#"opacity=".5""#)
        + &line(&whole, INK, 1.4, r#"opacity=".8""#)
        + &line(&four, INK, 2.0, "")
}

/// Now at the top, and how long ago each quarter of the day was.
fn hours((cx, cy, r): (f64, f64, f64), words: &Words) -> String {
    let size = if r > 150.0 { 14.0 } else { 12.5 };
    let head = polar(cx, cy, r + 34.0, 0.0);
    let mut out = line(&ray(cx, cy, r - 16.0, r + 34.0, 0.0), NOW, 2.6, "");
    out += &area(&circle(head.0, head.1, 4.5), NOW, "");
    let now = Type {
        size,
        colour: NOW,
        name: true,
        ..Type::default()
    };
    out += &text(cx, head.1 - 12.0, words.t("figure.now"), now);
    for (angle, ago) in [(90.0, 18), (180.0, 12), (270.0, 6)] {
        let (x, y) = polar(cx, cy, r + 36.0, angle);
        let anchor = match ago {
            18 => Anchor::Start,
            6 => Anchor::End,
            _ => Anchor::Middle,
        };
        let how = Type {
            size,
            anchor,
            colour: SOFT,
            ..Type::default()
        };
        let time = format!("{ago} h");
        let says = words.t("time.ago").replace("{time}", &time);
        // Beside the dial there is room for the hours alone on a telephone.
        let says = if r > 150.0 || ago == 12 {
            says
        } else {
            format!("\u{2212}{time}")
        };
        out += &text(x, y + if ago == 12 { 12.0 } else { 5.0 }, &says, how);
    }
    out
}

/// The middle: the mark of the program whose day it is.
fn hub(day: Day, (cx, cy, r): (f64, f64, f64), unread: bool) -> String {
    let mark = day
        .program
        .and_then(|name| program(name, (cx, cy, r * 0.36)));
    if unread {
        return mark.unwrap_or_default();
    }
    match mark {
        Some(mark) => area(&circle(cx, cy, r * 0.42), NIGHT, "") + &mark,
        None => area(&circle(cx, cy, r * 0.2), NIGHT, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::figures::tests::words;

    const NOW_AT: u64 = 1_800_000_000;

    fn span(ago: u64, lasted: Option<u64>) -> Span {
        let from = NOW_AT - ago;
        Span {
            name: "Cofre".into(),
            from,
            to: lasted.map(|lasted| from + lasted),
            solved: lasted.is_some(),
            target: None,
        }
    }

    fn drawn(spans: &[Span], since: Option<u64>) -> String {
        let day = Day {
            now: NOW_AT,
            since,
            program: Some("vaultwarden"),
            spans,
        };
        paint(day, Frame::Wide, &words())
    }

    #[test]
    fn the_day_goes_round_to_now() {
        let day = Day {
            now: NOW_AT,
            since: None,
            program: None,
            spans: &[],
        };
        assert!((day.angle(NOW_AT) - 360.0).abs() < 1e-9);
        assert!((day.angle(NOW_AT - DAY / 4) - 270.0).abs() < 1e-9);
        assert!(day.angle(NOW_AT - 3 * DAY).abs() < 1e-9);
        // One that ended yesterday is not of this day; a short one is seen.
        assert_eq!(day.piece(&span(2 * DAY, Some(60))), None);
        let (from, to) = day.piece(&span(DAY / 2, Some(30))).unwrap();
        assert!(to - from >= LEAST - 0.01 && from < 180.0 && to > 180.0);
        let (from, to) = day.piece(&span(5, None)).unwrap();
        assert!(from >= 0.0 && to <= 360.0 && to > from, "{from} {to}");
    }

    #[test]
    fn what_failed_is_cut_out_and_what_was_not_read_is_hollow() {
        let calm = drawn(&[], None);
        assert!(!calm.contains(FLOOR) && !calm.contains("stroke-dasharray=\"6 7\""));
        assert!(calm.contains("/shell/logos/vaultwarden.svg") && calm.contains("há 6 h"));
        let solved = drawn(&[span(6 * 3600, Some(900))], None);
        assert!(
            solved.contains(FLOOR) && !solved.contains(LASTS),
            "over is no alarm"
        );
        assert!(drawn(&[span(900, None)], None).contains(LASTS));
        // Two hours are known: the rest of the day is not said to be good.
        let part = drawn(&[], Some(NOW_AT - 7200));
        assert!(part.contains("stroke-dasharray=\"6 7\"") && part.contains("clipPath"));
        let none = drawn(&[], Some(NOW_AT));
        assert!(none.contains("stroke-dasharray=\"6 7\"") && !none.contains("clipPath"));
        assert!(solved.len() < 12 * 1024, "{}", solved.len());
    }
}
