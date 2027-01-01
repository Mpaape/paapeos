//! What a place is made of: rows of things a remote control can walk, what
//! each thing looks like and where it leads.
//!
//! [`Page::from_screen`] lays out blocks of the server
//! ([`paapeos_core::presentation::ui`]). It is here for one place alone, the
//! games: what the games screen of the server holds beside its libraries and
//! computers, which are why a library is not there, tiles that are no game
//! and the consoles of the house, a table. The television draws no other screen of the server: it shows what is
//! done on a television, and the rest of paapeOS is on its other clients.

use paapeos_core::model::Health;
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardStyle, Cell, ReadingSentence, Screen, Tone,
};

/// A screen as the television draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The screen's own title, in place of the place's name.
    pub title: String,
    /// What it shows, top to bottom.
    pub parts: Vec<Part>,
}

/// One piece of a [`Page`].
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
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
    },
    /// A countdown to a moment, counted by the television's own clock.
    Countdown {
        /// The heading.
        title: String,
        /// When it ends, RFC 3339.
        ends_at: String,
        /// How long it lasts, in seconds.
        seconds: u32,
        /// What is offered once it ends.
        action: Option<Action>,
    },
    /// Running text to read, with a sense below each sentence. The television
    /// has no touch: a reading stands in parentheses after its word.
    Reading {
        /// The heading.
        title: String,
        /// The language of the text, as a BCP 47 tag.
        language: String,
        /// The sentences, in order.
        sentences: Vec<ReadingSentence>,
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
    /// A title and a few lines about it.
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
    /// Things to choose, any of them or one: words, the chosen ones marked.
    Chip,
    /// A game of a shelf: its cover, large, and no words under it.
    Game,
    /// A place to play: a computer or a console, its name and its state.
    Computer,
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
    /// The request it is of, by its identifier: two can have one title.
    pub id: String,
}

/// Where a thing leads when it is opened.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Leads {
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
        /// The server tells what can be chosen of it before asking.
        tells: bool,
    },
    /// Something to choose of the title about to be asked for.
    Choose(crate::asking::Pick),
    /// Take back the request with this identifier: asked first, then done.
    Withdraw(String),
    /// The search, and in it the field that is written in.
    Search,
    /// Search for what is written.
    Results,
    /// Write the address of the house.
    House,
    /// Go to the house at the address that is written.
    Connect,
    /// Return to the previous view.
    Back,
    /// Sign this television in, or ask for another code there.
    SignIn,
    /// Sign this television out: asked first, then done.
    SignOut,
    /// A control on the player.
    Playback(crate::media::Control),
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
    /// Play the game that was sent here and is asked about.
    Sent,
    /// A gaming computer, a console or a game of a library.
    Play(crate::games::Play),
    /// Nowhere: it is only read.
    #[default]
    Nowhere,
}

impl Page {
    /// Lays out the notices, the cards and the tables of a screen. Its other blocks are
    /// not for a television and are left out.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::Module;
    /// use paapeos_core::presentation::ui::{Block, Card, CardStyle, Screen};
    /// use paapeos_tv::page::{Page, Part};
    ///
    /// let screen = Screen {
    ///     module: Module::Apps,
    ///     title: "Games".into(),
    ///     blocks: vec![Block::Cards {
    ///         title: "Tournament".into(),
    ///         style: CardStyle::Poster,
    ///         cards: vec![Card { title: "Saturday".into(), ..Card::default() }],
    ///     }],
    /// };
    /// let page = Page::from_screen(&screen);
    /// assert_eq!(page.title, "Games");
    /// assert!(matches!(&page.parts[0], Part::Row(row) if row.items[0].title == "Saturday"));
    /// ```
    #[must_use]
    pub fn from_screen(screen: &Screen) -> Page {
        Page {
            title: screen.title.clone(),
            parts: screen.blocks.iter().filter_map(part).collect(),
        }
    }
}

fn part(block: &Block) -> Option<Part> {
    match block {
        Block::Cards {
            title,
            style,
            cards,
        } => Some(Part::Row(Row {
            title: title.clone(),
            note: None,
            shape: match style {
                CardStyle::Poster => Shape::Poster,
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
        // The sentence alone: what to write in the configuration is for
        // whoever sits at a computer.
        Block::Notice {
            title, tone, text, ..
        } => Some(Part::Notice {
            title: title.clone(),
            tone: *tone,
            text: text.clone(),
        }),
        Block::Countdown {
            title,
            ends_at,
            seconds,
            action,
        } => Some(Part::Countdown {
            title: title.clone(),
            ends_at: ends_at.clone(),
            seconds: *seconds,
            action: action.clone(),
        }),
        Block::Reading {
            title,
            language,
            sentences,
        } => Some(Part::Reading {
            title: title.clone(),
            language: language.clone(),
            sentences: sentences.clone(),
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

/// A line of a table, only to be read: the first cell names it, a state is its
/// state, and other words are read as "heading: value".
fn line(labels: &[&str], cells: &[Cell]) -> Item {
    let words = |cell: &Cell| match cell {
        Cell::Text { text }
        | Cell::Code { text }
        | Cell::Warning { text }
        | Cell::Open { text, .. } => Some(text.clone()),
        _ => None,
    };
    let mut item = Item {
        title: cells.first().and_then(words).unwrap_or_default(),
        ..Item::default()
    };
    for (index, cell) in cells.iter().enumerate().skip(1) {
        if let (Cell::Status { health, label }, None) = (cell, &item.status) {
            item.status = Some((*health, label.clone()));
        } else if let Some(text) = words(cell) {
            item.lines.push(match labels.get(index) {
                Some(label) if !label.is_empty() => format!("{label}: {text}"),
                _ => text,
            });
        }
    }
    item
}

/// An address is opened where a television can; a place of the server's
/// other clients is not one of the television's.
fn card_leads(card: &Card) -> Leads {
    card.url.clone().map_or(Leads::Nowhere, Leads::Address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn screen(blocks: serde_json::Value) -> Screen {
        serde_json::from_value(json!({"module": "apps", "title": "Games", "blocks": blocks}))
            .expect("a screen")
    }

    #[test]
    fn notices_and_cards_are_drawn_and_the_state_of_the_house_is_not() {
        let page = Page::from_screen(&screen(json!([
            {"type": "hero", "eyebrow": "Lab", "headline": "All good", "health": "up",
             "facts": [{"value": "3", "label": "libraries"}]},
            {"type": "cards", "title": "Tiles", "style": "poster",
             "cards": [{"title": "One", "lines": [], "meters": []},
                       {"title": "Two", "lines": [], "meters": []}]},
            {"type": "log", "title": "Output", "note": null, "lines": []},
            {"type": "notice", "title": "Library", "tone": "not_configured",
             "text": "No library.", "detail": "in the file", "code": "[[services]]"},
            {"type": "future_block", "anything": 1},
        ])));
        assert_eq!(page.title, "Games");
        assert_eq!(page.parts.len(), 2);
        assert!(matches!(
            &page.parts[0],
            Part::Row(Row { shape: Shape::Poster, items, .. }) if items[1].title == "Two"
        ));
        assert_eq!(
            page.parts[1],
            Part::Notice {
                title: "Library".into(),
                tone: Tone::NotConfigured,
                text: "No library.".into(),
            }
        );
    }

    #[test]
    fn a_countdown_is_drawn_with_its_end_and_action() {
        let page = Page::from_screen(&screen(json!([
            {"type": "countdown", "title": "Rest", "ends_at": "2027-01-01T00:01:30Z",
             "seconds": 90, "action": {"label": "Next set", "url": "https://gym.example.org/next"}}
        ])));
        assert_eq!(
            page.parts,
            [Part::Countdown {
                title: "Rest".into(),
                ends_at: "2027-01-01T00:01:30Z".into(),
                seconds: 90,
                action: Some(Action {
                    label: "Next set".into(),
                    url: "https://gym.example.org/next".into(),
                    target: None,
                }),
            }]
        );
    }

    #[test]
    fn a_reading_is_drawn_with_its_sentences_and_language() {
        let page = Page::from_screen(&screen(json!([
            {"type": "reading", "title": "Lesson", "language": "ja",
             "sentences": [{"pieces": [
                 {"text": "こんにちは", "reading": "konnichiwa"},
                 {"text": "。"}
             ], "sense": "Hello."}]}
        ])));
        let [Part::Reading {
            title,
            language,
            sentences,
        }] = &page.parts[..]
        else {
            panic!("reading: {:?}", page.parts);
        };
        assert_eq!((title.as_str(), language.as_str()), ("Lesson", "ja"));
        assert_eq!(sentences[0].pieces.len(), 2);
        assert_eq!(sentences[0].sense.as_deref(), Some("Hello."));
    }

    #[test]
    fn a_table_is_read_line_by_line_and_commands_nothing() {
        let page = Page::from_screen(&screen(json!([
            {"type": "table", "title": "Consoles", "note": null,
             "columns": [{"label": "Console", "numeric": false}, {"label": "State", "numeric": false}, {"label": "Choose", "numeric": false},
                         {"label": "Television", "numeric": false}],
             "rows": [[{"type": "text", "text": "Dreamcast"},
                       {"type": "status", "health": "up", "label": "Chosen"},
                       {"type": "empty"},
                       {"type": "text", "text": "HDMI 2"}]]},
        ])));
        let Part::Row(row) = &page.parts[0] else {
            panic!("{page:?}");
        };
        let line = &row.items[0];
        assert_eq!(
            (line.title.as_str(), &line.leads),
            ("Dreamcast", &Leads::Nowhere)
        );
        assert_eq!(line.status, Some((Health::Up, "Chosen".into())));
        assert_eq!(line.lines, ["Television: HDMI 2"]);
    }

    #[test]
    fn a_card_leads_to_its_address_and_to_no_place_of_the_server() {
        let page = Page::from_screen(&screen(json!([
            {"type": "cards", "title": "", "style": "future_style", "cards": [
                {"title": "a", "lines": [], "meters": [], "url": "https://example.org/",
                 "module": "apps", "target": {"kind": "task_form"}},
                {"title": "b", "lines": [], "meters": [], "module": "apps",
                 "target": {"kind": "task_form"}},
                {"title": "c", "lines": ["one"], "meters": [
                    {"label": "Disk", "percent": 41.6}, {"label": "Memory", "percent": null}],
                 "status": {"health": "degraded", "label": "Slow"}},
            ]},
        ])));
        let Part::Row(row) = &page.parts[0] else {
            panic!("{page:?}");
        };
        assert_eq!(row.shape, Shape::Panel, "an unknown style is a panel");
        assert_eq!(
            row.items[0].leads,
            Leads::Address("https://example.org/".into())
        );
        assert_eq!(row.items[1].leads, Leads::Nowhere);
        assert_eq!(row.items[2].lines, ["one", "Disk 42%", "Memory"]);
        assert_eq!(row.items[2].status, Some((Health::Degraded, "Slow".into())));
    }
}
