use super::super::tests::words;
use super::*;
use serde_json::json;

fn spots(value: serde_json::Value) -> Vec<Spot> {
    serde_json::from_value(value).unwrap()
}

/// A router, a switch, a wireless point, and what hangs from them.
fn lab() -> Vec<Spot> {
    spots(json!([
        { "id": "net:outside", "name": "Internet", "what": "outside" },
        { "id": "edge", "name": "edge", "what": "router", "to": "net:outside", "by": "cable",
          "address": "192.0.2.1" },
        { "id": "rack", "name": "rack", "what": "switch", "to": "edge", "by": "cable" },
        { "id": "hall", "name": "hall", "what": "wireless", "to": "edge", "by": "cable" },
        { "id": "alfa", "name": "alfa", "what": "machine", "to": "rack", "by": "cable",
          "label": "1 Gb", "address": "192.0.2.11",
          "runs": [{ "name": "<Photos>", "service": "photos", "state": "down" },
                   { "name": "Wiki", "service": "wiki" }],
          "target": { "kind": "machine", "machine": "alfa" } },
        { "id": "tv", "name": "tv", "what": "machine", "to": "hall", "by": "wireless" },
        { "id": "beta", "name": "beta", "what": "machine", "to": "edge", "state": "unknown" }
    ]))
}

/// The place of each control, `(x, y, width, height)`.
fn controls(drawn: &str) -> Vec<(String, [f64; 4])> {
    let (_, controls) = drawn.split_once(super::super::svg::CONTROLS).unwrap();
    let of = |tag: &str, name: &str| {
        let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
        Some(rest.split('"').next()?.to_string())
    };
    let tags = controls.split("<rect").skip(1);
    tags.map(|tag| {
        let place = ["x", "y", "width", "height"].map(|n| of(tag, n).unwrap().parse().unwrap());
        (of(tag, "aria-label").unwrap(), place)
    })
    .collect()
}

#[test]
fn every_thing_has_its_place_and_no_two_share_one() {
    for frame in [Frame::Phone, Frame::Wide] {
        let drawn = paint(&lab(), frame, &words());
        let (width, height) = frame.size();
        let things: Vec<_> = controls(&drawn)
            .into_iter()
            .filter(|(_, place)| place[3] > 40.0)
            .collect();
        assert_eq!(things.len(), lab().len());
        for (i, (name, a)) in things.iter().enumerate() {
            assert!(a[0] >= 0.0 && a[0] + a[2] <= f64::from(width), "{name}");
            assert!(a[1] >= 0.0 && a[1] + a[3] <= f64::from(height), "{name}");
            for (other, b) in &things[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{frame:?}: {name} over {other}");
            }
        }
    }
}

#[test]
fn a_part_opens_its_machine_its_service_or_its_row() {
    let drawn = paint(&lab(), Frame::Wide, &words());
    for wanted in [
        r#"data-open="machine:alfa""#,
        r#"data-open="service:photos""#,
        r#"data-open="part:2""#,
    ] {
        assert!(drawn.contains(wanted), "{wanted}");
    }
    assert!(!drawn.contains("<Photos>") && drawn.contains("&lt;Photos&gt;"));
    assert_eq!(drawn.matches(r#"tabindex="0""#).count(), 1);
}

#[test]
fn a_line_says_how_a_thing_is_joined_and_the_words_under_it_too() {
    let drawn = paint(&lab(), Frame::Wide, &words());
    for word in ["cabo", "Wi-Fi", "n\u{e3}o se sabe"] {
        assert!(drawn.contains(&format!(">{word}<")), "{word}: {drawn}");
    }
    // Without a wireless one, nothing says what its line means.
    let some: Vec<Spot> = lab().into_iter().filter(|one| one.id != "tv").collect();
    assert!(!paint(&some, Frame::Wide, &words()).contains(">Wi-Fi<"));
}

#[test]
fn a_thing_says_whether_its_place_is_measured_or_not_known() {
    let mut all = lab();
    all.iter_mut().find(|one| one.id == "alfa").unwrap().by = Some(Join::Measured);
    let drawn = paint(&all, Frame::Phone, &words());
    let said = |name: &str| {
        let mut all = controls(&drawn).into_iter().map(|(said, _)| said);
        all.find(|said| said.starts_with(name)).unwrap()
    };
    assert!(said("alfa").contains("ligado a rack (medido)"));
    assert!(said("beta").contains("ligado a edge (n\u{e3}o se sabe)"));
    assert!(!said("tv").contains('('), "it was told");
    assert!(drawn.contains(">medido<"));
}

#[test]
fn a_long_name_of_what_joins_the_others_takes_two_lines() {
    let mut all = lab();
    all[2].name = "Conmutador detectado".into();
    let drawn = paint(&all, Frame::Wide, &words());
    assert!(drawn.contains(">Conmutador<") && drawn.contains(">detectado<"));
    // One word alone is cut, and one that fits is left on its line.
    assert_eq!(two_lines("Conmutadordetectado", 12), None);
    assert_eq!(two_lines("Switch", 12), None);
    assert_eq!(
        two_lines("Ponto de jun\u{e7}\u{e3}o", 12),
        Some(("Ponto de", "jun\u{e7}\u{e3}o"))
    );
}

#[test]
fn a_long_list_makes_the_box_taller() {
    let mut many = lab();
    let one = many.pop().unwrap();
    many.extend((0..40).map(|i| Spot {
        id: format!("m{i}"),
        ..one.clone()
    }));
    let drawn = paint(&many, Frame::Wide, &words());
    let (_, size) = drawn.split_once("viewBox=\"0 0 824 ").unwrap();
    let tall: f64 = size.split('"').next().unwrap().parse().unwrap();
    let lowest = controls(&drawn).into_iter().map(|(_, at)| at[1] + at[3]);
    assert!(tall > 3000.0 && lowest.fold(0.0, f64::max) < tall);
}

/// A router, a switch and `count` machines: some on the switch with what
/// runs on them, the rest joined by nobody.
fn rack(count: usize) -> Vec<Spot> {
    let mut all = spots(json!([
        { "id": "net:outside", "name": "Internet", "what": "outside" },
        { "id": "edge", "name": "edge", "what": "router", "to": "net:outside", "by": "cable",
          "address": "192.0.2.1" },
        { "id": "rack", "name": "rack", "what": "switch", "to": "edge", "by": "cable" }
    ]));
    for i in 0..count {
        let on_switch = i < 3;
        all.push(Spot {
            id: format!("m{i}"),
            name: format!("machine-{i}"),
            what: What::Machine,
            to: Some(if on_switch { "rack" } else { "edge" }.to_string()),
            by: on_switch.then_some(Join::Cable),
            label: on_switch.then(|| "10 GbE".to_string()),
            address: Some(format!("192.0.2.{}", 10 + i)),
            count: None,
            state: None,
            runs: vec![Run {
                name: "Photos".to_string(),
                service: Some(format!("photos-{i}")),
                state: None,
                address: None,
            }],
            target: None,
        });
    }
    all
}

/// The height of the document `drawn`.
fn tall(drawn: &str, width: u32) -> f64 {
    let (_, size) = drawn
        .split_once(&format!("viewBox=\"0 0 {width} "))
        .unwrap();
    size.split('"').next().unwrap().parse().unwrap()
}

/// The cards of `drawn` that are machines: wider than what joins them.
fn machines(drawn: &str) -> Vec<[f64; 4]> {
    let all = controls(drawn).into_iter().map(|(_, place)| place);
    all.filter(|place| place[3] > 30.0 && place[2] >= 200.0)
        .collect()
}

#[test]
fn twelve_machines_are_all_in_sight_in_the_box_of_a_window() {
    // The box of the map in a window of 1440 by 900, of 1920 by 1080 and of 1280 by 800.
    for room in [(940, 680), (1420, 860), (780, 580)] {
        let drawn = paint_in(&rack(12), room, &words());
        assert!(
            (tall(&drawn, room.0) - f64::from(room.1)).abs() < 0.01,
            "{room:?}"
        );
        let things: Vec<_> = controls(&drawn)
            .into_iter()
            .filter(|(_, place)| place[3] > 30.0)
            .collect();
        assert_eq!(things.len(), 15, "{room:?}");
        for (i, (name, a)) in things.iter().enumerate() {
            assert!(
                a[0] >= 0.0 && a[0] + a[2] <= f64::from(room.0),
                "{room:?}: {name}"
            );
            assert!(
                a[1] >= 0.0 && a[1] + a[3] <= f64::from(room.1),
                "{room:?}: {name}"
            );
            for (other, b) in &things[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{room:?}: {name} over {other}");
            }
        }
        // One column: every machine starts at the same place.
        let cards = machines(&drawn);
        assert_eq!(cards.len(), 12);
        assert!(cards
            .iter()
            .all(|card| (card[0] - cards[0][0]).abs() < 0.01));
        // What joins them stands within the height in sight.
        let trunk = things.iter().filter(|(_, place)| place[2] < 200.0);
        assert_eq!(trunk.count(), 3);
    }
}

#[test]
fn no_word_of_a_map_in_a_box_is_under_twelve_units() {
    for count in [3, 12, 30] {
        let drawn = paint_in(&rack(count), (940, 680), &words());
        for (_, rest) in drawn.match_indices("font-size=\"").map(|(at, found)| {
            let rest = &drawn[at + found.len()..];
            (at, rest.split('"').next().unwrap())
        }) {
            let size: f64 = rest.parse().unwrap();
            assert!(size >= 12.0, "{count} machines: a text of {size}");
        }
    }
}

#[test]
fn more_machines_than_one_column_holds_stand_in_two_and_only_then_the_box_grows() {
    let drawn = paint_in(&rack(24), (940, 680), &words());
    assert!((tall(&drawn, 940) - 680.0).abs() < 0.01);
    let cards = machines(&drawn);
    assert_eq!(cards.len(), 24);
    let mut columns: Vec<i64> = cards.iter().map(|card| card[0].round() as i64).collect();
    columns.sort_unstable();
    columns.dedup();
    assert_eq!(columns.len(), 2, "{columns:?}");
    for (i, a) in cards.iter().enumerate() {
        assert!(a[0] >= 0.0 && a[0] + a[2] <= 940.0 && a[1] + a[3] <= 680.0);
        for b in &cards[i + 1..] {
            let apart = a[0] + a[2] <= b[0]
                || b[0] + b[2] <= a[0]
                || a[1] + a[3] <= b[1]
                || b[1] + b[3] <= a[1];
            assert!(apart, "{a:?} over {b:?}");
        }
    }
    // The line to a card of the second column goes round the first: it
    // comes down before its card.
    let mut paths = drawn.split(" d=\"").skip(1);
    assert!(
        paths.any(|path| path.split('"').next().unwrap().contains('V')),
        "no line goes round the first column"
    );
    // Beyond two columns of the shortest lines the box is taller, never wider.
    let many = paint_in(&rack(80), (940, 680), &words());
    assert!(tall(&many, 940) > 680.0);
    let lowest = machines(&many).into_iter().map(|at| at[1] + at[3]);
    assert!(lowest.fold(0.0, f64::max) < tall(&many, 940));
}
