//! What a row says at a glance, a board of days and a chart by calendar
//! periods, as an app may send them (ADR 87, part 3).

use super::*;
use paapeos_core::apps::BlockKind;
use paapeos_core::presentation::ui::{CardStyle, DayState, Mark};

/// The blocks a reader of `lang` gets of an app that sends `blocks`.
fn read(lang: Lang, blocks: Value) -> Vec<Block> {
    let i18n = I18n::load().unwrap();
    let app = InstalledApp {
        manifest: Manifest::from_toml(HTTP).unwrap(),
        state: AppState::Enabled,
        grants: Grants::default(),
        ungranted: Vec::new(),
        endpoint: None,
        service: None,
        installed_at: 0,
        updated_at: 0,
        installed_by: "owner".into(),
        health: None,
        revision: 1,
        events_cursor: None,
        origin: None,
    };
    let tx = Texts {
        i18n: &i18n,
        lang,
        site: "",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let reader = Reader {
        app: &app,
        tx: &tx,
        may_run: &|_| false,
        own_screen: false,
    };
    let allowed = [BlockKind::Cards, BlockKind::Days, BlockKind::Chart];
    let bytes = serde_json::to_vec(&json!({ "blocks": blocks })).unwrap();
    screen_answer(&bytes, &allowed, &reader).unwrap().blocks
}

#[test]
fn a_row_keeps_what_has_the_right_form_and_loses_the_rest() {
    let blocks = read(
        Lang::En,
        json!([{"type": "cards", "title": "Today", "style": "row", "cards": [
            {"title": "Walk", "icon": "training", "mark": "todo", "value": "3 of 5",
             "lines": [], "meters": [{"label": "How far", "percent": 60.0}]},
            {"title": "Read", "lines": [], "meters": [], "icon": "a book", "mark": "missed", "value": "x".repeat(200)},
            {"title": "Sleep", "lines": [], "meters": [], "icon": "a".repeat(40), "value": "8\u{0007}h"},
            {"title": "Old", "lines": [], "meters": [], "icon": null},
            {"title": "Full", "lines": [], "meters": [], "value": "y".repeat(48)}
        ]}]),
    );
    let Block::Cards { cards, style, .. } = &blocks[0] else {
        panic!("rows: {blocks:?}")
    };
    assert_eq!(*style, CardStyle::Row);
    assert_eq!(cards[0].icon.as_deref(), Some("training"));
    assert_eq!(cards[0].mark, Some(Mark::Todo));
    assert_eq!(cards[0].value.as_deref(), Some("3 of 5"));
    assert_eq!(cards[0].meters[0].percent, Some(60.0));
    // A mark the core does not know is none, and never one of the four.
    assert_eq!((cards[1].icon.as_deref(), cards[1].mark), (None, None));
    let cut = cards[1].value.as_deref().unwrap();
    assert!(cut.len() <= 48 && cut.ends_with('…'), "{cut}");
    assert_eq!(cards[2].icon, None);
    assert_eq!(cards[2].value.as_deref(), Some("8 h"));
    assert_eq!((&cards[3].icon, &cards[3].value), (&None, &None));
    assert_eq!(cards[4].value.as_deref(), Some("y".repeat(48).as_str()));
    // A screen of today says nothing new.
    let json = serde_json::to_string(&cards[3]).unwrap();
    for absent in ["icon", "mark", "value", "picture"] {
        assert!(!json.contains(absent), "{json}");
    }
}

#[test]
fn a_board_of_days_is_cut_to_the_newest_and_put_in_words() {
    let mut days = vec!["rest"; 200];
    days[199] = "done";
    days[198] = "missed";
    let sent = json!([{"type": "days", "title": "Walks", "note": null, "first": "2027-01-01",
        "series": [{"label": "Walk\u{0007}", "days": days}], "summary": ""}]);
    for (lang, expected) in [
        (
            Lang::En,
            "1 of 92 days done, 90 of rest, 1 without a record.",
        ),
        (
            Lang::Es,
            "1 de 92 días hechos, 90 de descanso, 1 sin registro.",
        ),
        (
            Lang::Pt,
            "1 de 92 dias feitos, 90 de folga, 1 sem registro.",
        ),
    ] {
        let blocks = read(lang, sent.clone());
        let Block::Days {
            first,
            series,
            summary,
            ..
        } = &blocks[0]
        else {
            panic!("a board: {blocks:?}")
        };
        assert_eq!(first, "2027-04-19");
        assert_eq!(series[0].days.len(), 92);
        assert_eq!(series[0].days[90..], [DayState::Unsaid, DayState::Done]);
        assert_eq!(series[0].label, "Walk ");
        assert_eq!(summary, expected);
    }
    let broken = json!([{"type": "days", "title": "Walks", "note": null, "first": "today",
        "series": [], "summary": ""}]);
    assert!(
        matches!(&read(Lang::Pt, broken)[0], Block::Notice { tone: Tone::Failed, text, .. }
            if text.starts_with("O aplicativo enviou um bloco"))
    );
}

#[test]
fn a_chart_by_days_is_named_by_the_core() {
    let chart = |axis: Value, points: usize| {
        json!([{"type": "chart", "title": "Weight", "note": null, "unit": "kg", "style": "line",
            "start": 12, "step": 34, "series": [{"label": "", "points": vec![70.5; points]}],
            "summary": "", "axis": axis}])
    };
    let axis = |first: &str| json!({"every": "day", "first": first, "labels": ["<script>"]});
    let blocks = read(Lang::Pt, chart(axis("2027-01-17"), 370));
    let Block::Chart {
        start,
        step,
        axis: Some(read_axis),
        ..
    } = &blocks[0]
    else {
        panic!("a chart by days: {blocks:?}")
    };
    assert_eq!(read_axis.first, "2027-01-27", "ten old points went");
    assert_eq!(read_axis.labels, ["27 jan", "21 jan"]);
    // Noon, UTC, of the first day that is kept.
    let noon = time::unix("2027-01-27T12:00:00Z").unwrap();
    assert_eq!((*start, *step), (noon, 86_400));

    for unread in [
        axis("2027-02-30"),
        json!({"every": "decade", "first": "2027-01-01"}),
    ] {
        assert!(matches!(
            &read(Lang::Pt, chart(unread, 3))[0],
            Block::Chart {
                start: 12,
                step: 34,
                axis: None,
                ..
            }
        ));
    }
    let json = serde_json::to_string(&read(Lang::En, chart(Value::Null, 3))).unwrap();
    assert!(!json.contains("axis"), "{json}");
}
