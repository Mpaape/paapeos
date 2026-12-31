//! The painters of a screen's figure (ADR 88): data in, SVG out. One painter
//! a kind, each in its own file; until it is written, its arm of [`paint`]
//! draws the empty place of the figure.

mod board;
mod day;
mod decks;
mod gauges;
mod hollow;
mod links;
mod load;
mod map;
mod mini;
mod outlines;
mod phase;
mod pieces;
mod playing;
mod queue;
mod reach;
mod ring;
mod store;
mod tasks;
mod trace;
mod workers;

// What the painters draw with: the first of them to use a part of these two
// needs it here already.
#[allow(dead_code)]
mod mark;
#[allow(dead_code)]
mod svg;

use maud::Html;
use paapeos_core::model::Health;
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::{Block, Screen, Target};
use serde::Deserialize;

pub(crate) use ring::ring;

/// The kinds with a wide form, by their name in JSON: the shell asks them for
/// [`Frame::Wide`] on a computer. A painter that draws one adds its kind.
pub(crate) const WIDE: &[&str] = &[
    "load", "map", "playing", "workers", "day", "board", "decks", "trace",
];

/// The words of a drawing and of its controls, in the reader's language: what
/// the figure does not say itself, such as the name of a state.
#[derive(Clone, Copy)]
pub(crate) struct Words<'a> {
    pub(crate) i18n: &'a I18n,
    pub(crate) lang: Lang,
}

impl<'a> Words<'a> {
    pub(crate) fn t(&self, key: &'a str) -> &'a str {
        self.i18n.t(self.lang, key)
    }
}

/// The box a figure is drawn in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Frame {
    /// The telephone, the classic pages, and the middle column of a computer.
    #[default]
    Phone,
    /// A computer, for the kinds with a wide form.
    Wide,
    /// The small one of an app's icon.
    Mini,
}

impl Frame {
    /// The width and the height of the box, in the units of the drawing.
    fn size(self) -> (u32, u32) {
        match self {
            Frame::Phone => (390, 476),
            Frame::Wide => (824, 680),
            Frame::Mini => (40, 40),
        }
    }

    /// Where a whole one stands in it: its middle and its radius.
    fn place(self) -> (f64, f64, f64) {
        match self {
            Frame::Phone => (195.0, 234.0, 140.0),
            Frame::Wide => (412.0, 340.0, 200.0),
            Frame::Mini => (20.0, 20.0, 17.0),
        }
    }
}

/// Whether the answer of `screen` is that what it reads from does not answer.
fn is_off(screen: &Screen) -> bool {
    screen.blocks.iter().any(|block| {
        matches!(block, Block::Hero { health: Health::Down, facts, .. } if facts.is_empty())
    })
}

/// The figure `screen` holds, of a kind this build knows.
fn held(screen: &Screen) -> Option<&Figure> {
    screen.blocks.iter().find_map(|block| match block {
        Block::Figure {
            figure: Figure::Unknown,
            ..
        } => None,
        Block::Figure { figure, .. } => Some(figure),
        _ => None,
    })
}

/// The small dial of `screen`, without its document; `None` when it has
/// none, and its app keeps its icon.
pub(crate) fn dial(screen: &Screen) -> Option<String> {
    held(screen).and_then(mini::inside)
}

/// The mark of what has stopped or asks for attention, alone; nothing for
/// what is in order.
pub(crate) fn sign(health: Health) -> Html {
    let state = mark::State::of(Some(health));
    let drawn = state.map(|state| mark::mark(12.0, 12.0, state, 8.0));
    Html::from_already_escaped(drawn.map_or_else(String::new, |drawn| {
        format!(r#"<svg viewBox="0 0 24 24" aria-hidden="true">{drawn}</svg>"#)
    }))
}

/// The figure of `screen` as an SVG document; `None` when it has none, or one
/// of a kind this build does not know.
pub(crate) fn of(screen: &Screen, frame: Frame, words: &Words) -> Option<String> {
    let figure = held(screen)?;
    // A set whose updates stopped is off too: nothing of it goes forward.
    let place = figure.is_bare() || matches!(figure, Figure::Phase { .. });
    if place && is_off(screen) && frame != Frame::Mini {
        return Some(hollow::paint(figure, frame, true));
    }
    Some(paint(figure, frame, words))
}

/// The wide figure of `screen` for a box of `room`, in the units of the screen
/// it is shown on. A map is laid out for it; the others are drawn as wide.
pub(crate) fn fitted(screen: &Screen, room: (u32, u32), words: &Words) -> Option<String> {
    held(screen).map(|figure| match figure {
        Figure::Map { spots } => map::paint_in(spots, room, words),
        other => paint(other, Frame::Wide, words),
    })
}

/// The wide figure of one machine beside the others, those of the figure of
/// `all`: the way from one to the next. Alone, when it is not among them.
pub(crate) fn chosen(one: &Screen, all: &Screen, machine: &str, words: &Words) -> Option<String> {
    let figure = held(one)?;
    if let Some(Figure::Gauges { measures, things }) = held(all) {
        let is = |target: &Option<Target>| matches!(target, Some(Target::Machine { machine: name, .. }) if name == machine);
        if let Some(at) = things.iter().position(|thing| is(&thing.target)) {
            return Some(load::beside(figure, (measures, things, at), words));
        }
    }
    Some(paint(figure, Frame::Wide, words))
}

/// The same drawing for a page without a script: without the controls over
/// it, which would answer nobody.
pub(crate) fn still(figure: &Figure, words: &Words) -> String {
    let mut drawn = paint(figure, Frame::Phone, words);
    if let Some(at) = drawn.rfind(svg::CONTROLS) {
        drawn.truncate(at);
        drawn.push_str("</svg>");
    }
    drawn
}

/// `figure` as an SVG document. The same data gives the same text.
pub(crate) fn paint(figure: &Figure, frame: Frame, words: &Words) -> String {
    if frame == Frame::Mini {
        return mini::mini(figure).unwrap_or_else(|| blank(frame));
    }
    if figure.is_bare() {
        return hollow::paint(figure, frame, false);
    }
    match figure {
        Figure::Gauges { measures, things } => gauges::paint(measures, things, frame, words),
        Figure::Load { .. } => load::paint(figure, frame, words),
        Figure::Links { .. } => blank(frame),
        Figure::Map { spots } => map::paint(spots, frame, words),
        Figure::Store { pools, devices } => store::paint(pools, devices, frame, words),
        Figure::Day {
            now,
            since,
            program,
            spans,
            ..
        } => {
            let day = day::Day {
                now: *now,
                since: *since,
                program: program.as_deref(),
                spans,
            };
            day::paint(day, frame, words)
        }
        Figure::Reach { things, .. } => reach::paint(things, frame, words),
        Figure::Playing { .. } => playing::paint(figure, frame, words),
        Figure::Phase { .. } => phase::paint(figure, frame),
        Figure::Tasks { .. } => blank(frame),
        Figure::Trace { .. } => trace::paint(figure).unwrap_or_else(|| blank(frame)),
        Figure::Workers { workers } => workers::paint(workers, frame, words),
        Figure::Queue { .. } => queue::paint(figure, frame, words),
        Figure::Decks { decks, .. } => decks::paint(decks, frame, words),
        Figure::Board { steps, things } => board::paint(steps, things, frame, words),
        // A kind of a newer core: its place, empty.
        _ => blank(frame),
    }
}

/// Nothing yet: the place of the figure, hollow and dashed.
fn blank(frame: Frame) -> String {
    let (x, y, r) = frame.place();
    let place = svg::area(
        &svg::circle(x, y, r),
        "none",
        &format!(
            r#"stroke="{}" stroke-width="1.5" stroke-dasharray="6 6""#,
            svg::SOFT
        ),
    );
    svg::document(frame, &place, "")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use paapeos_core::model::Module;
    use serde_json::json;

    const FRAMES: [Frame; 3] = [Frame::Phone, Frame::Wide, Frame::Mini];

    pub(crate) fn words() -> Words<'static> {
        static TEXTS: std::sync::LazyLock<I18n> =
            std::sync::LazyLock::new(|| I18n::load().unwrap());
        Words {
            i18n: &TEXTS,
            lang: Lang::Pt,
        }
    }

    /// The least of each kind.
    fn every_kind() -> Vec<Figure> {
        [
            json!({ "kind": "gauges", "measures": [], "things": [] }),
            json!({ "kind": "load", "measure": "Memory" }),
            json!({ "kind": "links", "nodes": [], "links": [] }),
            json!({ "kind": "map", "spots": [] }),
            json!({ "kind": "store", "pools": [] }),
            json!({ "kind": "day", "now": 0, "spans": [] }),
            json!({ "kind": "reach", "things": [] }),
            json!({ "kind": "playing" }),
            json!({ "kind": "phase", "total": 0, "behind": 0, "urgent": 0 }),
            json!({ "kind": "tasks", "tasks": [] }),
            json!({ "kind": "trace", "points": [] }),
            json!({ "kind": "workers", "workers": [] }),
            json!({ "kind": "queue", "capacity": 0.0, "running": [], "waiting": 0, "done": 0,
                    "failed": 0 }),
            json!({ "kind": "decks", "decks": [] }),
            json!({ "kind": "board", "steps": [], "things": [] }),
        ]
        .into_iter()
        .map(|kind| serde_json::from_value(kind).unwrap())
        .collect()
    }

    /// Everything the painters draw with, once.
    fn every_part() -> String {
        use mark::{glyph, hatch, hatch_line, mark, Measure, State};
        use svg::{arc, dark, halo, lit, ray, sector, text, Anchor, Ids, Type};
        let mut ids = Ids::default();
        let whole = (195.0, 234.0, 126.0);
        let piece = sector(195.0, 234.0, 30.0, 126.0, 10.0, 80.0);
        let mut out = halo(195.0, 234.0, 126.0, 0.8);
        out += &dark(&mut ids, whole, 0.2);
        out += &lit(&mut ids, whole, Some(&piece), 1.0);
        out += &svg::line(&arc(195.0, 234.0, 126.0, 0.0, 90.0), svg::NOW, 2.0, "");
        out += &svg::line(&ray(195.0, 234.0, 0.0, 9.0, 45.0), svg::RIM, 1.0, "");
        out += &(hatch(&piece) + &hatch_line(&piece, 5.0));
        for state in [
            State::Attention,
            State::Stopped,
            State::NoReading,
            State::Solved,
        ] {
            out += &mark(20.0, 20.0, state, 10.0);
        }
        for measure in [
            Measure::Processor,
            Measure::Memory,
            Measure::Disk,
            Measure::Temperature,
        ] {
            out += &glyph(measure, 9.0, 9.0, 9.0, svg::SOFT);
        }
        let how = Type {
            anchor: Anchor::End,
            name: true,
            outlined: true,
            ..Type::default()
        };
        out += &text(
            1.0,
            1.0,
            "\" style=\"x\"><script src=\"//example.org\">",
            how,
        );
        svg::document(Frame::Phone, &out, "")
    }

    #[test]
    fn a_drawing_has_no_style_script_or_outside_address() {
        let mut drawn = vec![every_part()];
        for figure in every_kind() {
            drawn.extend(FRAMES.map(|frame| paint(&figure, frame, &words())));
        }
        for svg in drawn {
            // Tags only: what a person reads is text, and is escaped.
            for tag in svg.split('<').skip(1).filter_map(|t| t.split('>').next()) {
                let tag = tag.replace("xmlns=\"http://www.w3.org/2000/svg\"", "");
                for refused in [
                    "style",
                    "script",
                    "foreignObject",
                    "://",
                    "\"//",
                    "data:",
                    "javascript",
                ] {
                    assert!(!tag.contains(refused), "{refused}: <{tag}>");
                }
                assert!(!tag.contains(" on"), "<{tag}>");
                assert_eq!(tag.matches("url(").count(), tag.matches("url(#").count());
                for address in tag.split("href=\"").skip(1) {
                    assert!(
                        address.starts_with('#') || address.starts_with("/assets/"),
                        "<{tag}>"
                    );
                }
            }
        }
    }

    #[test]
    fn a_figure_and_the_page_have_one_amber() {
        use paapeos_core::shell::theme::{builtin, Role};
        let approved = builtin("cyberpunk").unwrap();
        let amber = approved.colors.get(Role::Attention).to_string();
        assert_eq!(amber.to_lowercase(), svg::WARN);
        // The hatch of a bar is the one of a drawing: its stripe, its step.
        let sheet = include_str!("../../../assets/shell/shell.css");
        assert!(sheet.contains(
            ".bar.ba .ov{background:repeating-linear-gradient(135deg,rgb(8 7 15/.62) 0 1.8px,transparent 1.8px 5px),var(--warn)}"
        ));
        assert!(mark::defs()
            .contains(r##"<rect width="1.8" height="5" fill="#08070f" fill-opacity=".62"/>"##));
    }

    #[test]
    fn a_wide_kind_is_one_that_is_drawn() {
        let known: Vec<_> = every_kind()
            .iter()
            .map(|figure| serde_json::to_value(figure).unwrap()["kind"].clone())
            .collect();
        for wide in WIDE {
            assert!(known.iter().any(|kind| kind == wide), "{wide}");
        }
    }

    #[test]
    fn a_page_without_a_script_has_no_control_on_the_drawing() {
        for figure in every_kind() {
            let (whole, still) = (
                paint(&figure, Frame::Phone, &words()),
                still(&figure, &words()),
            );
            assert!(whole.contains(svg::CONTROLS) && !still.contains("alvos"));
            assert!(whole.starts_with(still.trim_end_matches("</svg>")));
        }
    }

    #[test]
    fn the_same_data_is_the_same_text() {
        assert_eq!(every_part(), every_part());
        for figure in every_kind() {
            for frame in FRAMES {
                let drawn = paint(&figure, frame, &words());
                assert_eq!(drawn, paint(&figure.clone(), frame, &words()));
                let (width, height) = frame.size();
                assert!(drawn.contains(&format!("viewBox=\"0 0 {width} {height}\"")));
            }
        }
    }

    #[test]
    fn an_answer_that_says_nothing_answers_cuts_the_place_of_the_figure() {
        use paapeos_core::presentation::ui::Fact;
        let hero = |health, facts| Block::Hero {
            eyebrow: String::new(),
            headline: "s".into(),
            health,
            facts,
        };
        let fact = || Fact {
            value: "3".into(),
            label: "l".into(),
        };
        let drawn = |figure: Figure, hero| {
            let screen = Screen {
                module: Module::Storage,
                title: "t".into(),
                blocks: vec![figure.block("s"), hero],
            };
            of(&screen, Frame::Phone, &words()).unwrap()
        };
        let read = |figure| serde_json::from_value::<Figure>(figure).unwrap();
        let store = || read(json!({ "kind": "store", "pools": [] }));
        let phase = || read(json!({ "kind": "phase", "total": 9, "behind": 2, "urgent": 0 }));
        for figure in [store(), phase()] {
            assert!(drawn(figure, hero(Health::Down, vec![])).contains(mark::STOP));
        }
        // Nothing connected is no failure, and a number is an answer.
        assert!(!drawn(store(), hero(Health::Unknown, vec![])).contains(mark::STOP));
        assert!(!drawn(phase(), hero(Health::Down, vec![fact()])).contains(mark::STOP));
    }

    #[test]
    fn a_screen_has_a_drawing_only_with_a_figure() {
        let screen = |blocks| Screen {
            module: Module::Infra,
            title: "t".into(),
            blocks,
        };
        let main = || Block::Main;
        assert_eq!(of(&screen(vec![main()]), Frame::Phone, &words()), None);
        let figure = every_kind().remove(0);
        let drawn = of(
            &screen(vec![main(), figure.block("s")]),
            Frame::Phone,
            &words(),
        )
        .unwrap();
        // Nothing yet: hollow and dashed, in the middle of the box.
        assert!(drawn.contains(r#"<path d="M55 234a140 140 "#), "{drawn}");
        assert!(
            drawn.contains(r##"fill="none" stroke="#b4bfe6""##),
            "{drawn}"
        );
        let unknown = Block::Figure {
            summary: String::new(),
            figure: Figure::Unknown,
        };
        assert_eq!(of(&screen(vec![unknown]), Frame::Phone, &words()), None);
    }
}
