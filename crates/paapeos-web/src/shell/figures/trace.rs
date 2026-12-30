//! A value over days, against a plan or within a range:
//! [`Figure::Trace`](paapeos_core::presentation::figure::Figure::Trace). Of
//! the days alone, a bar each, with up to three of them by their word.

use super::pieces::length;
use super::svg::{f2, line, sized, text, Anchor, Type, INK, NOW, SOFT};
use paapeos_core::presentation::figure::Figure;

const LIT: &str = "#ff3d63";
/// The box, the line the bars stand on and the room over them for words.
const BOX: (f64, f64) = (390.0, 216.0);
const FOOT: f64 = 186.0;
const HEAD: f64 = 62.0;
/// Between two rows of words over the bars.
const ROW: f64 = 18.0;
/// How large they are.
const SIZE: f64 = 13.0;

/// The bars of a figure that has only those; `None` for any other.
pub(super) fn paint(figure: &Figure) -> Option<String> {
    let Figure::Trace {
        points,
        plan,
        days,
        axis,
        named,
        ..
    } = figure
    else {
        return None;
    };
    if !points.is_empty() || !plan.is_empty() || days.is_empty() {
        return None;
    }
    let most = days.iter().flatten().copied().fold(1.0, f64::max);
    #[expect(clippy::cast_precision_loss, reason = "at most 92 days")]
    let step = BOX.0 / days.len() as f64;
    let top = |value: f64| FOOT - 6.0 - (FOOT - HEAD - 6.0) * (value / most).clamp(0.0, 1.0);
    let middle = |at: u16| (f64::from(at) + 0.5) * step;
    let (mut some, mut none, mut today) = (String::new(), String::new(), String::new());
    for (at, value) in (0_u16..).zip(days) {
        let x = f2(middle(at));
        // A day nobody read has no bar, and one with nothing a dot.
        match value {
            Some(value) if *value > 0.0 => {
                let bar = format!("M{x} {}V{}", f2(FOOT - 2.0), f2(top(*value)));
                let last = usize::from(at) + 1 == days.len();
                *(if last { &mut today } else { &mut some }) += &bar;
            }
            Some(_) => none += &format!("M{x} {}h.1", f2(FOOT - 3.0)),
            None => {}
        }
    }
    let wide = (step * 0.62).min(11.0);
    let round = r#"stroke-linecap="round""#;
    let mut out = line(
        &format!("M0 {FOOT}h{}", BOX.0),
        SOFT,
        1.0,
        r#"opacity=".5""#,
    );
    for (path, colour, width, more) in [
        (none, SOFT, 3.0, r#"stroke-linecap="round" opacity=".5""#),
        (some, LIT, wide, round),
        (today, NOW, wide, round),
    ] {
        if !path.is_empty() {
            out += &line(&path, colour, width, more);
        }
    }
    // From the newest back: a word another would lie on goes a row higher.
    let mut placed: Vec<(f64, f64, f64)> = Vec::new();
    let mut words: Vec<_> = named.iter().collect();
    words.sort_by_key(|one| std::cmp::Reverse(one.at));
    for one in words {
        let Some(Some(value)) = days.get(usize::from(one.at)) else {
            continue;
        };
        let (x, half) = (middle(one.at), length(&one.text, SIZE) / 2.0);
        let at = x.clamp(half, (BOX.0 - half).max(half));
        // Over every bar it would lie on, its own and those beside it.
        let under = (0_u16..).zip(days).filter_map(|(day, value)| {
            let near = (middle(day) - at).abs() < half + wide / 2.0;
            value.filter(|value| near && *value > 0.0).map(top)
        });
        let mut y = under.fold(top(*value), f64::min) - 20.0;
        while placed
            .iter()
            .any(|(px, py, ph)| (px - at).abs() < ph + half + 8.0 && (py - y).abs() < ROW)
        {
            y -= ROW;
        }
        y = y.max(12.0);
        placed.push((at, y, half));
        let stem = format!("M{} {}V{}", f2(x), f2(top(*value) - 9.0), f2(y + 5.0));
        out += &line(&stem, INK, 1.2, r#"opacity=".7""#);
        let how = Type {
            size: SIZE,
            name: true,
            ..Type::default()
        };
        out += &text(at, y, &one.text, how);
    }
    if let Some(labels) = axis.as_ref().map(|axis| &axis.labels) {
        let how = |anchor, colour| Type {
            anchor,
            colour,
            ..Type::default()
        };
        if let (Some(first), Some(last)) = (labels.first(), labels.last()) {
            out += &text(0.0, FOOT + 22.0, first, how(Anchor::Start, SOFT));
            out += &text(BOX.0, FOOT + 22.0, last, how(Anchor::End, NOW));
        }
    }
    Some(sized(BOX, &out, ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn days(named: serde_json::Value) -> Figure {
        let mut days = vec![0.0; 30];
        (days[4], days[27], days[29]) = (2.0, 1.0, 2.0);
        serde_json::from_value(json!({ "kind": "trace", "points": [], "days": days,
            "named": named, "axis": { "every": "day", "first": "2027-01-01",
            "labels": ["há 30 dias", "hoje"] } }))
        .unwrap()
    }

    #[test]
    fn a_bar_a_day_and_today_apart() {
        let drawn = paint(&days(json!([]))).unwrap();
        let of = |colour: &str, what: char| {
            let line = format!("stroke=\"{colour}\"");
            let found = drawn.split("<path ").find(|path| path.contains(&line));
            found.map_or(0, |path| path.matches(what).count())
        };
        assert_eq!((of(LIT, 'V'), of(NOW, 'V')), (2, 1), "{drawn}");
        assert!(drawn.contains(">hoje</text>") && drawn.contains(">há 30 dias</text>"));
        assert!(drawn.len() < 6 * 1024);
        // Against a plan it is another figure.
        let other = json!({ "kind": "trace", "points": [1.0], "days": [1.0] });
        assert_eq!(paint(&serde_json::from_value(other).unwrap()), None);
    }

    #[test]
    fn no_word_lies_on_another_or_leaves_the_box() {
        let named = json!([{ "at": 29, "text": "portal" }, { "at": 27, "text": "loja" },
            { "at": 4, "text": "notas" }]);
        let drawn = paint(&days(named)).unwrap();
        let places: Vec<(f64, f64)> = ["portal", "loja", "notas"]
            .map(|word| {
                let text = drawn
                    .split("<text ")
                    .find(|text| text.contains(word))
                    .unwrap();
                let read = |name: &str| {
                    let from = text.split_once(&format!("{name}=\"")).unwrap().1;
                    from.split_once('"').unwrap().0.parse::<f64>().unwrap()
                };
                (read("x"), read("y"))
            })
            .to_vec();
        assert!((places[0].1 - places[1].1).abs() >= ROW - 0.1, "{places:?}");
        assert!(
            places.iter().all(|(x, y)| *x < 390.0 && *y >= 12.0),
            "{places:?}"
        );
    }
}
