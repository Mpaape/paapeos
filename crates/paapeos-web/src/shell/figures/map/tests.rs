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
    for word in ["cabo", "Wi-Fi", "cabo n\u{e3}o informado"] {
        assert!(drawn.contains(&format!(">{word}<")), "{word}: {drawn}");
    }
    // Without a wireless one, nothing says what its line means.
    let some: Vec<Spot> = lab().into_iter().filter(|one| one.id != "tv").collect();
    assert!(!paint(&some, Frame::Wide, &words()).contains(">Wi-Fi<"));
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
