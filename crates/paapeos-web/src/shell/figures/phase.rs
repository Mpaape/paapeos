//! How much of a set is behind (ADR 88), as the phase of the moon: what is up
//! to date is lit, each that is behind is a mark on the dark side, the urgent
//! ones break the rim, and under it stands the job that brings one forward.

use super::gauges::cut;
use super::mark::{hatch, mark, State, STOP};
use super::svg::{
    area, circle, dark, document, f2, halo, line, lit, polar, ray, sector, text, Ids, Type, FLAT,
    INK, NOW, RIM, SOFT,
};
use super::Frame;
use paapeos_core::presentation::figure::{Figure, Job};

/// The most that are behind that are counted out on the dark side, and the
/// most urgent ones on its rim.
const COUNTED: u32 = 40;
const URGENT: u32 = 8;

pub(super) fn paint(figure: &Figure, frame: Frame) -> String {
    let Figure::Phase {
        total,
        behind,
        urgent,
        job,
    } = figure
    else {
        return document(frame, "", "");
    };
    let (cx, cy, whole) = frame.place();
    let (cy, r) = if job.is_some() {
        (cy - whole * 0.28, whole * 0.86)
    } else {
        (cy - whole * 0.06, whole * 0.92)
    };
    let mut ids = Ids::default();
    let mut out = halo(cx, cy, r, 0.8);
    out += &dark(&mut ids, (cx, cy, r), 0.14);
    let late = f64::from(*behind) / f64::from((*total).max(1));
    out += &lit(&mut ids, (cx, cy, r), Some(&side((cx, cy, r), late)), 1.0);
    out += &line(&circle(cx, cy, r), RIM, 2.0, "");
    // The scale round it.
    let ticks = |long: f64, which: &dyn Fn(u32) -> bool| -> String {
        (0..72)
            .filter(|at| which(*at))
            .map(|at| ray(cx, cy, r + 9.0, r + long, f64::from(at) * 5.0))
            .collect()
    };
    out += &line(
        &ticks(14.0, &|at| at % 6 != 0),
        RIM,
        1.2,
        r#"opacity=".35""#,
    );
    out += &line(&ticks(19.0, &|at| at % 6 == 0), RIM, 1.4, r#"opacity=".7""#);
    let counted = (*behind).min(COUNTED);
    let marks: String = (0..counted)
        .map(|at| 200.0 + 140.0 * (f64::from(at) + 0.5) / f64::from(counted))
        .map(|angle| ray(cx, cy, r - 15.0, r - 6.0, angle))
        .collect();
    if !marks.is_empty() {
        out += &line(&marks, RIM, 2.2, r#"stroke-linecap="round" opacity=".75""#);
    }
    let most = (*urgent).min(URGENT);
    if most > 0 {
        let first = 270.0 - f64::from(most - 1) * 5.0;
        let rim: String = (0..most)
            .map(|at| first + f64::from(at) * 10.0)
            .map(|at| sector(cx, cy, r + 6.0, r + 20.0, at - 3.6, at + 3.6))
            .collect();
        out += &hatch(&rim);
        let (x, y) = polar(cx, cy, r + 36.0, 270.0);
        out += &mark(x, y, State::Attention, 10.0);
    }
    if let Some(job) = job {
        out += &steps(job, frame);
    }
    document(frame, &out, "")
}

/// The part of the moon at (`cx`, `cy`) that is up to date when `late` of it,
/// from 0 to 1, is not.
fn side((cx, cy, r): (f64, f64, f64), late: f64) -> String {
    if late <= 0.0 {
        return circle(cx, cy, r);
    }
    let edge = 1.0 - 2.0 * late.min(1.0);
    format!(
        "M{x} {}A{r} {r} 0 0 1 {x} {}A{} {r} 0 0 {} {x} {}z",
        f2(cy - r),
        f2(cy + r),
        f2((r * edge.abs()).max(0.01)),
        u8::from(edge > 0.0),
        f2(cy - r),
        x = f2(cx),
        r = f2(r),
    )
}

/// The steps of the job, those that are done joined by a line, and where it
/// is; the mark of what stopped where it failed.
fn steps(job: &Job, frame: Frame) -> String {
    let (cx, cy, whole) = frame.place();
    let y = cy + whole * 1.24;
    let how = |size, colour, name| Type {
        size,
        colour,
        name,
        ..Type::default()
    };
    let mut out = text(cx, y - 22.0, &cut(&job.name, 44), how(13.5, INK, true));
    #[expect(clippy::cast_precision_loss, reason = "at most eight steps")]
    let gap = whole * 2.0 / job.steps.len().saturating_sub(1).max(1) as f64;
    let mut x = if job.steps.len() < 2 { cx } else { cx - whole };
    let (mut gone, mut left) = (String::new(), String::new());
    let (mut done, mut to_come, mut marks, mut names) =
        (String::new(), String::new(), String::new(), String::new());
    for (at, step) in job.steps.iter().enumerate() {
        let (before, now) = (at < job.at as usize, at == job.at as usize);
        if at > 0 {
            let path = format!("M{} {}H{}", f2(x - gap + 9.0), f2(y), f2(x - 9.0));
            if before || now {
                gone += &path;
            } else {
                left += &path;
            }
        }
        if now && job.failed {
            marks += &mark(x, y, State::Stopped, 9.0);
        } else if now {
            let edge = format!(r#"stroke="{NOW}" stroke-width="2""#);
            marks += &area(&circle(x, y, 8.0), FLAT, &edge);
        } else if before {
            done += &circle(x, y, 4.5);
        } else {
            to_come += &circle(x, y, 4.5);
        }
        let colour = match now {
            true if job.failed => STOP,
            true => INK,
            false => SOFT,
        };
        names += &text(x, y + 25.0, &cut(step, 12), how(12.5, colour, now));
        x += gap;
    }
    for (path, colour, more) in [
        (&gone, INK, ""),
        (&left, SOFT, r#"stroke-dasharray="2 5""#),
        (&to_come, SOFT, ""),
    ] {
        if !path.is_empty() {
            out += &line(path, colour, 1.6, more);
        }
    }
    if !done.is_empty() {
        out += &area(&done, INK, "");
    }
    out + &marks + &names
}

#[cfg(test)]
mod tests {
    use super::super::gauges::tests::{drawing, elements, tags};
    use super::*;

    fn set(behind: u32, urgent: u32, job: Option<Job>) -> Figure {
        Figure::Phase {
            total: 28,
            behind,
            urgent,
            job,
        }
    }

    fn job(at: u32, failed: bool) -> Job {
        Job {
            name: "gateway · 1.21.3 \u{2192} 1.21.4".into(),
            steps: ["verificar", "copiar", "aplicar", "conferir"]
                .map(String::from)
                .into(),
            at,
            failed,
        }
    }

    fn drawn(figure: &Figure) -> String {
        paint(figure, Frame::Phone)
    }

    #[test]
    fn what_is_up_to_date_is_lit() {
        // All of it: the whole moon, and nothing on its rim.
        let calm = drawn(&set(0, 0, None));
        assert_eq!(calm.matches(r#"clip-rule="evenodd""#).count(), 2);
        assert!(!calm.contains("url(#hach)"));
        // Half: the edge is a line through the middle.
        let half = side((100.0, 100.0, 50.0), 0.5);
        assert!(half.contains("A0.01 50 "), "{half}");
        // More than half behind: the lit part is a crescent.
        assert!(side((100.0, 100.0, 50.0), 0.9).contains("A40 50 0 0 0 "));
        assert!(side((100.0, 100.0, 50.0), 0.1).contains("A40 50 0 0 1 "));
        assert!(!side((0.0, 0.0, 5.0), 1.0).contains("NaN"));
    }

    #[test]
    fn the_urgent_ones_break_the_rim_and_a_job_has_its_steps() {
        let svg = drawn(&set(9, 2, Some(job(2, false))));
        let drawing = drawing(&svg);
        assert_eq!(drawing.matches("url(#hach)").count(), 1);
        for step in ["verificar", "copiar", "aplicar", "conferir"] {
            assert!(drawing.contains(&format!(">{step}<")), "{step}");
        }
        assert!(drawing.contains("gateway"));
        assert!(!drawing.contains(STOP));
        assert!(drawn(&set(9, 2, Some(job(2, true)))).contains(STOP));
        assert!(elements(drawing) < 40 && drawing.len() < 8 * 1024);
        // One more that is behind moves the edge, not the elements.
        let later = drawn(&set(10, 2, Some(job(2, false))));
        assert_eq!(tags(&svg), tags(&later));
    }

    #[test]
    fn a_job_at_any_step_or_without_one_is_drawn() {
        for at in 0..=4 {
            assert!(!drawn(&set(9, 0, Some(job(at, false)))).contains("NaN"));
        }
        let mut none = job(0, false);
        none.steps.clear();
        assert!(!drawn(&set(9, 0, Some(none))).contains("inf"));
    }
}
