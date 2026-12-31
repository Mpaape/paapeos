//! What a pool is committed to (ADR 88): a ring as long as all it offers, an
//! arc for each that offers it, lit as far as it is given out; in the middle
//! how many jobs run, and a hollow dot for each that waits.

use super::gauges::labels;
use super::svg::{
    arc, area, circle, dark, document, halo, line, lit, polar, sector, text, Anchor, Ids, Type,
    INK, NIGHT, NOW, RIM, SOFT,
};
use super::{Frame, Words};
use paapeos_core::presentation::figure::{Figure, Provider, Running};
use paapeos_core::presentation::format;

/// Past this many providers only the ring says them, and the list.
const NAMED: usize = 10;
/// The most that wait that are counted out in the middle.
const DOTS: u32 = 6;

/// How much of what `provider` offers is given out, from 0 to 1; `None` when
/// nobody said.
fn given(provider: &Provider) -> Option<f64> {
    let used = provider.amount - provider.free?;
    (provider.amount > 0.0).then(|| (used / provider.amount).clamp(0.0, 1.0))
}

pub(super) fn paint(figure: &Figure, frame: Frame, words: &Words) -> String {
    let Figure::Queue {
        running,
        waiting,
        providers,
        ..
    } = figure
    else {
        return document(frame, "", "");
    };
    let (cx, cy, whole) = frame.place();
    let cy = cy - whole * 0.06;
    let named = providers.len() <= NAMED;
    let r = if named { whole * 0.8 } else { whole * 0.96 };
    let hub = r * 0.7;
    let mut out = halo(cx, cy, r * 0.9, 0.8);
    let mut ids = Ids::default();
    out += &dark(&mut ids, (cx, cy, r), 0.12);
    out += &area(&circle(cx, cy, hub), NIGHT, r#"opacity=".35""#);

    let all: f64 = providers.iter().map(|one| one.amount).sum();
    let gap = if providers.len() == 1 {
        0.0
    } else {
        (120.0 / providers.len().max(1) as f64).min(3.4)
    };
    let mut at = 0.0;
    let (mut used, mut rims, mut closed, mut cuts) =
        (String::new(), String::new(), String::new(), String::new());
    let mut anchors = Vec::new();
    for one in providers {
        let long = if all > 0.0 {
            360.0 * one.amount / all
        } else {
            360.0 / providers.len() as f64
        };
        let (from, to) = (at + gap / 2.0, (at + long - gap / 2.0).max(at + gap / 2.0));
        cuts += &sector(cx, cy, hub, r + 1.0, from - gap, from);
        if one.accepting {
            rims += &arc(cx, cy, r + 5.0, from, to.min(from + 359.9));
        } else {
            closed += &sector(
                cx,
                cy,
                hub + 2.0,
                r - 1.0,
                from + 0.6,
                (to - 0.6).max(from + 0.7),
            );
        }
        if let Some(share) = given(one).filter(|share| *share > 0.0) {
            used += &sector(cx, cy, hub, r, from, from + (to - from) * share);
        }
        anchors.push(f64::midpoint(from, to));
        at += long;
    }
    if !closed.is_empty() {
        out += &area(&closed, NIGHT, r#"opacity=".5""#);
    }
    out += &lit(&mut ids, (cx, cy, r), Some(&used), 1.0);
    if providers.len() > 1 {
        out += &area(&cuts, NIGHT, "");
    }
    if !rims.is_empty() {
        out += &line(&rims, RIM, 2.0, "");
    }
    if !closed.is_empty() {
        out += &line(&closed, SOFT, 1.4, r#"stroke-dasharray="4 5""#);
    }
    out += &middle((cx, cy, hub), running, *waiting, words);
    if named {
        out += &names(providers, &anchors, (cx, cy, r), frame, words);
    }
    document(frame, &out, "")
}

/// How many run, and who waits.
fn middle((x, y, r): (f64, f64, f64), running: &[Running], waiting: u32, words: &Words) -> String {
    let how = |size, colour, name| Type {
        size,
        colour,
        name,
        ..Type::default()
    };
    let label = words.t("figure.running");
    let mut out = text(x, y - r * 0.44, label, how(12.5, SOFT, false));
    let count = running.len().to_string();
    let up = if waiting == 0 { 18.0 } else { 9.0 };
    out += &text(x, y + up, &count, how(50.0, INK, true));
    if waiting > 0 {
        let dots = waiting.min(DOTS);
        let first = x - f64::from(dots - 1) * 10.0;
        let dots: String = (0..dots)
            .map(|at| circle(first + f64::from(at) * 20.0, y + r * 0.36, 6.5))
            .collect();
        out += &line(&dots, NOW, 1.8, "");
        let said = words
            .t("figure.waiting")
            .replace("{count}", &waiting.to_string());
        out += &text(x, y + r * 0.36 + 25.0, &said, how(12.5, SOFT, false));
    }
    out
}

/// Each that offers, by its name and what of it is free, outside the ring.
fn names(
    providers: &[Provider],
    angles: &[f64],
    (cx, cy, r): (f64, f64, f64),
    frame: Frame,
    words: &Words,
) -> String {
    const CHAR: f64 = 8.4;
    let wide = f64::from(frame.size().0);
    let away = r + 17.0;
    let side = |angle: f64| {
        let sin = angle.to_radians().sin();
        match sin {
            sin if sin > 0.35 => Anchor::Start,
            sin if sin < -0.35 => Anchor::End,
            _ => Anchor::Middle,
        }
    };
    let room = |angle: f64| {
        let (x, _) = polar(cx, cy, away, angle);
        match side(angle) {
            Anchor::Start => wide - 4.0 - x,
            Anchor::End => x - 4.0,
            Anchor::Middle => 2.0 * (x - 4.0).min(wide - 4.0 - x),
        }
    };
    let fits = |angle: f64, wide: f64| (room(angle) / wide).max(3.0) as usize;
    let short = labels(
        &providers
            .iter()
            .zip(angles)
            .map(|(one, angle)| (one.name.as_str(), fits(*angle, CHAR).min(18)))
            .collect::<Vec<_>>(),
    );
    let mut out = String::new();
    for ((one, angle), lines) in providers.iter().zip(angles).zip(short) {
        let (x, y) = polar(cx, cy, away, *angle);
        let cos = angle.to_radians().cos();
        let anchor = side(*angle);
        // Both lines on one side of the ring at the top and at the foot.
        let y = match cos {
            cos if cos > 0.5 => y - 16.0,
            cos if cos < -0.5 => y + 11.0,
            _ => y - 1.0,
        };
        let available = room(*angle);
        let widest = lines
            .iter()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(1);
        let size = if widest as f64 * CHAR > available {
            14.0 * available / (widest as f64 * CHAR)
        } else {
            14.0
        };
        let colour = if one.accepting { INK } else { SOFT };
        let how = |size, colour, name| Type {
            size,
            anchor,
            colour,
            name,
            ..Type::default()
        };
        let step = size * 1.05;
        let top = cos > 0.0;
        let note_y = if lines.len() > 1 && !top {
            y + step + 15.0
        } else {
            y + 15.0
        };
        if lines.len() < 2 {
            out += &text(x, y, &lines[0], how(size, colour, true));
        } else if top {
            out += &text(x, y - step, &lines[0], how(size, colour, true));
            out += &text(x, y, &lines[1], how(size, colour, true));
        } else {
            out += &text(x, y, &lines[0], how(size, colour, true));
            out += &text(x, y + step, &lines[1], how(size, colour, true));
        }
        let note = match one.free {
            _ if !one.accepting => words.t("figure.closed").to_string(),
            Some(free) => words
                .t("figure.free_of")
                .replace("{free}", &format::number(words.lang, free))
                .replace("{total}", &format::number(words.lang, one.amount)),
            None => format::number(words.lang, one.amount),
        };
        let note_size = {
            let wide = note.chars().count() as f64 * 12.0 * 0.56;
            if wide > available && wide > 0.0 {
                12.0 * available / wide
            } else {
                12.0
            }
        };
        out += &text(x, note_y, &note, how(note_size, SOFT, false));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::gauges::tests::{drawing, elements, tags};
    use super::super::tests::words;
    use super::*;

    fn pool(offers: &[(&str, f64, Option<f64>, bool)], running: usize, waiting: u32) -> Figure {
        let providers: Vec<_> = offers
            .iter()
            .map(|(name, amount, free, accepting)| Provider {
                name: (*name).into(),
                amount: *amount,
                free: *free,
                accepting: *accepting,
            })
            .collect();
        Figure::Queue {
            capacity: providers.iter().map(|one| one.amount).sum(),
            running: (0..running)
                .map(|at| Running {
                    name: format!("tarefa {at}"),
                    amount: 2.0,
                })
                .collect(),
            waiting,
            done: 5,
            failed: 1,
            providers,
        }
    }

    const DAY: [(&str, f64, Option<f64>, bool); 5] = [
        ("delta", 16.0, Some(14.0), true),
        ("alfa", 4.0, Some(2.0), true),
        ("beta", 4.0, Some(4.0), true),
        ("gama", 4.0, Some(3.0), true),
        ("eco", 3.0, Some(3.0), false),
    ];

    fn drawn(figure: &Figure) -> String {
        paint(figure, Frame::Phone, &words())
    }

    #[test]
    fn a_provider_is_lit_as_far_as_it_is_given_out() {
        let svg = drawn(&pool(&DAY, 2, 3));
        let drawing = drawing(&svg);
        for said in [
            ">delta<",
            ">eco<",
            ">2<",
            ">em execução<",
            ">3 na fila<",
            ">14 de 16<",
        ] {
            assert!(drawing.contains(said), "{said}: {drawing}");
        }
        // The one that takes no work is hollow, and says so.
        assert!(drawing.contains(r#"stroke-dasharray="4 5""#));
        assert!(drawing.contains(">fechada<"), "{drawing}");
        assert!(elements(drawing) < 60 && svg.len() < 12 * 1024);
        // Another reading of the same pool is the same elements.
        let mut later = DAY;
        later[0].2 = Some(9.0);
        assert_eq!(tags(&svg), tags(&drawn(&pool(&later, 3, 3))));
    }

    #[test]
    fn one_provider_many_and_one_that_says_nothing_are_drawn() {
        let one = drawn(&pool(&[("alfa", 8.0, Some(2.0), true)], 1, 0));
        assert!(!one.contains("NaN") && !one.contains("na fila"));
        let many: Vec<_> = (0..24).map(|_| ("m", 2.0, None, true)).collect();
        let many = drawn(&pool(&many, 0, 40));
        assert!(many.len() < 12 * 1024 && elements(&many) < 150);
        // Nobody said what is free: nothing is lit.
        assert!(many.contains(r#"<path d="" clip-rule"#));
        let nothing = drawn(&pool(&[("alfa", 0.0, Some(0.0), true)], 0, 0));
        assert!(!nothing.contains("NaN") && !nothing.contains("inf"));
    }

    #[test]
    fn a_name_and_its_note_stay_in_the_box() {
        let long: Vec<_> = (0..10)
            .map(|at| {
                (
                    ["node-abc-00", "node-abc-01", "node-abc-02"][at % 3],
                    4.0,
                    Some(2.0),
                    true,
                )
            })
            .collect();
        for count in 1..=10 {
            let svg = drawn(&pool(&long[..count], 1, 1));
            for name in drawing(&svg).split("<text ").skip(1) {
                let value = |key: &str| name.split(key).nth(1).unwrap().split('"').next().unwrap();
                let x: f64 = value("x=\"").parse().unwrap();
                let size: f64 = value("font-size=\"").parse().unwrap();
                let words = name.split('>').nth(1).unwrap().split('<').next().unwrap();
                let wide = words.chars().count() as f64 * size * 0.55;
                let (from, to) = match value("text-anchor=\"") {
                    "start" => (x, x + wide),
                    "end" => (x - wide, x),
                    _ => (x - wide / 2.0, x + wide / 2.0),
                };
                assert!(from >= -1.0 && to <= 391.0, "{count} {words}: {from} {to}");
            }
        }
    }

    #[test]
    fn a_long_provider_name_wraps_whole() {
        let names = [
            "node-800-01",
            "node-800-02",
            "node-800-03",
            "node-800-04",
            "node-800-05",
            "node-800-06",
            "node-800-07",
            "node-800-08",
        ];
        let offers: Vec<_> = names
            .iter()
            .map(|name| (*name, 4.0, Some(2.0), true))
            .collect();
        let svg = drawn(&pool(&offers, 1, 1));
        let picture = drawing(&svg);
        assert!(!picture.contains('\u{2026}'), "{picture}");
        let shown: String = picture
            .split("</text>")
            .filter_map(|part| part.rsplit('>').next())
            .collect();
        for name in names {
            assert!(shown.contains(name), "{name}: {picture}");
        }
    }
}
