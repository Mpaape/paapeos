//! What is on screen, as bands from top to bottom, and its HTML.
//!
//! A band is the bar of places, a title presented large, a row of things, a
//! card of facts, a question, one check of the diagnosis page or a sentence
//! of the application's own. The HTML is
//! built as text here, so what a television will draw is tested without one;
//! the WebAssembly half only puts it in the page and moves focus.

use crate::diagnosis::Check;
use crate::focus::Position;
use crate::page::{Item, Leads, Part, PictureRef, Row, Shape, Standing};
use paapeos_core::model::Health;
use paapeos_core::presentation::format::{timer, timestamp};
use paapeos_core::presentation::ui::Tone;
use std::fmt::Write as _;

/// One band of the screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Band {
    /// The bar of places, on top of the screen whatever is under it.
    Bar(Vec<Tab>),
    /// The name of the place, over its rows.
    Heading(String),
    /// A title presented large, with what can be done with it.
    Hero(Hero),
    /// A row of things, or a sentence of the server's.
    Part(Part),
    /// Somebody, and facts with their names. Nothing in it takes focus.
    Facts(Facts),
    /// A question over the place it is asked in, with its answers.
    Question {
        /// The question.
        title: String,
        /// What the answer means.
        text: String,
        /// The answers; focus starts at the first.
        answers: Vec<Item>,
    },
    /// The sheet of the sign-in place. The television goes on by itself once
    /// it is approved; the focus is on asking for another code.
    Pairing(Box<crate::signin::Pairing>),
    /// One check of the diagnosis page.
    Check(Check),
    /// A sentence of the application's own: waiting, no server, a failure.
    Message {
        /// What it is about.
        title: String,
        /// The sentence.
        text: String,
        /// More, in a smaller face.
        detail: Option<String>,
        /// Whether it reports something wrong.
        wrong: bool,
    },
    /// The poster of the title a page is about, beside its words. It takes no
    /// focus.
    Portrait {
        /// The title, which stands there until the picture comes.
        title: String,
        /// The picture.
        picture: PictureRef,
    },
}

/// A place in the bar of places.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tab {
    /// Its name.
    pub name: String,
    /// Whether it is where the person is.
    pub here: bool,
    /// How it looks.
    pub look: Look,
    /// The source and the library it leads to: two media servers may each
    /// have one of the same name.
    pub library: Option<(String, String)>,
}

/// How a place looks in the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    /// Its name.
    #[default]
    Name,
    /// Its name, which gives way when the bar is full: a library's.
    Library,
    /// Its name beside the sign of a search.
    Search,
    /// A gear at the far end of the bar, with its name only while it has the
    /// focus: this television.
    Gear,
}

/// A card about something, as this television's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    /// Over the name, what it names.
    pub lead: String,
    /// Who it is about; empty for nobody.
    pub name: String,
    /// A line under the name, or in its place when it is about nobody.
    pub note: String,
    /// What the thing it is about is called; empty when not known.
    pub called: String,
    /// What is only looked up, in one quiet line low on the screen.
    pub quiet: Vec<String>,
    /// What was chosen under the card, while a question about it is open: it
    /// stays on the screen and takes no focus.
    pub chosen: Option<String>,
}

/// A title presented large. What the server did not send is left empty and
/// not drawn.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hero {
    /// Whether it is the title's own page, and not the home screen's.
    pub page: bool,
    /// Why it is here, above the title.
    pub eyebrow: String,
    /// The title.
    pub title: String,
    /// Which episode, under the title.
    pub line: String,
    /// The year, the length, the seasons.
    pub facts: String,
    /// What it is about.
    pub summary: String,
    /// How much of it was watched, in percent, and what is left, in words.
    pub reached: Option<(u8, String)>,
    /// What can be done with it.
    pub actions: Vec<Item>,
    /// The picture behind the whole screen.
    pub backdrop: Option<PictureRef>,
}

impl Band {
    /// How many things in the band take focus.
    #[must_use]
    pub fn length(&self) -> usize {
        match self {
            Band::Bar(tabs) => tabs.len(),
            Band::Check(_) => 1,
            _ => self.items().len(),
        }
    }

    /// The things of a row, or the actions of a title presented large.
    #[must_use]
    pub fn items(&self) -> &[Item] {
        match self {
            Band::Part(Part::Row(row)) => &row.items,
            Band::Hero(hero) => &hero.actions,
            Band::Question { answers, .. } => answers,
            Band::Pairing(pairing) => &pairing.actions,
            _ => &[],
        }
    }

    /// Whether choosing a film in the band means watching it, with no page
    /// of details before.
    #[must_use]
    pub fn at_once(&self) -> bool {
        match self {
            Band::Part(Part::Row(row)) => row.shape.pictured(),
            Band::Hero(_) => true,
            _ => false,
        }
    }

    /// The thing focus enters the band at.
    #[must_use]
    pub fn start(&self) -> usize {
        let in_use = match self {
            Band::Bar(tabs) => tabs.iter().position(|tab| tab.here),
            _ => self.items().iter().position(|item| item.here),
        };
        in_use.unwrap_or(0)
    }
}

/// Where the place at `column` of the bar of `before` is in the bar of
/// `after`: the libraries come, and what this account may not open goes,
/// while somebody walks along it.
#[must_use]
pub fn same_place(before: &[Band], after: &[Band], column: usize) -> Option<usize> {
    let (Some(Band::Bar(before)), Some(Band::Bar(after))) = (before.first(), after.first()) else {
        return None;
    };
    let was = before.get(column)?;
    after
        .iter()
        .position(|tab| tab.name == was.name && tab.library == was.library)
}

/// The pictures a screen needs, each with the id of its element. The one
/// behind the screen comes first, then from top to bottom.
#[must_use]
pub fn pictures(bands: &[Band]) -> Vec<(String, PictureRef)> {
    let behind = bands.iter().filter_map(|band| match band {
        Band::Hero(hero) => Some((BACKDROP.to_owned(), hero.backdrop.clone()?)),
        _ => None,
    });
    let tiles = bands.iter().enumerate().flat_map(|(row, band)| {
        let alone = match band {
            Band::Portrait { picture, .. } => {
                Some((art_id(Position { row, column: 0 }), picture.clone()))
            }
            _ => None,
        };
        let items = band.items().iter().enumerate();
        alone
            .into_iter()
            .chain(items.filter_map(move |(column, item)| {
                Some((art_id(Position { row, column }), item.picture.clone()?))
            }))
    });
    behind.take(1).chain(tiles).collect()
}

/// The id of the element behind the screen, for a title's own picture.
pub const BACKDROP: &str = "backdrop";

/// The length of every band, for [`crate::focus::Focus`].
#[must_use]
pub fn lengths(bands: &[Band]) -> Vec<usize> {
    bands.iter().map(Band::length).collect()
}

/// The id of the element of a band.
#[must_use]
pub fn band_id(row: usize) -> String {
    format!("band-{row}")
}

/// The id of the element that slides sideways inside a band.
#[must_use]
pub fn track_id(row: usize) -> String {
    format!("track-{row}")
}

/// The id of the element of a thing that takes focus.
#[must_use]
pub fn item_id(at: Position) -> String {
    format!("item-{}-{}", at.row, at.column)
}

/// The id of the element that shows a thing's picture.
#[must_use]
pub fn art_id(at: Position) -> String {
    format!("art-{}-{}", at.row, at.column)
}

/// Text made safe to put between tags or inside an attribute.
///
/// # Examples
///
/// ```
/// assert_eq!(paapeos_tv::draw::escaped("<a href=\"x\">&</a>"), "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;");
/// ```
#[must_use]
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The HTML of the bar of places; empty when there is none.
#[must_use]
pub fn bar_html(bands: &[Band]) -> String {
    let mut out = String::new();
    let Some(Band::Bar(tabs)) = bands.first() else {
        return out;
    };
    for (column, tab) in tabs.iter().enumerate() {
        let here = if tab.here { " here" } else { "" };
        let name = escaped(&tab.name);
        let (look, words) = match tab.look {
            Look::Name => ("", name),
            Look::Library => (" library", name),
            Look::Search => ("", format!("{SEARCH}{name}")),
            Look::Gear => (" gear", format!("<span>{name}</span>{GEAR}")),
        };
        let _ = write!(
            out,
            r#"<div class="item place{look}{here}" id="{}">{words}</div>"#,
            item_id(Position { row: 0, column })
        );
    }
    out
}

const SEARCH: &str =
    r#"<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="6.5"/><path d="M16 16l4.5 4.5"/></svg>"#;
/// A ring and the eight teeth around it.
const GEAR: &str = r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="5.4" stroke-width="3.6"/><circle cx="12" cy="12" r="8.8" stroke-width="3.4" stroke-linecap="butt" stroke-dasharray="3.456 3.456" stroke-dashoffset="1.728"/></svg>"#;
const PLAY: &str = r#"<svg viewBox="0 0 24 24"><path d="M6 3.5v17l14-8.5z"/></svg>"#;
const WATCHED: &str = r#"<span class="watched"><svg viewBox="0 0 24 24"><path d="M4.5 12.5l5 5 10-11"/></svg></span>"#;

/// The HTML of every band but the bar of places, which has an element of its
/// own ([`bar_html`]). Every text is escaped: a title a service sent is never
/// markup.
#[must_use]
pub fn html(bands: &[Band]) -> String {
    let mut out = String::new();
    for (row, band) in bands.iter().enumerate() {
        let id = band_id(row);
        match band {
            Band::Bar(_) => {}
            Band::Heading(name) => {
                let _ = write!(out, r#"<header class="band heading" id="{id}">"#);
                tag(&mut out, "h1", "", name);
                out.push_str("</header>");
            }
            Band::Hero(hero) => hero_html(&mut out, row, hero),
            Band::Pairing(pairing) => pairing_html(&mut out, row, pairing),
            Band::Part(Part::Row(part)) => row_html(&mut out, row, part),
            Band::Part(Part::Notice { title, tone, text }) => {
                let _ = write!(
                    out,
                    r#"<section class="band notice {}" id="{id}">"#,
                    tone_class(*tone)
                );
                tag(&mut out, "h2", "", title);
                tag(&mut out, "p", "text", text);
                out.push_str("</section>");
            }
            Band::Part(Part::Countdown {
                title,
                ends_at,
                seconds,
                action,
            }) => {
                let _ = write!(
                    out,
                    r#"<section class="band countdown" id="{id}" data-ends-at="{}" data-seconds="{seconds}">"#,
                    escaped(ends_at)
                );
                tag(&mut out, "h2", "", title);
                out.push_str(r#"<div class="cd-face">"#);
                out.push_str(r#"<svg class="cd-ring" viewBox="0 0 120 120" aria-hidden="true">"#);
                out.push_str(r#"<circle class="cd-track" cx="60" cy="60" r="54"/>"#);
                let _ = write!(
                    out,
                    r#"<circle class="cd-arc" id="cd-arc-{row}" cx="60" cy="60" r="54" stroke-dasharray="339.292" stroke-dashoffset="0"/>"#
                );
                out.push_str("</svg>");
                let _ = write!(
                    out,
                    r#"<strong class="cd-fig" id="cd-fig-{row}">{}</strong>"#,
                    escaped(&timer(*seconds))
                );
                out.push_str("</div>");
                let _ = write!(
                    out,
                    r#"<p class="note"><time datetime="{}">{}</time></p>"#,
                    escaped(ends_at),
                    escaped(&timestamp(ends_at))
                );
                let _ = write!(
                    out,
                    r#"<p class="cd-done" id="cd-done-{row}" role="status"></p>"#
                );
                if let Some(action) = action {
                    let _ = write!(
                        out,
                        r#"<p class="cd-act" id="cd-act-{row}" hidden><span class="action">{}</span></p>"#,
                        escaped(&action.label)
                    );
                }
                out.push_str("</section>");
            }
            Band::Part(Part::Reading {
                title,
                language,
                sentences,
            }) => {
                let _ = write!(out, r#"<section class="band reading" id="{id}">"#);
                tag(&mut out, "h2", "", title);
                let _ = write!(out, r#"<div class="rd" lang="{}">"#, escaped(language));
                for sentence in sentences {
                    out.push_str(r#"<p class="rd-s">"#);
                    for piece in &sentence.pieces {
                        out.push_str(&escaped(&piece.in_text()));
                    }
                    out.push_str("</p>");
                    if let Some(sense) = sentence.sense.as_deref().filter(|sense| !sense.is_empty())
                    {
                        tag(&mut out, "p", "rd-t", sense);
                    }
                }
                out.push_str("</div></section>");
            }
            Band::Facts(facts) => facts_html(&mut out, &id, facts),
            Band::Question {
                title,
                text,
                answers,
            } => {
                let _ = write!(out, r#"<section class="band ask" id="{id}">"#);
                tag(&mut out, "h2", "", title);
                tag(&mut out, "p", "text", text);
                let _ = write!(out, r#"<div class="track actions" id="{}">"#, track_id(row));
                for (column, answer) in answers.iter().enumerate() {
                    let _ = write!(
                        out,
                        r#"<article class="item action" id="{}">"#,
                        item_id(Position { row, column })
                    );
                    tag(&mut out, "h3", "", &answer.title);
                    out.push_str("</article>");
                }
                out.push_str("</div></section>");
            }
            Band::Check(check) => {
                let _ = write!(
                    out,
                    r#"<section class="band check" id="{id}"><div class="item result {}" id="{}">"#,
                    check.state.class(),
                    item_id(Position { row, column: 0 })
                );
                tag(&mut out, "span", "name", check.probe.name());
                tag(&mut out, "span", "state", check.state.word());
                tag(&mut out, "span", "value", &check.value);
                for line in &check.details {
                    tag(&mut out, "span", "more", line);
                }
                out.push_str("</div></section>");
            }
            Band::Message {
                title,
                text,
                detail,
                wrong,
            } => {
                let class = if *wrong { "failed" } else { "empty" };
                let _ = write!(out, r#"<section class="band notice {class}" id="{id}">"#);
                tag(&mut out, "h2", "", title);
                tag(&mut out, "p", "text", text);
                tag(&mut out, "p", "detail", detail.as_deref().unwrap_or(""));
                out.push_str("</section>");
            }
            Band::Portrait { title, picture } => {
                let _ = write!(out, r#"<aside class="band portrait" id="{id}">"#);
                let item = Item {
                    title: title.clone(),
                    picture: Some(picture.clone()),
                    ..Item::default()
                };
                art_html(&mut out, Position { row, column: 0 }, &item);
                out.push_str("</aside>");
            }
        }
    }
    out
}

fn facts_html(out: &mut String, id: &str, facts: &Facts) {
    let nobody = if facts.name.is_empty() { " nobody" } else { "" };
    let _ = write!(out, r#"<section class="band about{nobody}" id="{id}">"#);
    tag(out, "p", "lead", &facts.lead);
    if facts.name.is_empty() {
        tag(out, "h2", "", &facts.note);
    } else {
        tag(out, "h2", "", &facts.name);
        tag(out, "p", "role", &facts.note);
    }
    tag(out, "p", "called", &facts.called);
    out.push_str(r#"<ul class="quiet">"#);
    for fact in &facts.quiet {
        tag(out, "li", "", fact);
    }
    out.push_str("</ul>");
    tag(
        out,
        "p",
        "chosen",
        facts.chosen.as_deref().unwrap_or_default(),
    );
    out.push_str("</section>");
}

fn hero_html(out: &mut String, row: usize, hero: &Hero) {
    let page = if hero.page { " page" } else { "" };
    let _ = write!(
        out,
        r#"<section class="band hero{page}" id="{}">"#,
        band_id(row)
    );
    tag(out, "p", "eyebrow", &hero.eyebrow);
    tag(out, "h1", "", &hero.title);
    tag(out, "p", "which", &hero.line);
    tag(out, "p", "facts", &hero.facts);
    tag(out, "p", "summary", &hero.summary);
    if let Some((percent, left)) = &hero.reached {
        out.push_str(r#"<div class="reached">"#);
        share(out, *percent);
        tag(out, "span", "", left);
        out.push_str("</div>");
    }
    let _ = write!(out, r#"<div class="track actions" id="{}">"#, track_id(row));
    for (column, action) in hero.actions.iter().enumerate() {
        let plays = column == 0 && matches!(action.leads, Leads::Media(_) | Leads::Play(_));
        let _ = write!(
            out,
            r#"<article class="item action" id="{}">{}"#,
            item_id(Position { row, column }),
            if plays { PLAY } else { "" }
        );
        tag(out, "h3", "", &action.title);
        out.push_str("</article>");
    }
    out.push_str("</div></section>");
}

/// The line that says how much was watched. The width is an attribute of the
/// drawing: the page's rules allow no style inside the markup.
fn share(out: &mut String, percent: u8) {
    let _ = write!(
        out,
        r#"<svg class="share"><rect width="{}%" height="100%"/></svg>"#,
        percent.min(100)
    );
}

/// The picture of a thing, with what is said over it. Without a picture, or
/// until it comes, its title stands there.
fn art_html(out: &mut String, at: Position, item: &Item) {
    let _ = write!(out, r#"<div class="art" id="{}""#, art_id(at));
    if let Some(picture) = &item.picture {
        let _ = write!(out, r#" data-picture="{}""#, escaped(&picture.key()));
    }
    out.push('>');
    tag(out, "span", "name", &item.title);
    if item.watched {
        out.push_str(WATCHED);
    }
    if let Some(percent) = item.reached {
        share(out, percent);
    }
    out.push_str("</div>");
}

fn row_html(out: &mut String, row: usize, part: &Row) {
    let band = match part.shape {
        Shape::Control => "band row controls",
        Shape::Track => "band row choices",
        Shape::Season => "band row seasons",
        Shape::Request => "band row request",
        Shape::Subtitles => "band row subtitles",
        Shape::Language => "band row tongue",
        Shape::Ready => "band row tongue ready",
        Shape::Field => "band row keys input",
        Shape::Letters | Shape::Words => "band row keys",
        Shape::Best => "band row found",
        Shape::Chip => "band row chips",
        Shape::Computer => "band row computers",
        _ => "band row",
    };
    let _ = write!(out, r#"<section class="{band}" id="{}">"#, band_id(row));
    tag(out, "h2", "", &part.title);
    tag(out, "p", "note", part.note.as_deref().unwrap_or(""));
    let _ = write!(out, r#"<div class="track" id="{}">"#, track_id(row));
    things_html(out, row, part, 0);
    out.push_str("</div></section>");
}

/// The things of the row of a band from the one at `from` on, to be added to
/// those the page has already.
#[must_use]
pub fn items_html(bands: &[Band], row: usize, from: usize) -> String {
    let mut out = String::new();
    if let Some(Band::Part(Part::Row(part))) = bands.get(row) {
        things_html(&mut out, row, part, from);
    }
    out
}

fn things_html(out: &mut String, row: usize, part: &Row, from: usize) {
    let shape = match part.shape {
        Shape::Poster => "poster",
        Shape::Panel => "panel",
        Shape::Line => "line",
        Shape::Control => "control",
        Shape::Track => "choice",
        Shape::Still => "still",
        Shape::Cover => "cover",
        Shape::Episode => "episode",
        Shape::Season => "season",
        Shape::Request => "ticket",
        Shape::Subtitles | Shape::Language | Shape::Ready => "language",
        Shape::Field => "field",
        Shape::Letters => "letter",
        Shape::Words => "letter wide",
        Shape::Best => "best",
        Shape::Chip => "chip",
        Shape::Game => "game",
        Shape::Computer => "computer",
    };
    for (column, item) in part.items.iter().enumerate().skip(from) {
        let at = Position { row, column };
        let _ = write!(
            out,
            r#"<article class="item {shape}{}{}{}" id="{}">"#,
            sign(&item.leads),
            if item.here { " here" } else { "" },
            match &item.standing {
                Some(standing) if standing.large && standing.button.is_some() => " large opens",
                Some(standing) if standing.large => " large",
                Some(standing) if standing.button.is_some() => " opens",
                _ => "",
            },
            item_id(at)
        );
        if matches!(part.shape, Shape::Request | Shape::Best) {
            card_html(out, at, part.shape, item);
        } else if part.shape == Shape::Game {
            art_html(out, at, item);
        } else if part.shape.pictured() {
            art_html(out, at, item);
            // The way to more titles is not a title: its name is said once.
            if !matches!(
                item.leads,
                Leads::Media(crate::media::Target::Library { .. })
            ) {
                item_html(out, item);
            }
        } else if matches!(
            item.leads,
            crate::page::Leads::Media(crate::media::Target::Film { .. })
        ) || matches!(item.leads, crate::page::Leads::Nowhere)
            && part.shape == Shape::Poster
            && item.subtitle.is_none()
            && item.eyebrow.is_none()
            && !item.lines.is_empty()
        {
            tag(out, "h3", "", &item.title);
        } else {
            if item.picture.is_some() {
                art_html(out, at, item);
            }
            item_html(out, item);
        }
        out.push_str("</article>");
    }
}

/// A card of the requests or of the search: a picture, when the server has
/// one, the words, and how far it is.
fn card_html(out: &mut String, at: Position, shape: Shape, item: &Item) {
    let empty = Standing::default();
    let standing = item.standing.as_deref().unwrap_or(&empty);
    let subtitle = item.subtitle.as_deref().unwrap_or("");
    if shape == Shape::Request || item.picture.is_some() {
        art_html(out, at, item);
    }
    out.push_str(r#"<div class="words">"#);
    tag(out, "h3", "", &item.title);
    tag(out, "p", "meta", &standing.meta);
    if shape == Shape::Best {
        for line in &item.lines {
            tag(out, "p", "summary", line);
        }
    } else {
        let class = if standing.needs {
            "state needs"
        } else {
            "state"
        };
        tag(out, "p", class, subtitle);
    }
    out.push_str(r#"<div class="does">"#);
    tag(
        out,
        "span",
        "open",
        standing.button.as_deref().unwrap_or(""),
    );
    if shape == Shape::Best {
        tag(out, "span", "then", standing.time.as_deref().unwrap_or(""));
    }
    out.push_str("</div></div>");
    if shape != Shape::Request || (item.reached.is_none() && standing.step.is_none()) {
        return;
    }
    out.push_str(r#"<div class="far">"#);
    if let Some(percent) = item.reached {
        out.push_str(r#"<div class="amount">"#);
        tag(out, "b", "", &format!("{percent}%"));
        tag(out, "span", "", standing.time.as_deref().unwrap_or(""));
        out.push_str("</div>");
        share(out, percent);
    }
    if let Some(now) = standing.step {
        out.push_str(r#"<ol class="steps">"#);
        for (step, name) in standing.names.iter().enumerate() {
            let class = match step.cmp(&now) {
                std::cmp::Ordering::Less => "done",
                std::cmp::Ordering::Equal => "now",
                std::cmp::Ordering::Greater => "to-come",
            };
            tag(out, "li", class, name);
        }
        out.push_str("</ol>");
    }
    out.push_str("</div>");
}

/// The sign-in place: the digits on the moon, and the sheet under the name of
/// the application.
fn pairing_html(out: &mut String, row: usize, pairing: &crate::signin::Pairing) {
    let id = band_id(row);
    let over = if pairing.address.is_none() {
        " over"
    } else {
        ""
    };
    let _ = write!(out, r#"<section class="band pairing{over}" id="{id}">"#);
    if let Some((digits, name)) = &pairing.digits {
        let long = if digits.chars().count() > 2 {
            " long"
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<p class="digits{long}" role="img" aria-label="{}">{}</p>"#,
            escaped(name),
            escaped(digits)
        );
    }
    out.push_str(r#"<div class="stack"><p class="mark">paapeOS</p><div class="leaf">"#);
    tag(out, "h1", "", &pairing.title);
    out.push_str(r#"<div class="ways">"#);
    if let Some(picture) = &pairing.picture {
        // In rem, of which a screen 1920 pixels wide has 96.
        let side = f64::from(picture.side) / 20.0;
        let _ = write!(
            out,
            r#"<div class="qr"><img alt="" src="{}" style="width:{side}rem;height:{side}rem"></div>"#,
            escaped(&picture.src)
        );
    }
    out.push_str(r#"<div class="lines">"#);
    for line in &pairing.lines {
        let _ = write!(out, "<p>{}", escaped(&line.before));
        if !line.strong.is_empty() {
            let _ = write!(out, "<b>{}</b>", escaped(&line.strong));
        }
        let _ = write!(out, "{}</p>", escaped(&line.after));
    }
    out.push_str("</div></div>");
    if let Some((label, address)) = &pairing.address {
        let _ = write!(
            out,
            r#"<p class="address"><span>{}</span><b>{}</b></p>"#,
            escaped(label),
            escaped(address)
        );
    }
    for (column, action) in pairing.actions.iter().enumerate() {
        let _ = write!(
            out,
            r#"<article class="item again" id="{}">"#,
            item_id(Position { row, column })
        );
        tag(out, "h3", "", &action.title);
        out.push_str("</article>");
    }
    out.push_str("</div></div></section>");
}

/// The class that gives a control over a film its picture.
fn sign(leads: &crate::page::Leads) -> &'static str {
    use crate::media::Control;
    match leads {
        crate::page::Leads::Play(
            crate::games::Play::Computer(_) | crate::games::Play::GiveBack(_),
        ) => " machine",
        crate::page::Leads::Play(crate::games::Play::Console(_)) => " console",
        crate::page::Leads::Playback(control) => match control {
            Control::Toggle | Control::Pause | Control::Resume => " toggle",
            Control::Jump(by) if *by < 0 => " back",
            Control::Jump(_) => " on",
            Control::Choose => " choose",
            Control::Audio(_) | Control::Subtitle(_) | Control::NoSubtitles => "",
        },
        _ => "",
    }
}

fn item_html(out: &mut String, item: &Item) {
    tag(out, "p", "eyebrow", item.eyebrow.as_deref().unwrap_or(""));
    tag(out, "h3", "", &item.title);
    tag(out, "p", "subtitle", item.subtitle.as_deref().unwrap_or(""));
    if let Some((health, label)) = &item.status {
        // The state is a word next to its colour, never the colour alone.
        tag(
            out,
            "p",
            &format!("status {}", health_class(*health)),
            label,
        );
    }
    for line in &item.lines {
        tag(out, "p", "more", line);
    }
    tag(out, "p", "footer", item.footer.as_deref().unwrap_or(""));
}

/// An element with escaped text; nothing at all when the text is empty.
fn tag(out: &mut String, name: &str, class: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let _ = if class.is_empty() {
        write!(out, "<{name}>{}</{name}>", escaped(text))
    } else {
        write!(out, r#"<{name} class="{class}">{}</{name}>"#, escaped(text))
    };
}

fn health_class(health: Health) -> &'static str {
    match health {
        Health::Up => "up",
        Health::Degraded => "degraded",
        Health::Down => "down",
        Health::Unknown => "unknown",
    }
}

fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Good => "good",
        Tone::NotConfigured => "not-configured",
        Tone::Failed => "failed",
        _ => "empty",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnosis::{Probe, State};

    fn item(title: &str) -> Item {
        Item {
            title: title.into(),
            ..Item::default()
        }
    }

    #[test]
    fn every_thing_that_takes_focus_has_its_element() {
        let bands = vec![
            Band::Question {
                title: "Leave?".into(),
                text: String::new(),
                answers: vec![item("Stay"), item("Leave")],
            },
            Band::Message {
                title: "Server".into(),
                text: "No server.".into(),
                detail: None,
                wrong: true,
            },
            Band::Part(Part::Row(Row {
                title: "Libraries".into(),
                note: None,
                shape: Shape::Poster,
                items: vec![item("Films"), item("Series"), item("Music")],
            })),
            Band::Check(Check::waiting(Probe::Server)),
        ];
        assert_eq!(lengths(&bands), [2, 0, 3, 1]);
        let html = html(&bands);
        for (row, length) in lengths(&bands).into_iter().enumerate() {
            assert!(html.contains(&format!(r#"id="{}""#, band_id(row))));
            for column in 0..length {
                let id = format!(r#"id="{}""#, item_id(Position { row, column }));
                assert_eq!(html.matches(&id).count(), 1, "{id}");
            }
            let beyond = item_id(Position {
                row,
                column: length,
            });
            assert!(!html.contains(&format!(r#"id="{beyond}""#)));
        }
        assert!(html
            .contains(r#"<article class="item poster" id="item-2-1"><h3>Series</h3></article>"#));
        assert!(html.contains(r#"<span class="state">WAITING</span>"#));
    }

    #[test]
    fn a_countdown_band_has_its_ring_figures_end_and_action() {
        let bands = vec![Band::Part(Part::Countdown {
            title: "Rest <now>".into(),
            ends_at: "2027-01-01T00:01:30Z".into(),
            seconds: 90,
            action: Some(paapeos_core::presentation::ui::Action {
                label: "Next set".into(),
                url: "https://gym.example.org/next".into(),
                target: None,
            }),
        })];
        let drawn = html(&bands);
        assert!(drawn.contains(
            r#"<section class="band countdown" id="band-0" data-ends-at="2027-01-01T00:01:30Z" data-seconds="90">"#
        ), "{drawn}");
        assert!(drawn.contains("<h2>Rest &lt;now&gt;</h2>"), "{drawn}");
        assert!(drawn.contains(r#"id="cd-fig-0">1:30</strong>"#), "{drawn}");
        assert!(drawn.contains(r#"id="cd-arc-0""#), "{drawn}");
        assert!(
            drawn.contains(r#"<span class="action">Next set</span>"#),
            "{drawn}"
        );
        assert_eq!(lengths(&bands), [0]);
    }

    #[test]
    fn a_reading_band_has_its_sentences_readings_in_parentheses_and_sense() {
        use paapeos_core::presentation::ui::{ReadingPiece, ReadingSentence};
        let bands = vec![Band::Part(Part::Reading {
            title: "Lesson <now>".into(),
            language: "ja".into(),
            sentences: vec![ReadingSentence {
                pieces: vec![
                    ReadingPiece {
                        text: "こんにちは".into(),
                        reading: Some("konnichiwa".into()),
                        target: None,
                    },
                    ReadingPiece {
                        text: "。".into(),
                        reading: None,
                        target: None,
                    },
                ],
                sense: Some("Hello.".into()),
            }],
        })];
        let drawn = html(&bands);
        assert!(
            drawn.contains(r#"<section class="band reading" id="band-0">"#),
            "{drawn}"
        );
        assert!(drawn.contains("<h2>Lesson &lt;now&gt;</h2>"), "{drawn}");
        assert!(drawn.contains(r#"<div class="rd" lang="ja">"#), "{drawn}");
        assert!(
            drawn.contains(r#"<p class="rd-s">こんにちは (konnichiwa)。</p>"#),
            "{drawn}"
        );
        assert!(drawn.contains(r#"<p class="rd-t">Hello.</p>"#), "{drawn}");
        assert_eq!(lengths(&bands), [0]);
    }

    #[test]
    fn what_a_service_sent_is_never_markup() {
        let hostile = "<img src=x onerror=alert(1)>\"'&";
        let bands = vec![
            Band::Heading(hostile.into()),
            Band::Facts(Facts {
                lead: hostile.into(),
                name: hostile.into(),
                note: hostile.into(),
                called: hostile.into(),
                quiet: vec![hostile.into()],
                chosen: Some(hostile.into()),
            }),
            Band::Question {
                title: hostile.into(),
                text: hostile.into(),
                answers: vec![item(hostile)],
            },
            Band::Hero(Hero {
                eyebrow: hostile.into(),
                title: hostile.into(),
                line: hostile.into(),
                facts: hostile.into(),
                summary: hostile.into(),
                reached: Some((40, hostile.into())),
                actions: vec![item(hostile)],
                ..Hero::default()
            }),
            Band::Part(Part::Row(Row {
                title: hostile.into(),
                note: Some(hostile.into()),
                shape: Shape::Line,
                items: vec![Item {
                    title: hostile.into(),
                    eyebrow: Some(hostile.into()),
                    subtitle: Some(hostile.into()),
                    lines: vec![hostile.into()],
                    status: Some((Health::Up, hostile.into())),
                    footer: Some(hostile.into()),
                    ..Item::default()
                }],
            })),
            Band::Part(Part::Notice {
                title: hostile.into(),
                tone: Tone::Failed,
                text: hostile.into(),
            }),
            Band::Check(Check {
                probe: Probe::Player,
                state: State::Failed,
                value: hostile.into(),
                details: vec![hostile.into()],
            }),
            Band::Message {
                title: hostile.into(),
                text: hostile.into(),
                detail: Some(hostile.into()),
                wrong: false,
            },
        ];
        let html = html(&bands);
        assert!(!html.contains("<img"));
        assert!(!html.contains("onerror=alert(1)>"));
        assert_eq!(
            html.matches("&lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp;")
                .count(),
            32
        );
        let bar = [Band::Bar(vec![Tab {
            name: hostile.into(),
            ..Tab::default()
        }])];
        assert!(!bar_html(&bar).contains("<img"));
    }

    fn seen(item: &str, kind: &'static str) -> PictureRef {
        PictureRef {
            source: "films".into(),
            item: item.into(),
            kind,
            width: 480,
        }
    }

    fn shelf(shape: Shape, items: Vec<Item>) -> Band {
        Band::Part(Part::Row(Row {
            title: "Continue watching".into(),
            note: None,
            shape,
            items,
        }))
    }

    #[test]
    fn the_bar_of_places_is_apart_and_says_where_the_person_is() {
        let tab = |name: &str| Tab {
            name: name.into(),
            ..Tab::default()
        };
        let bands = vec![
            Band::Bar(vec![
                tab("Home"),
                Tab {
                    here: true,
                    look: Look::Library,
                    ..tab("Films")
                },
                Tab {
                    look: Look::Search,
                    ..tab("Search")
                },
                Tab {
                    look: Look::Gear,
                    ..tab("This television")
                },
            ]),
            Band::Heading("Films".into()),
        ];
        assert_eq!(lengths(&bands), [4, 0]);
        assert_eq!(bands[0].start(), 1);
        let bar = bar_html(&bands);
        assert!(bar.contains(r#"<div class="item place" id="item-0-0">Home</div>"#));
        assert!(bar.contains(r#"<div class="item place library here" id="item-0-1">Films</div>"#));
        assert_eq!(bar.matches("<svg").count(), 2, "{bar}");
        assert!(bar.contains(
            r#"<div class="item place gear" id="item-0-3"><span>This television</span><svg"#
        ));
        // The rows keep their numbers, and the bar is not among them.
        assert_eq!(
            html(&bands),
            r#"<header class="band heading" id="band-1"><h1>Films</h1></header>"#
        );
        assert_eq!(bar_html(&bands[1..]), "");
        // A bar that changed under somebody's focus.
        let earlier = [Band::Bar(vec![tab("Home"), tab("Library"), tab("Search")])];
        assert_eq!(same_place(&bands, &earlier, 2), Some(2));
        assert_eq!(same_place(&earlier, &bands, 1), None);
        assert_eq!(same_place(&[bands[0].clone()], &bands[1..], 0), None);
        let without = [Band::Bar(vec![tab("Home"), tab("Search")])];
        assert_eq!(same_place(&bands, &without, 2), Some(1));
        // Two media servers, each with its films.
        let of = |source: &str| Tab {
            library: Some((source.into(), "1".into())),
            ..tab("Films")
        };
        let two = [Band::Bar(vec![tab("Home"), of("a"), of("b")])];
        assert_eq!(same_place(&two, &two, 2), Some(2));
        let one = [Band::Bar(vec![tab("Home"), of("b")])];
        assert_eq!(same_place(&two, &one, 2), Some(1));
        assert_eq!(same_place(&two, &one, 1), None);
    }

    #[test]
    fn a_title_presented_large_has_its_words_its_line_and_its_actions() {
        let hero = Hero {
            eyebrow: "Continue where you left off".into(),
            title: "Three Glass Moons".into(),
            line: "Season 2, episode 5: The map on the wall".into(),
            reached: Some((52, "23 min left".into())),
            actions: vec![
                Item {
                    leads: Leads::Media(crate::media::Target::Catalog),
                    ..item("Continue")
                },
                item("Episodes"),
            ],
            backdrop: Some(seen("7", "backdrop")),
            ..Hero::default()
        };
        let bands = vec![Band::Bar(vec![Tab::default()]), Band::Hero(hero.clone())];
        assert_eq!(lengths(&bands), [1, 2]);
        assert!(bands[1].at_once());
        let drawn = html(&bands);
        assert!(drawn.contains(r#"<section class="band hero" id="band-1">"#));
        assert!(drawn.contains("<h1>Three Glass Moons</h1>"));
        assert!(drawn.contains(r#"<rect width="52%" height="100%"/></svg><span>23 min left"#));
        assert!(drawn.contains(r#"<article class="item action" id="item-1-0"><svg"#));
        assert!(drawn.contains(r#"id="item-1-1"><h3>Episodes</h3>"#));
        assert!(!drawn.contains("summary"), "nothing was sent: {drawn}");
        assert_eq!(
            pictures(&bands),
            [(BACKDROP.to_owned(), seen("7", "backdrop"))]
        );
        let page = Band::Hero(Hero { page: true, ..hero });
        assert!(html(&[page]).contains(r#"class="band hero page""#));
    }

    #[test]
    fn a_portrait_and_the_best_answer_have_their_picture_and_no_focus_of_its_own() {
        let bands = vec![
            Band::Portrait {
                title: "A <Film>".into(),
                picture: seen("movie-7", "poster"),
            },
            Band::Part(Part::Row(Row {
                title: String::new(),
                note: None,
                shape: Shape::Best,
                items: vec![Item {
                    picture: Some(seen("movie-8", "poster")),
                    ..item("Another")
                }],
            })),
        ];
        assert_eq!(lengths(&bands), [0, 1]);
        let ids: Vec<_> = pictures(&bands).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["art-0-0", "art-1-0"]);
        let html = html(&bands);
        assert!(html.contains(
            r#"<aside class="band portrait" id="band-0"><div class="art" id="art-0-0" data-picture="films|movie-7|poster|480"><span class="name">A &lt;Film&gt;</span></div></aside>"#
        ), "{html}");
        assert!(html.contains(r#"id="art-1-0" data-picture="films|movie-8|poster|480""#));
    }

    #[test]
    fn a_tile_asks_for_its_picture_and_says_how_far_it_was_watched() {
        let bands = vec![
            shelf(
                Shape::Still,
                vec![
                    Item {
                        picture: Some(seen("a\"b", "still")),
                        reached: Some(55),
                        subtitle: Some("S1 E7, 11 min left".into()),
                        ..item("The Fox and the Clock")
                    },
                    item("No picture"),
                ],
            ),
            shelf(
                Shape::Episode,
                vec![Item {
                    watched: true,
                    here: true,
                    picture: Some(seen("9", "still")),
                    ..item("4. The six o'clock train")
                }],
            ),
        ];
        let html = html(&bands);
        assert!(
            html.contains(r#"id="art-0-0" data-picture="films|a&quot;b|still|480"><span"#),
            "{html}"
        );
        assert!(html.contains(r#"<rect width="55%""#));
        assert!(html.contains(r#"id="art-0-1"><span class="name">No picture</span></div>"#));
        assert!(html.contains(r#"<article class="item episode here""#));
        assert_eq!(html.matches(r#"class="watched""#).count(), 1);
        assert!(!html.contains("style="), "the page's rules refuse it");
        assert_eq!(
            pictures(&bands)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            ["art-0-0", "art-1-0"]
        );
        assert!(bands[0].at_once());
        assert!(!shelf(Shape::Poster, vec![]).at_once());
    }

    #[test]
    fn empty_texts_leave_no_empty_elements() {
        let bands = vec![Band::Part(Part::Row(Row {
            title: String::new(),
            note: None,
            shape: Shape::Panel,
            items: vec![Item::default()],
        }))];
        assert_eq!(
            html(&bands),
            r#"<section class="band row" id="band-0"><div class="track" id="track-0"><article class="item panel" id="item-0-0"></article></div></section>"#
        );
    }

    #[test]
    fn the_controls_of_a_film_have_pictures_and_no_frame() {
        use crate::media::Control;
        let control = |title: &str, control| Item {
            title: title.to_owned(),
            leads: crate::page::Leads::Playback(control),
            ..Item::default()
        };
        let row = |shape, items| {
            Band::Part(Part::Row(Row {
                title: String::new(),
                note: None,
                shape,
                items,
            }))
        };
        let html = html(&[
            row(
                Shape::Control,
                vec![
                    control("Back 10 s", Control::Jump(-10_000)),
                    control("Pause / resume", Control::Toggle),
                    control("On 30 s", Control::Jump(30_000)),
                    control("Sound and subtitles", Control::Choose),
                ],
            ),
            row(
                Shape::Track,
                vec![control("English 5.1", Control::Audio(1))],
            ),
        ]);
        for class in [
            "band row controls",
            "item control back",
            "item control toggle",
            "item control on",
            "item control choose",
            "band row choices",
            "item choice\"",
        ] {
            assert!(html.contains(class), "{class}: {html}");
        }
        // Each is still named, for who does not see the picture.
        assert!(html.contains("<h3>Back 10 s</h3>"), "{html}");
        // Every picture the page asks for is in its style.
        let style = include_str!("../app/tv.css");
        for picture in ["back", "toggle", "on", "choose"] {
            assert!(style.contains(&format!(".control.{picture}")), "{picture}");
        }
    }
}
