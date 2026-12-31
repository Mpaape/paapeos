use super::super::gauges::tests::{day, drawing, elements, measures, tags};
use super::super::tests::words;
use super::*;
use paapeos_core::model::Health;
use paapeos_core::presentation::ui::Target;

const SERVICES: [(&str, f64); 8] = [
    ("indexador", 5.9),
    ("banco", 3.1),
    ("fotos", 2.2),
    ("cofre", 1.1),
    ("painel", 0.9),
    ("cópias", 0.7),
    ("nomes", 0.6),
    ("agenda", 0.5),
];

fn parts(services: &[(&str, f64)]) -> Vec<Part> {
    services
        .iter()
        .map(|(name, size)| Part {
            name: (*name).into(),
            share: size / 16.0,
            value: Some(format!("{size:.1} GB").replace('.', ",")),
            state: (*name == "indexador").then_some(Health::Degraded),
            target: Some(Target::Machine {
                machine: "gama".into(),
                measure: None,
            }),
        })
        .collect()
}

fn memory(parts: Vec<Part>) -> Figure {
    Figure::Load {
        measure: "Memória".into(),
        unit: "%".into(),
        percent: Some(94.0),
        limit: Some(85.0),
        before: Some(71.0),
        parts,
        history: None,
        others: Vec::new(),
    }
}

fn past(points: Vec<Option<f64>>, full_in: Option<u32>) -> Figure {
    Figure::Load {
        measure: "Disco".into(),
        unit: "%".into(),
        percent: Some(63.0),
        limit: Some(90.0),
        before: Some(62.0),
        parts: Vec::new(),
        history: Some(History {
            every: 86_400,
            points,
            full_in,
        }),
        others: Vec::new(),
    }
}

fn month() -> Vec<Option<f64>> {
    (0..30)
        .map(|at| Some(41.0 + f64::from(at) * 0.75))
        .collect()
}

fn drawn(figure: &Figure) -> String {
    paint(figure, Frame::Phone, &words())
}

#[test]
fn the_parts_are_placed_once_for_the_same_values() {
    let all = parts(&SERVICES);
    let first = places(&all, 140.0);
    assert!(Arc::ptr_eq(&first, &places(&all, 140.0)));
    // By their values: another name is the same place, another size is not.
    let mut renamed = all.clone();
    renamed[0].name = "other".into();
    assert!(Arc::ptr_eq(&first, &places(&renamed, 140.0)));
    renamed[0].share *= 0.5;
    assert!(!Arc::ptr_eq(&first, &places(&renamed, 140.0)));
}

#[test]
fn a_part_is_as_large_as_its_share_and_clear_of_every_other() {
    let one = [("alone", 1.0)];
    let many: Vec<(&str, f64)> = (1..=12).map(|at| ("s", f64::from(at))).collect();
    for (services, r) in [
        (&SERVICES[..], 140.0),
        (&SERVICES[..], 214.0),
        (&one[..], 140.0),
        (&many[..], 140.0),
    ] {
        let found = places(&parts(services), r);
        assert_eq!(found.len(), services.len());
        for (at, (_, x, y, own)) in found.iter().enumerate() {
            assert!(x.hypot(*y) + own <= r - 7.0 + 0.01, "{x} {y} {own}");
            for (_, ox, oy, other) in &found[..at] {
                assert!((ox - x).hypot(oy - y) >= own + other + 5.0 - 0.01);
            }
        }
    }
    let found = places(&parts(&SERVICES), 140.0);
    let (first, second) = (found[0].3, found[1].3);
    assert!(((first / second).powi(2) - 5.9 / 3.1).abs() < 0.01);
    // Where the study draws the largest.
    assert!((found[0].1 - -42.0).abs() < 2.0 && (found[0].2 - -2.8).abs() < 2.0);
    assert!((first - 63.5).abs() < 2.0, "{first}");
}

#[test]
fn a_state_is_a_shape() {
    // Asked, and not read: hollow and dashed, no hand and no scale.
    let nothing = |parts| Figure::Load {
        measure: "Memória".into(),
        unit: "%".into(),
        percent: None,
        limit: Some(85.0),
        before: None,
        parts,
        history: None,
        others: Vec::new(),
    };
    let waiting = drawn(&nothing(Vec::new()));
    assert!(waiting.contains(r#"stroke-dasharray="6 6""#));
    assert!(!waiting.contains("<text") && !waiting.contains(NOW));
    assert!(!waiting.contains("#ff6b78"));
    // It stopped: the same place, with the mark, and nothing to press.
    let mut whole = parts(&[("gama", 16.0)]);
    whole[0].state = Some(Health::Down);
    let stopped = drawn(&nothing(whole));
    assert!(stopped.contains("#ff6b78") && !stopped.contains("role="));
    // What fills it is known, and not out of how much: lit, and no scale.
    let held = drawn(&nothing(parts(&SERVICES)));
    assert_eq!(held.matches(WALL).count(), SERVICES.len());
    assert!(!held.contains(NOW) && held.contains("role="));
    // No part known: whole, with its scale.
    let whole = drawn(&memory(Vec::new()));
    assert!(whole.contains(">50<") && !whole.contains(WALL));
    // One, and one that stopped among many.
    assert_eq!(
        drawn(&memory(parts(&SERVICES[..1]))).matches(WALL).count(),
        1
    );
    let mut some = parts(&SERVICES);
    some[2].state = Some(Health::Down);
    let some = drawn(&memory(some));
    assert_eq!(some.matches(WALL).count(), 7);
    assert!(some.contains("#ff6b78"));
    assert!(some.contains(r#"aria-label="fotos, 2,2 GB, parado""#));
}

#[test]
fn past_its_limit_the_scale_is_hatched() {
    let over = drawn(&memory(parts(&SERVICES)));
    assert_eq!(over.matches("url(#hach)").count(), 1);
    // The value of a day before is a light tick, and absent when not kept.
    let tick = r#"stroke-width="3" opacity=".45""#;
    assert!(over.contains(tick));
    let mut new = memory(parts(&SERVICES));
    if let Figure::Load {
        before, percent, ..
    } = &mut new
    {
        (*before, *percent) = (None, Some(60.0));
    }
    let new = drawn(&new);
    assert!(!new.contains(tick) && !new.contains("url(#hach)"));
}

#[test]
fn a_part_opens_its_row_and_the_rest_the_list() {
    let mut all = parts(&SERVICES);
    all[7].target = None;
    let svg = drawn(&memory(all));
    let controls = &svg[svg.find("alvos").unwrap()..];
    assert_eq!(controls.matches(r#"role="button""#).count(), 8);
    assert_eq!(controls.matches(r#"tabindex="0""#).count(), 1);
    assert!(controls.contains(r#"aria-label="indexador, 5,9 GB, pede atenção" data-open="part:0""#));
    assert!(controls.contains(r#"aria-label="agenda, 0,5 GB" data-open="list""#));
}

#[test]
fn a_store_that_fills_is_told_to_where_it_is_full() {
    let fills = drawn(&past(month(), Some(37)));
    let estimate = r#"stroke-dasharray="6 5""#;
    assert!(fills.contains(estimate));
    // What was takes the left part: the knob is at its end.
    let end = 55.0 + 280.0 * PAST;
    let knob = format!("M{} ", f2(end - 6.0));
    assert!(fills.contains(&knob), "{knob}");
    // It does not fill: no estimate, and the whole width is what was.
    let flat = drawn(&past(month(), None));
    assert!(!flat.contains(estimate) && flat.contains("M329 "));
    // A day nobody read is night, never a fall to nothing.
    let mut gap = month();
    gap[10..15].fill(None);
    let gap = drawn(&past(gap, None));
    let trace = gap.split(r#"stroke-width="1.6""#).next().unwrap();
    let trace = trace.rsplit("d=\"").next().unwrap();
    assert_eq!(trace.matches('M').count(), 2, "{trace}");
}

#[test]
fn beside_the_others_the_open_one_is_held() {
    let (measures, things) = (measures(), day());
    let svg = beside(&memory(parts(&SERVICES)), (&measures, &things, 2), &words());
    assert!(svg.contains(r#"viewBox="0 0 824 680""#));
    let controls = &svg[svg.find("alvos").unwrap()..];
    assert_eq!(controls.matches(r#"role="button""#).count(), 13);
    // One stop of Tab, on the open one.
    assert_eq!(controls.matches(r#"tabindex="0""#).count(), 1);
    assert!(controls.contains(r#"tabindex="0" aria-current="true" aria-label="gama: "#));
    assert!(drawing(&svg).contains(NOW));
    // The signs of the measures stand on the tapes, not twice.
    assert!(!drawing(&svg).contains("<rect"));
}

#[test]
fn it_is_small_and_a_new_reading_has_the_same_elements() {
    let day: Vec<_> = (0..96)
        .map(|at| Some(48.0 + f64::from(at) * 0.31))
        .collect();
    let many: Vec<(&str, f64)> = (0..12).map(|_| ("indexador", 1.3)).collect();
    for figure in [
        memory(parts(&SERVICES)),
        memory(parts(&many)),
        past(month(), Some(37)),
        past(day, None),
    ] {
        let svg = drawn(&figure);
        assert_eq!(svg, drawn(&figure));
        let size = drawing(&svg).len();
        assert!(size < 7 * 1024, "{size}");
        assert!(elements(drawing(&svg)) <= 80, "{}", elements(drawing(&svg)));
    }
    let mut later = parts(&SERVICES);
    later[1].share *= 1.02;
    let (now, later) = (drawn(&memory(parts(&SERVICES))), drawn(&memory(later)));
    assert_ne!(now, later);
    assert_eq!(tags(&now), tags(&later));
}

#[test]
fn an_icon_has_no_word_and_no_clip() {
    let svg = paint(&memory(parts(&SERVICES)), Frame::Mini, &words());
    assert!(!drawing(&svg).contains("<text") && !drawing(&svg).contains("clip"));
}

#[test]
fn a_long_part_name_wraps_whole_in_two_lines() {
    let svg = drawn(&memory(parts(&[("servidor-de-arquivos", 8.0)])));
    let picture = drawing(&svg);
    assert!(!picture.contains('\u{2026}'), "{picture}");
    let shown: String = picture
        .split("</text>")
        .filter_map(|part| part.rsplit('>').next())
        .filter(|part| !part.is_empty())
        .collect();
    assert!(shown.contains("servidor-de-arquivos"), "{picture}");
}

#[test]
fn what_had_no_hollow_of_its_own_is_called_the_others() {
    let mut all = parts(&SERVICES[..2]);
    all.push(Part {
        name: String::new(),
        share: 0.5,
        value: None,
        state: None,
        target: None,
    });
    let svg = drawn(&memory(all));
    assert!(drawing(&svg).contains(">outros<"), "{svg}");
}
