use super::*;
use crate::presentation::ui::{Cell, Meter, Series, SeriesKind};
use serde_json::{json, Value};

/// One figure of each kind, in the JSON of ADR 88.
fn every_kind() -> Vec<Value> {
    let infra = json!({ "kind": "module", "module": "infra" });
    vec![
        json!({ "kind": "gauges", "measures": ["Processor", "Memory", "Disk"], "things": [
            { "name": "gama", "state": "degraded", "target": infra, "values": [
                { "percent": 57.0, "limit": 90.0 }, { "percent": 94.0, "limit": 85.0 }, null ] },
            { "name": "alfa", "values": [{ "percent": 38.0 }, null, null] } ] }),
        json!({ "kind": "load", "measure": "Memory", "unit": "%", "percent": 94.0, "limit": 85.0,
            "before": 71.0,
            "parts": [{ "name": "index", "share": 0.4, "value": "5.9 GB", "state": "degraded",
                        "target": infra }],
            "others": [{ "id": "disk", "name": "Disk", "percent": 63.0, "limit": 90.0 }] }),
        json!({ "kind": "load", "measure": "Disk", "unit": "%", "percent": 63.0,
            "history": { "every": 86400, "points": [41.0, null, 63.0], "full_in": 37 } }),
        json!({ "kind": "links",
            "nodes": [{ "id": "out", "name": "internet", "role": "outside" },
                      { "id": "m", "name": "machines", "role": "machine", "count": 4,
                        "state": "down" }],
            "links": [{ "from": "out", "to": "m", "rate": 4e6, "state": "up" }],
            "received": [1.0, null], "sent": [2.0], "disagree": ["m"] }),
        json!({ "kind": "map", "spots": [
            { "id": "edge", "name": "edge", "what": "router" },
            { "id": "gama", "name": "gama", "what": "machine", "to": "edge", "by": "cable",
              "label": "1 Gb", "address": "192.0.2.13", "count": 2, "state": "down",
              "runs": [{ "name": "Photos", "service": "photos", "state": "down" }],
              "target": infra }] }),
        json!({ "kind": "store",
            "pools": [{ "name": "main", "capacity": 29_000, "limit": 85.0, "before": 66.0,
                        "parts": [{ "name": "Media", "bytes": 12_400 }], "state": "up" }],
            "devices": [{ "machine": "gama",
                          "devices": [{ "life": 0.7 }, { "state": "degraded", "life": 0.12 }] }] }),
        json!({ "kind": "day", "now": 1_800_000_000, "since": 1_799_940_000, "program": "vault", "slots": [14.0, null], "spans": [
            { "name": "Panel", "from": 1_799_950_000, "to": 1_799_951_620, "solved": true },
            { "name": "Photos", "from": 1_799_986_800, "solved": false, "target": infra }] }),
        json!({ "kind": "reach", "refused": [3, 0, 9], "things": [
            { "name": "panel", "reach": "outside", "declared": false, "measured": true,
              "target": infra },
            { "name": "vault", "reach": "server", "declared": true, "measured": false },
            { "name": "files", "reach": "vpn", "within": "network", "declared": false,
              "measured": true }] }),
        json!({ "kind": "playing", "title": "Low Tide", "picture": "/api/v1/x", "where": "TV",
            "position": 0.58, "left": 48,
            "arriving": [{ "title": "Line 9", "picture": "/api/v1/y", "share": 0.72 }] }),
        json!({ "kind": "phase", "total": 47, "behind": 9, "urgent": 2,
            "job": { "name": "beta", "steps": ["Download", "Apply"], "at": 1, "failed": false } }),
        json!({ "kind": "tasks", "tasks": [
            { "name": "Read", "share": 0.6, "value": "9 of 15 min", "mark": "active" }],
            "week": [[1.0, 0.4], null] }),
        json!({ "kind": "trace", "points": [4000.0, 3960.0, null], "plan": [4000.0, 3870.0, 3740.0],
            "range": [71.6, 73.6], "target": 72.0, "days": [40.0, 25.0, null], "whole": 4000.0,
            "axis": { "every": "day", "first": "2027-01-01", "labels": [] },
            "named": [{ "at": 1, "text": "Rent" }], "over": "Leisure" }),
        json!({ "kind": "workers", "workers": [
            { "name": "Builder", "step": 1, "steps": 4, "waits": false },
            { "name": "Reviewer", "state": "degraded", "waits": true, "note": "Reads changes",
              "value": "1 of 2 up", "opens": true }] }),
        json!({ "kind": "queue", "capacity": 29.0, "waiting": 2, "done": 5, "failed": 0,
            "running": [{ "name": "copy", "amount": 2.5 }],
            "providers": [{ "name": "alfa", "amount": 8.0, "free": 5.5, "accepting": true }] }),
        json!({ "kind": "decks", "decks": [{ "name": "Networks", "due": 8, "done": 5 }],
            "ahead": [38, 22] }),
        json!({ "kind": "board", "steps": ["To do", "In progress", "Done"], "things": [
            { "name": "ana/site", "note": "0.4", "counts": [6, 3, 12], "waiting": 2, "failing": 1,
              "target": infra },
            { "name": "ana/lab", "counts": [0, 0, 0], "waiting": 0, "failing": 0,
              "state": "unknown" }] }),
    ]
}

#[test]
fn figure_round_trips_and_is_additive() {
    let mut kinds = Vec::new();
    for written in every_kind() {
        let block = json!({ "type": "figure", "summary": "s", "figure": written });
        let read: Block = serde_json::from_value(block.clone()).unwrap();
        let Block::Figure { figure, .. } = &read else {
            panic!("{block}")
        };
        assert_ne!(*figure, Figure::Unknown, "{written}");
        assert_eq!(serde_json::to_value(&read).unwrap(), block);
        // What is within the limits is not touched.
        assert_eq!(figure.clone().block("s"), read);
        kinds.push(written["kind"].as_str().unwrap().to_string());
    }
    kinds.dedup();
    assert_eq!(kinds.len(), 15);
    // What a newer server says is no error.
    let newer = json!({ "type": "figure", "summary": "s", "figure": { "kind": "x", "y": [1] } });
    assert!(matches!(
        serde_json::from_value::<Block>(newer).unwrap(),
        Block::Figure {
            figure: Figure::Unknown,
            ..
        }
    ));
    // The members added to older pieces are not in the JSON when absent, so
    // no screen of before changes, and are read when they are there.
    let meter = json!({ "label": "CPU", "percent": 40.0 });
    let read: Meter = serde_json::from_value(meter.clone()).unwrap();
    assert_eq!((read.limit, read.usual), (None, None));
    assert_eq!(serde_json::to_value(read).unwrap(), meter);
    let cell = json!({ "type": "meter", "percent": 40.0, "label": "CPU" });
    let read: Cell = serde_json::from_value(cell.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), cell);
    let series = json!({ "label": "a", "points": [1.0] });
    let read: Series = serde_json::from_value(series.clone()).unwrap();
    assert_eq!(read.kind, SeriesKind::Measured);
    assert_eq!(serde_json::to_value(read).unwrap(), series);
    let chart = json!({ "type": "chart", "title": "", "note": null, "unit": "", "style": "line",
        "start": 0, "step": 1, "series": [], "summary": "s" });
    let read: Block = serde_json::from_value(chart.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), chart);
    let mut said = chart;
    said["series"] = json!([{ "label": "a", "points": [], "kind": "plan" }]);
    said["range"] = json!([1.0, 2.0]);
    said["named"] = json!([{ "at": 0, "text": "Rent" }]);
    let read: Block = serde_json::from_value(said.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), said);
    let newer: SeriesKind = serde_json::from_str("\"guess\"").unwrap();
    assert_eq!(newer, SeriesKind::Unknown);
}

#[test]
fn a_share_a_percent_and_a_name_are_cut_to_their_limits() {
    let thing = |percent| Gauged {
        name: "a\u{202E}b\u{7}".repeat(100),
        state: None,
        target: None,
        values: vec![
            Some(Reading {
                percent,
                limit: Some(f64::NAN),
            });
            6
        ],
    };
    let Figure::Gauges { measures, things } = (Figure::Gauges {
        measures: vec!["m".into(); 9],
        things: [f64::INFINITY, -3.0, 5000.0]
            .into_iter()
            .cycle()
            .map(thing)
            .take(90)
            .collect(),
    })
    .clean() else {
        panic!("gauges")
    };
    assert_eq!((measures.len(), things.len()), (MEASURES_MAX, THINGS_MAX));
    assert!(things[0].name.len() <= NAME_MAX_BYTES && things[0].name.ends_with('…'));
    assert!(things[0].name.starts_with("ab "), "{}", things[0].name);
    assert_eq!(things[0].values, [None; 4]);
    let read = |thing: &Gauged| thing.values[0].map(|value| (value.percent, value.limit));
    assert_eq!(read(&things[1]), Some((0.0, None)));
    assert_eq!(read(&things[2]), Some((999.0, None)));
}

#[test]
fn the_smallest_parts_past_the_limit_are_one() {
    let part = |share| Part {
        name: "p".into(),
        share,
        value: None,
        state: None,
        target: None,
    };
    let mut parts: Vec<Part> = (0..14).map(|_| part(0.05)).collect();
    parts.push(part(0.3));
    let figure = Figure::Load {
        measure: "Memory".into(),
        unit: "%".into(),
        percent: Some(90.0),
        limit: None,
        before: None,
        parts,
        history: None,
        others: Vec::new(),
    };
    let Figure::Load { parts, .. } = figure.clean() else {
        panic!("load")
    };
    assert_eq!(parts.len(), PARTS_MAX + 1);
    assert!((parts[0].share - 0.3).abs() < 1e-9);
    let rest = &parts[PARTS_MAX];
    assert_eq!(rest.name, "");
    assert!((rest.share - 0.15).abs() < 1e-9, "{}", rest.share);
}

#[test]
fn a_path_to_nowhere_a_picture_of_another_site_and_an_old_point_are_dropped() {
    let node = |id: usize| Node {
        id: id.to_string(),
        name: "n".into(),
        role: Role::Machine,
        count: None,
        state: None,
    };
    let link = |to: usize| Link {
        from: "0".into(),
        to: to.to_string(),
        rate: Some(-1.0),
        state: None,
    };
    let Figure::Links {
        nodes,
        links,
        received,
        disagree,
        ..
    } = (Figure::Links {
        nodes: (0..20).map(node).collect(),
        links: vec![link(3), link(15)],
        received: (0..90).map(|i| Some(f64::from(i))).collect(),
        sent: Vec::new(),
        disagree: vec!["3".into(), "15".into()],
    })
    .clean()
    else {
        panic!("links")
    };
    assert_eq!((nodes.len(), links.len()), (NODES_MAX, 1));
    assert_eq!(links[0].rate, Some(0.0));
    assert_eq!((received.len(), received[0]), (RATES_MAX, Some(30.0)));
    assert_eq!(disagree, ["3"]);

    let playing = Figure::Playing {
        title: Some("a".into()),
        picture: Some("//example.org/a.png".into()),
        place: None,
        position: Some(3.0),
        left: None,
        arriving: Vec::new(),
    };
    let Figure::Playing {
        picture, position, ..
    } = playing.clean()
    else {
        panic!("playing")
    };
    assert_eq!((picture, position), (None, Some(1.0)));

    let span = |from: u64, to| Span {
        name: "s".into(),
        from,
        to,
        solved: false,
        target: None,
    };
    let mut spans = vec![span(1, None)];
    spans.extend((2..40).map(|from| span(from, Some(from + 1))));
    let Figure::Day { spans, since, .. } = (Figure::Day {
        now: 100,
        // After the day's end nothing of it is known yet.
        since: Some(101),
        program: None,
        slots: Vec::new(),
        spans,
    })
    .clean() else {
        panic!("day")
    };
    assert_eq!(since, None);
    // The one that lasts stays though it is the oldest.
    assert_eq!(
        (spans.len(), spans[0].from, spans[1].from),
        (SPANS_MAX, 1, 17)
    );

    let trace = Figure::Trace {
        points: (0..100).map(|i| Some(f64::from(i))).collect(),
        plan: (0..100).map(|_| Some(1.0)).collect(),
        range: Some([5.0, 1.0]),
        target: Some(f64::NAN),
        days: Vec::new(),
        whole: None,
        axis: Some(Axis {
            every: crate::presentation::ui::Every::Day,
            first: "2027-01-01".into(),
            labels: Vec::new(),
        }),
        named: vec![Named {
            at: 9,
            text: "Rent".into(),
        }],
        over: None,
    };
    let Figure::Trace {
        points,
        plan,
        range,
        target,
        axis,
        named,
        ..
    } = trace.clean()
    else {
        panic!("trace")
    };
    assert_eq!((points.len(), points[0]), (TRACE_MAX, Some(8.0)));
    assert_eq!((plan.len(), axis, named[0].at), (TRACE_MAX, None, 1));
    assert_eq!((range, target), (Some([1.0, 5.0]), None));
}

#[test]
fn a_map_is_a_tree_without_a_loop() {
    let spot = |id: usize, to: Option<usize>| Spot {
        id: id.to_string(),
        name: "a".into(),
        what: What::Machine,
        to: to.map(|to| to.to_string()),
        by: Some(Join::Cable),
        label: None,
        address: None,
        count: None,
        state: None,
        runs: vec![
            Run {
                name: "b".into(),
                service: None,
                state: None,
                address: None,
            };
            RUNS_MAX + 1
        ],
        target: None,
    };
    let mut spots = vec![spot(0, Some(1)), spot(1, Some(0)), spot(2, Some(2))];
    spots.extend((3..90).map(|id| spot(id, Some(id - 1))));
    let Figure::Map { spots } = (Figure::Map { spots }).clean() else {
        panic!("a map")
    };
    assert_eq!(spots.len(), SPOTS_MAX);
    let to: Vec<Option<&str>> = spots.iter().map(|spot| spot.to.as_deref()).collect();
    assert_eq!(&to[..4], [None, Some("0"), None, Some("2")]);
    assert!(spots.iter().all(|spot| spot.runs.len() == RUNS_MAX));
}

#[test]
fn a_board_has_a_count_a_step_and_short_notes() {
    let lane = Lane {
        name: "ana/site".into(),
        note: Some("n".repeat(200)),
        counts: vec![1; 9],
        waiting: 2,
        failing: 0,
        state: None,
        target: None,
    };
    let short = Lane {
        note: None,
        counts: Vec::new(),
        ..lane.clone()
    };
    let mut things = vec![lane; LANES_MAX + 3];
    things[1] = short;
    let Figure::Board { steps, things } = (Figure::Board {
        steps: vec!["step".into(); 9],
        things,
    })
    .clean() else {
        panic!("a board")
    };
    assert_eq!((steps.len(), things.len()), (LANE_STEPS_MAX, LANES_MAX));
    assert!(things
        .iter()
        .all(|lane| lane.counts.len() == LANE_STEPS_MAX));
    assert!(things[0].note.as_ref().unwrap().len() <= NOTE_MAX_BYTES);
    assert_eq!(things[1].counts, [0; LANE_STEPS_MAX]);
}

#[test]
fn a_figure_with_nothing_in_it_is_bare() {
    for bare in [
        json!({ "kind": "load", "measure": "Stored" }),
        json!({ "kind": "day", "now": 0, "spans": [] }),
        json!({ "kind": "playing" }),
        json!({ "kind": "trace", "points": [] }),
        json!({ "kind": "workers", "workers": [] }),
        json!({ "kind": "decks", "decks": [] }),
        json!({ "kind": "board", "steps": [], "things": [] }),
    ] {
        let figure: Figure = serde_json::from_value(bare.clone()).unwrap();
        assert!(figure.is_bare(), "{bare}");
    }
    for held in every_kind() {
        let figure: Figure = serde_json::from_value(held.clone()).unwrap();
        assert!(!figure.is_bare(), "{held}");
    }
}
