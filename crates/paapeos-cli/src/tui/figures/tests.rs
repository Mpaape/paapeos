use super::cells::split_value;
use super::*;
use crate::themes::Depth;
use crate::tui::fixtures::{self, NOW};
use crate::tui::theme::Theme;
use paapeos_core::model::Health;
use paapeos_core::presentation::i18n::Lang;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// A figure drawn whole, as the rows of its characters.
fn drawn(figure: &Figure, theme: &Theme, chosen: Option<usize>) -> String {
    let area = Rect::new(0, 0, 66, 30);
    let mut buffer = Buffer::empty(area);
    let texts = Texts::new(Lang::Pt);
    let look = Look {
        texts: &texts,
        zone: &TimeZone::UTC,
        now: NOW,
        wide: true,
        chosen,
    };
    let mut pen = Pen {
        buf: &mut buffer,
        theme,
        area,
    };
    let (rows, _) = paint(&mut pen, figure, look);
    let text: String = area
        .rows()
        .map(|row| {
            let row: String = row.positions().map(|at| buffer[at].symbol()).collect();
            format!("{}\n", row.trim_end())
        })
        .collect();
    assert!(rows > 0 && rows <= area.height, "{rows} rows: {text}");
    text
}

fn with_state(figure: &mut Figure, health: Health) {
    match figure {
        Figure::Gauges { things, .. } => things[0].state = Some(health),
        Figure::Load { parts, .. } => parts[0].state = Some(health),
        Figure::Links { nodes, .. } => nodes[2].state = Some(health),
        Figure::Store { devices, .. } => devices[0].devices[0].state = Some(health),
        Figure::Workers { workers } => workers[1].state = Some(health),
        _ => {}
    }
}

#[test]
fn every_state_has_a_symbol_without_colour() {
    let plain = Theme::new(false);
    for figure in fixtures::every_kind() {
        let text = drawn(&figure, &plain, None);
        let sign = sign(&figure);
        if let Some(mark) = sign.mark() {
            assert!(text.contains(mark), "{sign:?} {mark} in {text}");
        }
        // And each of the states, in the kinds whose things have one.
        for health in [Health::Down, Health::Degraded, Health::Unknown] {
            let mut figure = figure.clone();
            let before = figure.clone();
            with_state(&mut figure, health);
            if figure == before {
                continue;
            }
            let mark = Sign::of(Some(health)).mark().unwrap();
            let text = drawn(&figure, &plain, None);
            assert!(text.contains(mark), "{health:?} {mark} in {text}");
        }
    }
    // What a kind says in its own way.
    let of = |figure: &Figure| drawn(figure, &plain, None);
    assert!(of(&fixtures::reach(false)).contains("▲ painel"));
    assert!(of(&fixtures::day(false)).contains("× Fotos"));
    assert!(of(&fixtures::day(false)).contains("✓ Painel"));
    assert!(of(&fixtures::workers(false)).contains("●●◉○"));
    // What waits, what failed a check, and one that was not read.
    let board = of(&fixtures::board());
    assert!(board.contains("exemplo/portal × ▲"), "{board}");
    assert!(board.contains("exemplo/lab    ·"), "{board}");
    assert!(of(&fixtures::phase(false)).contains("●──●──◉┄┄○  reiniciar"));
}

#[test]
fn past_the_limit_is_another_texture() {
    let plain = Theme::new(false);
    let gama = |calm| {
        let text = drawn(&fixtures::gauges(calm), &plain, None);
        let row = text.lines().find(|line| line.contains("gama")).unwrap();
        row.to_string()
    };
    assert!(gama(false).contains("█████████████▓─"), "{}", gama(false));
    assert!(!gama(true).contains('▓'), "{}", gama(true));
    // Its limit is a mark on the bar until it is reached.
    assert_eq!(gama(true).matches('│').count(), 3, "{}", gama(true));
    assert_eq!(gama(false).matches('│').count(), 2, "{}", gama(false));
}

#[test]
fn many_things_are_a_cell_each_and_the_exceptions_are_named() {
    let Figure::Gauges {
        measures,
        mut things,
    } = fixtures::gauges(false)
    else {
        unreachable!()
    };
    for nth in 0..45 {
        let mut one = things[0].clone();
        one.name = format!("m{nth}");
        things.push(one);
    }
    let figure = Figure::Gauges { measures, things };
    let text = drawn(&figure, &Theme::new(false), None);
    assert_eq!(text.matches('■').count(), 49, "{text}");
    assert!(text.contains("gama ▲"), "{text}");
    assert!(!text.contains("m44"), "{text}");
}

#[test]
fn a_text_console_gets_no_character_it_lacks() {
    let console = Theme::of(None, Depth::Console);
    for figure in fixtures::every_kind() {
        let text = drawn(&figure, &console, Some(0));
        let lacks = |c: char| {
            ('\u{2800}'..='\u{28FF}').contains(&c) || "▁▂▃▅▆▇▏▎▍▋▊▉□●◉┄▴✓╭╮╰╯╵".contains(c)
        };
        let found: Vec<char> = text.chars().filter(|c| lacks(*c)).collect();
        assert!(found.is_empty(), "{found:?} in {text}");
    }
}

#[test]
fn a_figure_in_a_small_place_or_with_nothing_in_it_is_no_failure() {
    let texts = Texts::new(Lang::En);
    let theme = Theme::new(true);
    let look = Look {
        texts: &texts,
        zone: &TimeZone::UTC,
        now: 0,
        wide: false,
        chosen: Some(3),
    };
    let empty = [
        Figure::Gauges {
            measures: Vec::new(),
            things: Vec::new(),
        },
        Figure::Day {
            now: 0,
            since: None,
            program: None,
            slots: Vec::new(),
            spans: Vec::new(),
        },
        Figure::Board {
            steps: Vec::new(),
            things: Vec::new(),
        },
        Figure::Trace {
            points: Vec::new(),
            plan: Vec::new(),
            range: None,
            target: None,
            days: Vec::new(),
            whole: Some(0.0),
            axis: None,
            named: Vec::new(),
            over: None,
        },
        Figure::Store {
            pools: Vec::new(),
            devices: Vec::new(),
        },
        Figure::Phase {
            total: 0,
            behind: 0,
            urgent: 0,
            job: None,
        },
        Figure::Unknown,
    ];
    for figure in fixtures::every_kind().into_iter().chain(empty) {
        for (w, h) in [(0, 0), (1, 1), (7, 3), (30, 2), (66, 30)] {
            let area = Rect::new(0, 0, w, h);
            let mut buffer = Buffer::empty(area);
            let mut pen = Pen {
                buf: &mut buffer,
                theme: &theme,
                area,
            };
            paint(&mut pen, &figure, look);
            for wide in [false, true] {
                row(&mut pen, &figure, None, (0, 0, w), wide, look);
            }
        }
    }
}

#[test]
fn a_value_is_large_as_far_as_its_unit() {
    for (value, parts) in [
        ("94%", Some(("94", "%"))),
        ("3h40", Some(("3h40", ""))),
        ("8,1 TB", Some(("8,1", "TB"))),
        ("12 h", Some(("12", "h"))),
        ("5 d", Some(("5", "d"))),
        ("40d", Some(("40", "d"))),
        ("R$ 1.480", None),
        ("Maré Baixa", None),
        ("1234567", None),
        ("", None),
    ] {
        assert_eq!(split_value(value), parts, "{value}");
    }
    assert_eq!(lasted(13_212), "3h40");
    assert_eq!(lasted(59), "0 min");
    assert_eq!(lasted(5 * 24 * 3600), "5 d");
}

/// A disk that stopped is not one that only wears out.
#[test]
fn an_area_says_the_worst_of_its_disks() {
    let mut store = fixtures::store(false);
    with_state(&mut store, Health::Down);
    let mut buffer = Buffer::empty(Rect::new(0, 0, 90, 4));
    let area = buffer.area;
    let texts = Texts::new(Lang::Pt);
    let look = Look {
        texts: &texts,
        zone: &TimeZone::UTC,
        now: NOW,
        wide: true,
        chosen: None,
    };
    let mut pen = Pen {
        buf: &mut buffer,
        theme: &Theme::new(false),
        area,
    };
    row(&mut pen, &store, None, (0, 0, 90), true, look);
    let text: String = area.positions().map(|at| buffer[at].symbol()).collect();
    assert!(text.contains("2 discos ×"), "{text}");
}

/// Among the parts of a load only the one that is not in order is heavy,
/// and its value is not dimmed: without colour the weight says which.
#[test]
fn only_the_part_that_is_wrong_is_heavy() {
    use ratatui::style::Modifier;
    let area = Rect::new(0, 0, 66, 30);
    let mut buffer = Buffer::empty(area);
    let texts = Texts::new(Lang::Pt);
    let look = Look {
        texts: &texts,
        zone: &TimeZone::UTC,
        now: NOW,
        wide: false,
        chosen: None,
    };
    let mut pen = Pen {
        buf: &mut buffer,
        theme: &Theme::new(false),
        area,
    };
    paint(&mut pen, &fixtures::load(), look);
    // The weight of a part's name and of its value.
    let weights = |name: &str, value: &str| {
        let at = |y: u16, word: &str| {
            let row: Vec<&str> = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
            let word: Vec<String> = word.chars().map(String::from).collect();
            let x = row.windows(word.len()).position(|cells| cells == word)?;
            Some(buffer[(u16::try_from(x).ok()?, y)].modifier)
        };
        let found = area
            .rows()
            .find_map(|row| Some((at(row.y, name)?, at(row.y, value)?)));
        found.unwrap_or_else(|| panic!("{name} {value}"))
    };
    let (name, value) = weights("indexador", "5,9 GB");
    assert!(name.contains(Modifier::BOLD) && !value.contains(Modifier::DIM));
    let (name, value) = weights("banco", "3,1 GB");
    assert!(!name.contains(Modifier::BOLD) && value.contains(Modifier::DIM));
}
