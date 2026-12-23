//! A screen of the server, laid out for a television.
//!
//! The server builds every screen as blocks
//! ([`paapeos_core::presentation::ui`]); this turns one into rows a remote
//! control can walk: a set of cards is a row of tiles, a table is a row of
//! its lines, a notice is a sentence. Nothing is added: what the server did
//! not send is not on the page.

use crate::focus::Position;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Cell, Screen, Target, Tone};

/// A screen as the television draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The title, as the server translated it.
    pub title: String,
    /// What it shows, top to bottom.
    pub parts: Vec<Part>,
}

/// One piece of a [`Page`].
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// The headline of the screen.
    Headline {
        /// A short label above it.
        eyebrow: String,
        /// One sentence that says how things are.
        text: String,
        /// The overall state.
        health: Health,
        /// A few numbers: the value, then what it counts.
        facts: Vec<(String, String)>,
    },
    /// Things side by side, walked with left and right.
    Row(Row),
    /// A sentence in place of data.
    Notice {
        /// The heading of what would have been there.
        title: String,
        /// What the sentence stands for.
        tone: Tone,
        /// The sentence.
        text: String,
        /// A second sentence with more detail.
        detail: Option<String>,
        /// Something to quote, such as the configuration that would fill it.
        code: Option<String>,
    },
}

/// A row of things to focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its heading; empty for none.
    pub title: String,
    /// A sentence that explains how to read it.
    pub note: Option<String>,
    /// How its things look.
    pub shape: Shape,
    /// The things, in order.
    pub items: Vec<Item>,
}

/// How the things of a [`Row`] look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A tile to open or recognise something.
    Poster,
    /// A panel with text and numbers.
    Panel,
    /// Something that needs a person.
    Alert,
    /// A line of a table.
    Line,
    /// A control over a film: a picture with no frame.
    Control,
    /// One of the sounds or subtitles of a film: words with no frame.
    Track,
    /// A wide picture with its words under it: something begun.
    Still,
    /// A poster with its words under it: a film or a series.
    Cover,
    /// An episode of the season shown: a larger wide picture, its words
    /// under it.
    Episode,
    /// A season of the series shown: words, the chosen one underlined.
    Season,
    /// A game of a shelf: its cover, large, and no words under it.
    Game,
    /// A place to play: a computer, its name and its state.
    Computer,
    /// A request, as a card as wide as the screen; with nothing in it, the
    /// name of the place and what is going on.
    Request,
    /// What is said of the subtitles of a title, over their cards.
    Subtitles,
    /// A subtitle that is not there, with what can be done about it.
    Language,
    /// A subtitle that is there.
    Ready,
    /// The field of the search.
    Field,
    /// Letters of the search's keyboard.
    Letters,
    /// Its keys with a word.
    Words,
    /// The best answer of a search, large.
    Best,
    /// The other answers, each with where it stands.
    Similar,
}

impl Shape {
    /// Whether its things are drawn as a picture with words under it.
    #[must_use]
    pub fn pictured(self) -> bool {
        matches!(self, Shape::Still | Shape::Cover | Shape::Episode)
    }
}

/// A picture the server holds of a title. A television cannot point an
/// image at the server (ADR 47), so pictures are asked for in groups and
/// set by the application.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PictureRef {
    /// Source identifier.
    pub source: String,
    /// Item identifier.
    pub item: String,
    /// `poster`, `backdrop` or `still`.
    pub kind: &'static str,
    /// How wide, in pixels: one of the widths the server offers.
    pub width: u32,
}

impl PictureRef {
    /// The picture in one word, as the page carries it (`data-picture`).
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}|{}|{}|{}", self.source, self.item, self.kind, self.width)
    }
}

/// One thing that takes focus.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Item {
    /// What it is.
    pub title: String,
    /// A short label above the title.
    pub eyebrow: Option<String>,
    /// One line under the title.
    pub subtitle: Option<String>,
    /// Further lines, in order.
    pub lines: Vec<String>,
    /// A state and its name.
    pub status: Option<(Health, String)>,
    /// A last, smaller line.
    pub footer: Option<String>,
    /// Where the centre key leads.
    pub leads: Leads,
    /// Its picture, when the server has one.
    pub picture: Option<PictureRef>,
    /// How much of it was watched, in percent, when it was begun.
    pub reached: Option<u8>,
    /// Whether it was watched to the end.
    pub watched: bool,
    /// Whether it is the one in use in its row (the season shown, the
    /// episode to watch next). Focus enters the row there.
    pub here: bool,
    /// What the card of a request, or of the best answer of a search, shows
    /// beside those.
    pub standing: Option<Box<Standing>>,
}

/// What a card says beside a tile's own words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Standing {
    /// What it is, under the title.
    pub meta: String,
    /// Whether it needs a person.
    pub needs: bool,
    /// The time left, or a note beside the button.
    pub time: Option<String>,
    /// How far along the steps it is.
    pub step: Option<usize>,
    /// The names of the steps.
    pub names: Vec<String>,
    /// What the button of the card says.
    pub button: Option<String>,
    /// Whether it is the card shown large.
    pub large: bool,
}

/// Where a thing leads when it is opened.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Leads {
    /// A place inside paapeOS, sent back to the server as it came.
    Place(Target),
    /// An address outside paapeOS, which a television cannot open itself.
    Address(String),
    /// A place in the media catalogue.
    Media(crate::media::Target),
    /// The film from its beginning, whatever point was reached.
    Afresh(crate::media::Target),
    /// The page of a series, a season, a film or an episode.
    Title {
        /// Source identifier.
        source: String,
        /// Item identifier.
        item: String,
        /// Display name.
        title: String,
    },
    /// Another season of the series on the screen.
    Season {
        /// Source identifier.
        source: String,
        /// The season's identifier.
        item: String,
    },
    /// A title that may be requested from a configured provider.
    Request {
        /// Stable service identifier.
        source: String,
        /// A film or series.
        kind: String,
        /// The provider's numeric identifier.
        id: u64,
    },
    /// Find titles available to request.
    Search,
    /// Return to the previous view.
    Back,
    /// A control on the player.
    Playback(crate::media::Control),
    /// A gaming computer or a game of a library.
    Play(crate::games::Play),
    /// Ask a subtitle manager for a language.
    Subtitle {
        /// The manager's identifier.
        source: String,
        /// The language's code.
        language: String,
    },
    /// Write a letter in the search.
    Type(char),
    /// Take the last letter of the search away.
    Erase,
    /// Empty the search.
    Clear,
    /// Nowhere: it is only read.
    #[default]
    Nowhere,
}

impl Page {
    /// Lays a screen out. Blocks a television does not draw yet (forms,
    /// program output, secrets, kinds from a newer server) are left out.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::Module;
    /// use paapeos_core::presentation::ui::{Block, Card, CardStyle, Screen};
    /// use paapeos_tv::page::{Page, Part};
    ///
    /// let screen = Screen {
    ///     module: Module::Media,
    ///     title: "Media".into(),
    ///     blocks: vec![Block::Cards {
    ///         title: "Libraries".into(),
    ///         style: CardStyle::Poster,
    ///         cards: vec![Card { title: "Films".into(), ..Card::default() }],
    ///     }],
    /// };
    /// let page = Page::from_screen(&screen);
    /// assert_eq!(page.lengths(), [1]);
    /// assert!(matches!(&page.parts[0], Part::Row(row) if row.items[0].title == "Films"));
    /// ```
    #[must_use]
    pub fn from_screen(screen: &Screen) -> Page {
        Page {
            title: screen.title.clone(),
            parts: screen.blocks.iter().filter_map(part).collect(),
        }
    }

    /// How many things each part has to focus, for [`crate::focus::Focus`].
    #[must_use]
    pub fn lengths(&self) -> Vec<usize> {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Row(row) => row.items.len(),
                Part::Headline { .. } | Part::Notice { .. } => 0,
            })
            .collect()
    }

    /// The thing at a position.
    #[must_use]
    pub fn item(&self, at: Position) -> Option<&Item> {
        match self.parts.get(at.row)? {
            Part::Row(row) => row.items.get(at.column),
            Part::Headline { .. } | Part::Notice { .. } => None,
        }
    }
}

fn part(block: &Block) -> Option<Part> {
    match block {
        Block::Hero {
            eyebrow,
            headline,
            health,
            facts,
        } => Some(Part::Headline {
            eyebrow: eyebrow.clone(),
            text: headline.clone(),
            health: *health,
            facts: facts
                .iter()
                .map(|fact| (fact.value.clone(), fact.label.clone()))
                .collect(),
        }),
        Block::Cards {
            title,
            style,
            cards,
        } => Some(Part::Row(Row {
            title: title.clone(),
            note: None,
            shape: match style {
                CardStyle::Poster => Shape::Poster,
                CardStyle::Alert => Shape::Alert,
                _ => Shape::Panel,
            },
            items: cards.iter().map(card).collect(),
        })),
        Block::Table {
            title,
            note,
            columns,
            rows,
        } => {
            let labels: Vec<&str> = columns.iter().map(|column| column.label.as_str()).collect();
            Some(Part::Row(Row {
                title: title.clone(),
                note: note.clone(),
                shape: Shape::Line,
                items: rows.iter().map(|cells| line(&labels, cells)).collect(),
            }))
        }
        Block::Notice {
            title,
            tone,
            text,
            detail,
            code,
        } => Some(Part::Notice {
            title: title.clone(),
            tone: *tone,
            text: text.clone(),
            detail: detail.clone(),
            code: code.clone(),
        }),
        _ => None,
    }
}

fn card(card: &Card) -> Item {
    let mut lines = card.lines.clone();
    lines.extend(card.meters.iter().map(|meter| match meter.percent {
        Some(percent) => format!("{} {percent:.0}%", meter.label),
        None => meter.label.clone(),
    }));
    Item {
        title: card.title.clone(),
        eyebrow: card.eyebrow.clone(),
        subtitle: card.subtitle.clone(),
        lines,
        status: card
            .status
            .as_ref()
            .map(|status| (status.health, status.label.clone())),
        footer: card.footer.clone(),
        leads: card_leads(card),
        picture: card.own_image().and_then(crate::games::cover),
        ..Item::default()
    }
}

/// An address wins over a place, and a place over its module; a place this
/// build does not know falls back to the module.
fn card_leads(card: &Card) -> Leads {
    if let Some(url) = &card.url {
        return Leads::Address(url.clone());
    }
    match (&card.target, card.module) {
        (Some(target), _) if *target != Target::Unknown => Leads::Place(target.clone()),
        (_, Some(module)) => Leads::Place(module_place(module)),
        _ => Leads::Nowhere,
    }
}

/// The place that is a module's own screen.
#[must_use]
pub fn module_place(module: Module) -> Target {
    Target::Module { module }
}

/// A line of a table: the first cell names it, the others are read as
/// "heading: value".
fn line(labels: &[&str], cells: &[Cell]) -> Item {
    let mut item = Item {
        title: cells.first().map(cell_text).unwrap_or_default(),
        ..Item::default()
    };
    for (index, cell) in cells.iter().enumerate() {
        match cell {
            Cell::Status { health, label } if item.status.is_none() => {
                item.status = Some((*health, label.clone()));
                continue;
            }
            Cell::Open { target, .. }
                if item.leads == Leads::Nowhere && *target != Target::Unknown =>
            {
                item.leads = Leads::Place(target.clone());
            }
            Cell::Link { url, .. } if item.leads == Leads::Nowhere => {
                item.leads = Leads::Address(url.clone());
            }
            _ => {}
        }
        if index == 0 || matches!(cell, Cell::Empty | Cell::Unknown | Cell::Command { .. }) {
            continue;
        }
        let text = cell_text(cell);
        item.lines.push(match labels.get(index) {
            Some(label) if !label.is_empty() && !text.starts_with(&format!("{label} ")) => {
                format!("{label}: {text}")
            }
            _ => text,
        });
    }
    item
}

/// A cell as one piece of text. An empty cell, and a kind this build does
/// not know, is a dash.
fn cell_text(cell: &Cell) -> String {
    match cell {
        Cell::Text { text }
        | Cell::Code { text }
        | Cell::Link { text, .. }
        | Cell::Warning { text }
        | Cell::Open { text, .. } => text.clone(),
        Cell::Status { label, .. } | Cell::Trend { label, .. } | Cell::Command { label, .. } => {
            label.clone()
        }
        Cell::Meter { percent, label } => format!("{label} {percent:.0}%"),
        Cell::Tags { tags } => tags.join(", "),
        _ => "\u{2014}".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn screen(blocks: serde_json::Value) -> Screen {
        serde_json::from_value(json!({"module": "media", "title": "Media", "blocks": blocks}))
            .expect("a screen")
    }

    fn rows(page: &Page) -> Vec<&Row> {
        page.parts
            .iter()
            .filter_map(|part| match part {
                Part::Row(row) => Some(row),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn blocks_become_parts_in_the_order_the_server_sent() {
        let page = Page::from_screen(&screen(json!([
            {"type": "hero", "eyebrow": "Lab", "headline": "All good", "health": "up",
             "facts": [{"value": "3", "label": "libraries"}]},
            {"type": "cards", "title": "Libraries", "style": "poster",
             "cards": [{"title": "Films", "lines": [], "meters": []},
                       {"title": "Series", "lines": [], "meters": []}]},
            {"type": "notice", "title": "Requests", "tone": "not_configured",
             "text": "No request service.", "detail": null, "code": "[media]"},
            {"type": "future_block", "anything": 1},
            {"type": "log", "title": "Output", "note": null, "lines": []},
        ])));
        assert_eq!(page.title, "Media");
        assert_eq!(
            page.parts.len(),
            3,
            "unknown and undrawn blocks are left out"
        );
        assert_eq!(page.lengths(), [0, 2, 0]);
        assert!(matches!(
            &page.parts[0],
            Part::Headline { text, health: Health::Up, facts, .. }
                if text == "All good" && facts == &[("3".to_owned(), "libraries".to_owned())]
        ));
        assert!(matches!(
            &page.parts[2],
            Part::Notice { tone: Tone::NotConfigured, code: Some(code), .. } if code == "[media]"
        ));
        assert_eq!(
            page.item(Position { row: 1, column: 1 })
                .map(|item| item.title.as_str()),
            Some("Series")
        );
        assert_eq!(page.item(Position { row: 0, column: 0 }), None);
        assert_eq!(page.item(Position { row: 1, column: 2 }), None);
    }

    #[test]
    fn a_card_leads_to_its_address_then_its_place_then_its_module() {
        let page = Page::from_screen(&screen(json!([
            {"type": "cards", "title": "", "style": "future_style", "cards": [
                {"title": "a", "lines": [], "meters": [], "url": "https://example.org/",
                 "module": "apps", "target": {"kind": "task_form"}},
                {"title": "b", "lines": [], "meters": [], "module": "apps",
                 "target": {"kind": "task_form"}},
                {"title": "c", "lines": [], "meters": [], "module": "apps",
                 "target": {"kind": "a_place_from_the_future"}},
                {"title": "d", "lines": [], "meters": [], "module": "apps"},
                {"title": "e", "lines": ["one"], "meters": [
                    {"label": "Disk", "percent": 41.6}, {"label": "Memory", "percent": null}],
                 "status": {"health": "degraded", "label": "Slow"}},
            ]},
        ])));
        let row = rows(&page)[0];
        assert_eq!(row.shape, Shape::Panel, "an unknown style is a panel");
        let leads: Vec<&Leads> = row.items.iter().map(|item| &item.leads).collect();
        assert_eq!(*leads[0], Leads::Address("https://example.org/".into()));
        assert_eq!(*leads[1], Leads::Place(Target::TaskForm));
        assert_eq!(*leads[2], Leads::Place(module_place(Module::Apps)));
        assert_eq!(*leads[3], Leads::Place(module_place(Module::Apps)));
        assert_eq!(*leads[4], Leads::Nowhere);
        assert_eq!(row.items[4].lines, ["one", "Disk 42%", "Memory"]);
        assert_eq!(row.items[4].status, Some((Health::Degraded, "Slow".into())));
    }

    #[test]
    fn a_table_is_a_row_of_its_lines() {
        let page = Page::from_screen(&screen(json!([
            {"type": "table", "title": "Playing", "note": "Now.", "columns": [
                {"label": "Title", "numeric": false}, {"label": "State", "numeric": false},
                {"label": "Who", "numeric": false}, {"label": "", "numeric": false},
                {"label": "Progress", "numeric": true}, {"label": "More", "numeric": false},
                {"label": "Act", "numeric": false}],
             "rows": [[
                {"type": "text", "text": "A film"},
                {"type": "status", "health": "up", "label": "Playing"},
                {"type": "tags", "tags": ["den", "4K"]},
                {"type": "open", "text": "Details", "target": {"kind": "module", "module": "media"}},
                {"type": "meter", "percent": 30.2, "label": "Watched"},
                {"type": "future_cell", "x": 1},
                {"type": "command", "label": "Stop", "command": {"action": "future_action"}},
             ], []]},
        ])));
        let row = rows(&page)[0];
        assert_eq!(
            (row.title.as_str(), row.note.as_deref()),
            ("Playing", Some("Now."))
        );
        assert_eq!(row.shape, Shape::Line);
        let first = &row.items[0];
        assert_eq!(first.title, "A film");
        assert_eq!(first.status, Some((Health::Up, "Playing".into())));
        assert_eq!(
            first.lines,
            ["Who: den, 4K", "Details", "Progress: Watched 30%"]
        );
        assert_eq!(first.leads, Leads::Place(module_place(Module::Media)));
        // A line with no cells is still a line, with nothing in it.
        assert_eq!(row.items[1], Item::default());
    }
}
