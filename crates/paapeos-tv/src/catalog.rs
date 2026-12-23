//! What the media servers hold, in the shape a television needs: the home
//! screen, a library, a series with its seasons and episodes, a film.
//!
//! The server answers titles (`GET /api/v1/media/home`, `.../titles/...`,
//! `.../title/...`); this turns them into the bands the screen draws and the
//! words on them. What a title does not say is left out: no field is
//! guessed. A film or an episode leads to watching it; a series or a season
//! leads to its page.

use crate::draw::{Band, Hero};
use crate::media::Target;
use crate::page::{Item, Leads, Part, PictureRef, Row, Shape};
use serde::Deserialize;

/// Chooses between the sentence in English and in Portuguese.
pub type Tr = fn(&'static str, &'static str) -> &'static str;

/// How many posters stand side by side in a library.
pub const ACROSS: usize = 8;

/// How many pictures the server gives in one answer.
pub const GROUP: usize = 24;

/// The answer of `GET /api/v1/media/home`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Home {
    /// The title to present large.
    #[serde(default)]
    pub hero: Option<Chosen>,
    /// The shelves, in order. Required, so that the body of a refusal is not
    /// read as an empty home.
    pub shelves: Vec<Shelf>,
    /// The media servers that were asked.
    #[serde(default)]
    pub sources: Vec<Asked>,
}

/// A title with the source it is in.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Chosen {
    /// Source identifier.
    pub source: String,
    /// The title.
    pub title: Title,
}

/// A media server that was asked for its shelves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asked {
    /// Source identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Why it has no shelves, or not all of them, when something of it did
    /// not answer.
    #[serde(default)]
    pub error: Option<String>,
}

/// One shelf of the home screen.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Shelf {
    /// `continue`, `recent` or `library`.
    pub kind: String,
    /// Source identifier.
    pub source: String,
    /// The library's own name.
    #[serde(default)]
    pub title: Option<String>,
    /// Library identifier.
    #[serde(default)]
    pub library: Option<String>,
    /// The titles, in order.
    #[serde(default)]
    pub items: Vec<Title>,
    /// Whether the library holds more than the shelf shows.
    #[serde(default)]
    pub more: bool,
}

/// What a [`Title`] is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A film.
    Film,
    /// A series.
    Series,
    /// A season of a series.
    Season,
    /// An episode.
    Episode,
    /// Something a newer server knows.
    #[default]
    #[serde(other)]
    Other,
}

/// A film, a series, a season or an episode, as far as its source tells.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Title {
    /// Item identifier, opaque.
    pub id: String,
    /// What it is.
    pub kind: Kind,
    /// Its name.
    pub title: String,
    /// The library it is in.
    #[serde(default)]
    pub library: Option<String>,
    /// The year it came out.
    #[serde(default)]
    pub year: Option<u64>,
    /// What it is about.
    #[serde(default)]
    pub summary: Option<String>,
    /// How long it is.
    #[serde(default)]
    pub minutes: Option<u64>,
    /// The name of its series.
    #[serde(default)]
    pub series: Option<String>,
    /// The identifier of its series.
    #[serde(default)]
    pub series_id: Option<String>,
    /// The number of its season.
    #[serde(default)]
    pub season: Option<u32>,
    /// Its number in the season.
    #[serde(default)]
    pub episode: Option<u32>,
    /// Seasons of a series, episodes of a season.
    #[serde(default)]
    pub children: Option<u32>,
    /// Episodes not watched, of a series or a season.
    #[serde(default)]
    pub unwatched: Option<u32>,
    /// Whether a film or an episode was watched.
    #[serde(default)]
    pub watched: Option<bool>,
    /// The point reached, in seconds.
    #[serde(default)]
    pub position_secs: Option<u64>,
    /// The pictures that exist: `poster`, `backdrop`, `still`.
    #[serde(default)]
    pub pictures: Vec<String>,
    /// The ids public databases give it; of an episode, its series'.
    #[serde(default)]
    pub ids: Ids,
}

/// A title in the public databases.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Ids {
    /// The Movie Database.
    #[serde(default)]
    pub tmdb: Option<u64>,
    /// `TheTVDB`.
    #[serde(default)]
    pub tvdb: Option<u64>,
    /// `IMDb`.
    #[serde(default)]
    pub imdb: Option<String>,
}

/// The answer of `GET /api/v1/media/catalog/{source}/titles/{library}`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct TitlePage {
    /// The films or the series, in order.
    pub items: Vec<Title>,
    /// Where the next page begins.
    #[serde(default)]
    pub next_offset: Option<u64>,
}

/// The answer of `GET /api/v1/media/catalog/{source}/title/{item}`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Detail {
    /// The title itself.
    pub title: Title,
    /// The episode to watch next, of a series or a season.
    #[serde(default)]
    pub next: Option<Title>,
    /// The seasons of a series, the episodes of a season.
    #[serde(default)]
    pub children: Vec<Title>,
}

/// The answer of `GET /api/v1/media/catalog/{source}/pictures`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Pictures {
    /// Those it has.
    pub pictures: Vec<Picture>,
    /// The items it has none of.
    #[serde(default)]
    pub missing: Vec<String>,
}

/// One picture, as text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Picture {
    /// Item identifier.
    pub item: String,
    /// Its media type.
    #[serde(rename = "type")]
    pub content_type: String,
    /// The bytes, in base64.
    pub data: String,
}

impl Picture {
    /// The picture as an address a style can hold; `None` when it is not a
    /// picture, or not plain base64, which could end the address early.
    #[must_use]
    pub fn address(&self) -> Option<String> {
        let kind = ["image/jpeg", "image/png", "image/webp"]
            .into_iter()
            .find(|kind| *kind == self.content_type)?;
        let plain = !self.data.is_empty()
            && self
                .data
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
        plain.then(|| format!("url(\"data:{kind};base64,{}\")", self.data))
    }
}

/// The pictures to ask for, in the groups the server answers at once: of one
/// source, kind and width, at most [`GROUP`], none twice, in the order they
/// are on the screen.
#[must_use]
pub fn groups(wanted: &[PictureRef]) -> Vec<Vec<PictureRef>> {
    let mut groups: Vec<Vec<PictureRef>> = Vec::new();
    for picture in wanted {
        let alike = |group: &Vec<PictureRef>| {
            let first = &group[0];
            (&first.source, first.kind, first.width)
                == (&picture.source, picture.kind, picture.width)
        };
        if groups.iter().any(|group| group.contains(picture)) {
            continue;
        }
        match groups
            .iter_mut()
            .find(|group| group.len() < GROUP && alike(group))
        {
            Some(group) => group.push(picture.clone()),
            None => groups.push(vec![picture.clone()]),
        }
    }
    groups
}

/// A library of the house, for the bar of places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    /// Source identifier.
    pub source: String,
    /// Library identifier.
    pub library: String,
    /// Its own name.
    pub title: String,
}

impl Library {
    /// The first page of the library.
    #[must_use]
    pub fn target(&self) -> Target {
        Target::Library {
            source: self.source.clone(),
            library: self.library.clone(),
            title: self.title.clone(),
            offset: 0,
        }
    }
}

impl Shelf {
    fn library(&self) -> Option<Library> {
        Some(Library {
            source: self.source.clone(),
            library: self.library.clone()?,
            title: self.title.clone()?,
        })
    }
}

/// A sentence with a number in it.
fn count(sentence: &str, n: impl std::fmt::Display) -> String {
    sentence.replace("{n}", &n.to_string())
}

impl Title {
    fn has(&self, kind: &str) -> bool {
        self.pictures.iter().any(|picture| picture == kind)
    }

    fn picture(&self, source: &str, kind: &'static str, width: u32) -> Option<PictureRef> {
        self.has(kind).then(|| PictureRef {
            source: source.to_owned(),
            item: self.id.clone(),
            kind,
            width,
        })
    }

    /// A wide picture of it: of the moment, else of the title, else none.
    fn wide(&self, source: &str) -> Option<PictureRef> {
        self.picture(source, "still", 480)
            .or_else(|| self.picture(source, "backdrop", 480))
    }

    /// The name a person looks for: of an episode or a season, the series'.
    fn name(&self) -> &str {
        self.series.as_deref().unwrap_or(&self.title)
    }

    /// The point reached, when it was begun and not finished.
    fn begun(&self) -> Option<u64> {
        self.position_secs
            .filter(|at| *at > 0 && self.watched != Some(true))
    }

    /// How much was watched, in percent, and the minutes left. Both need the
    /// length.
    fn reached(&self) -> Option<(u8, u64)> {
        let at = self.begun()?;
        let whole = self.minutes.filter(|minutes| *minutes > 0)? * 60;
        let at = at.min(whole);
        let percent = u8::try_from(at * 100 / whole).unwrap_or(100);
        Some((percent.max(1), (whole - at).div_ceil(60).max(1)))
    }

    /// "S2 E5".
    fn number(&self, tr: Tr) -> Option<String> {
        Some(
            tr("S{s} E{e}", "T{s} E{e}")
                .replace("{s}", &self.season?.to_string())
                .replace("{e}", &self.episode?.to_string()),
        )
    }

    /// "Season 2, episode 5: The map on the wall", of an episode.
    fn place(&self, tr: Tr) -> String {
        if self.kind != Kind::Episode {
            return String::new();
        }
        match (self.season, self.episode) {
            (Some(season), Some(episode)) => {
                tr("Season {s}, episode {e}", "Temporada {s}, episódio {e}")
                    .replace("{s}", &season.to_string())
                    .replace("{e}", &episode.to_string())
                    + ": "
                    + &self.title
            }
            _ => self.title.clone(),
        }
    }

    /// The year and the length.
    fn facts(&self, tr: Tr) -> String {
        let mut facts = Vec::new();
        facts.extend(self.year.map(|year| year.to_string()));
        facts.extend(self.minutes.map(|n| count(tr("{n} min", "{n} min"), n)));
        facts.join(", ")
    }

    /// Where choosing it leads.
    fn leads(&self, source: &str, tr: Tr) -> Leads {
        match self.kind {
            Kind::Film | Kind::Episode => Leads::Media(self.film(source, tr)),
            Kind::Series | Kind::Season => self.page(source),
            Kind::Other => Leads::Nowhere,
        }
    }

    /// Watching it.
    fn film(&self, source: &str, tr: Tr) -> Target {
        Target::Film {
            source: source.to_owned(),
            library: self.library.clone().unwrap_or_default(),
            item: self.id.clone(),
            title: match (&self.series, self.number(tr)) {
                (Some(series), Some(number)) => format!("{series}, {number}"),
                (Some(series), None) => format!("{series}: {}", self.title),
                (None, _) => self.title.clone(),
            },
        }
    }

    /// Its own page.
    fn page(&self, source: &str) -> Leads {
        Leads::Title {
            source: source.to_owned(),
            item: self.id.clone(),
            title: self.name().to_owned(),
        }
    }

    /// The page of its series, of an episode.
    fn series_page(&self, source: &str) -> Option<Leads> {
        Some(Leads::Title {
            source: source.to_owned(),
            item: self.series_id.clone()?,
            title: self.name().to_owned(),
        })
    }

    fn tile(&self, source: &str, tr: Tr) -> Item {
        Item {
            title: self.name().to_owned(),
            leads: self.leads(source, tr),
            reached: self.reached().map(|(percent, _)| percent),
            watched: self.watched == Some(true) || self.unwatched == Some(0),
            ..Item::default()
        }
    }

    /// A tile of what was begun: "S1 E7, 11 min left".
    fn begun_tile(&self, source: &str, tr: Tr) -> Item {
        let what = match self.kind {
            Kind::Film => Some(tr("Film", "Filme").to_owned()),
            _ => self.number(tr),
        };
        let left = match self.reached() {
            Some((_, left)) => Some(count(tr("{n} min left", "faltam {n} min"), left)),
            None if self.kind == Kind::Episode && self.begun().is_none() => {
                Some(tr("next", "próximo").to_owned())
            }
            None => None,
        };
        let words: Vec<String> = what.into_iter().chain(left).collect();
        Item {
            subtitle: (!words.is_empty()).then(|| words.join(", ")),
            picture: self.wide(source),
            ..self.tile(source, tr)
        }
    }

    /// A tile with its poster: a film's year, what is left of a series.
    fn cover(&self, source: &str, tr: Tr) -> Item {
        let year = self.year.map(|year| year.to_string());
        let left = self
            .unwatched
            .filter(|n| *n > 0)
            .map(|n| count(tr("{n} left to watch", "faltam {n} para ver"), n));
        Item {
            subtitle: match self.kind {
                Kind::Episode => self.number(tr).or(year),
                Kind::Season => Some(self.season_name(tr)),
                Kind::Series => left.or(year),
                Kind::Film | Kind::Other => year,
            },
            picture: self.picture(source, "poster", 320),
            ..self.tile(source, tr)
        }
    }

    /// "Season 2", in the viewer's language; the specials by their own name.
    fn season_name(&self, tr: Tr) -> String {
        match self.season {
            Some(n) if n > 0 => count(tr("Season {n}", "Temporada {n}"), n),
            _ => self.title.clone(),
        }
    }
}

fn shelf(title: String, note: Option<String>, shape: Shape, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title,
        note,
        shape,
        items,
    }))
}

/// A tile with only words, that leads somewhere.
fn step(title: &str, leads: Leads) -> Item {
    Item {
        title: title.to_owned(),
        leads,
        ..Item::default()
    }
}

/// The libraries the home screen names, for the bar of places.
#[must_use]
pub fn libraries(home: &Home) -> Vec<Library> {
    home.shelves.iter().filter_map(Shelf::library).collect()
}

/// The home screen: the title presented large, then the shelves. Nothing
/// when no media server has anything to show.
#[must_use]
pub fn home(home: &Home, tr: Tr) -> Vec<Band> {
    let mut bands: Vec<Band> = Vec::new();
    // Only with several servers does a shelf say whose it is.
    let whose = |source: &str| {
        (home.sources.len() > 1)
            .then(|| home.sources.iter().find(|asked| asked.id == source))
            .flatten()
            .map(|asked| asked.name.clone())
    };
    for part in home.shelves.iter().filter(|shelf| !shelf.items.is_empty()) {
        let covers = || {
            part.items
                .iter()
                .map(|title| title.cover(&part.source, tr))
                .collect::<Vec<_>>()
        };
        bands.push(match part.kind.as_str() {
            "continue" => shelf(
                tr("Continue watching", "Continue assistindo").to_owned(),
                whose(&part.source),
                Shape::Still,
                part.items
                    .iter()
                    .map(|title| title.begun_tile(&part.source, tr))
                    .collect(),
            ),
            "recent" => shelf(
                tr("Recently added", "Adicionados há pouco").to_owned(),
                whose(&part.source),
                Shape::Cover,
                covers(),
            ),
            _ => {
                let mut items = covers();
                if let Some(library) = part.library().filter(|_| part.more) {
                    items.push(step(
                        tr("See all", "Ver tudo"),
                        Leads::Media(library.target()),
                    ));
                }
                shelf(
                    part.title.clone().unwrap_or_default(),
                    whose(&part.source),
                    Shape::Cover,
                    items,
                )
            }
        });
    }
    if bands.is_empty() {
        return bands;
    }
    if let Some(chosen) = &home.hero {
        bands.insert(0, Band::Hero(hero(home, chosen, tr)));
    }
    for asked in home.sources.iter().filter(|asked| asked.error.is_some()) {
        // The server says so too when only one of its shelves failed.
        let text = if home.shelves.iter().any(|shelf| shelf.source == asked.id) {
            tr(
                "Part of it is not answering now.",
                "Uma parte não está respondendo agora.",
            )
        } else {
            tr("It is not answering now.", "Não está respondendo agora.")
        };
        bands.push(Band::Message {
            title: asked.name.clone(),
            text: text.to_owned(),
            detail: None,
            wrong: false,
        });
    }
    bands
}

/// The home of a server that has no shelves of its own: `house` holds the
/// first titles of each library. The same shelves, under the first title,
/// which is presented with its library's name: such a server does not say
/// what is new or begun, and has no page of a title to lead to.
#[must_use]
pub fn plain_home(house: &Home, tr: Tr) -> Vec<Band> {
    let mut bands = home(house, tr);
    let first = house
        .shelves
        .iter()
        .find_map(|shelf| Some((shelf, shelf.items.first()?)));
    if let Some((shelf, title)) = first {
        bands.insert(
            0,
            Band::Hero(Hero {
                eyebrow: shelf.title.clone().unwrap_or_default(),
                actions: watch(title, &shelf.source, tr),
                ..presented(title, tr)
            }),
        );
    }
    bands
}

/// The one sentence of a house with nothing to watch or, when the server
/// `refused`, with nothing this person may.
#[must_use]
pub fn nothing_to_watch(refused: bool, tr: Tr) -> Band {
    if refused {
        return Band::Message {
            title: tr(
                "Nothing here is open to you yet.",
                "Nada aqui está aberto para você ainda.",
            )
            .to_owned(),
            text: tr(
                "Whoever looks after the house can change that in the settings of paapeOS, on \
                 a phone or a computer.",
                "Quem cuida da casa pode mudar isso nos ajustes do paapeOS, em um celular ou \
                 computador.",
            )
            .to_owned(),
            detail: None,
            wrong: false,
        };
    }
    Band::Message {
        title: tr(
            "Nothing to watch here yet.",
            "Ainda não há nada para assistir aqui.",
        )
        .to_owned(),
        text: tr(
            "Whoever looks after the house can add a media server in the settings of paapeOS, \
             on a phone or a computer.",
            "Quem cuida da casa pode adicionar um servidor de mídia nos ajustes do paapeOS, em \
             um celular ou computador.",
        )
        .to_owned(),
        detail: None,
        wrong: false,
    }
}

/// Where a row that is no shelf of the server's goes among the bands of the
/// home screen: after what was begun, or first under the title presented
/// large.
#[must_use]
pub fn after_begun(bands: &[Band]) -> usize {
    bands
        .iter()
        .rposition(|band| {
            matches!(band, Band::Hero(_))
                || matches!(band, Band::Part(Part::Row(row)) if row.shape == Shape::Still)
        })
        .map_or(0, |last| last + 1)
}

fn hero(home: &Home, chosen: &Chosen, tr: Tr) -> Hero {
    let Chosen { source, title } = chosen;
    let going_on = home.shelves.iter().any(|shelf| {
        shelf.kind == "continue"
            && shelf.source == *source
            && shelf.items.iter().any(|item| item.id == title.id)
    });
    let eyebrow = if title.begun().is_some() {
        tr("Continue where you left off", "Continue de onde parou")
    } else if going_on {
        tr("Next episode", "Próximo episódio")
    } else {
        tr("Recently added", "Adicionado há pouco")
    };
    let mut actions = watch(title, source, tr);
    match title.kind {
        // Its page is where its subtitles are asked for.
        Kind::Episode => {
            actions.extend(
                title
                    .series_page(source)
                    .map(|page| step(tr("Episodes", "Episódios"), page)),
            );
            actions.push(step(tr("Details", "Detalhes"), title.page(source)));
        }
        Kind::Series | Kind::Season => {
            actions.push(step(tr("Episodes", "Episódios"), title.page(source)));
        }
        Kind::Film => actions.push(step(tr("Details", "Detalhes"), title.page(source))),
        Kind::Other => {}
    }
    let mut hero = presented(title, tr);
    hero.eyebrow = eyebrow.to_owned();
    hero.actions = actions;
    if hero.reached.is_some() {
        // What was begun needs no introduction.
        hero.summary.clear();
        hero.facts.clear();
    }
    hero
}

/// Watch it, or go on with it.
fn watch(title: &Title, source: &str, tr: Tr) -> Vec<Item> {
    if !matches!(title.kind, Kind::Film | Kind::Episode) {
        return Vec::new();
    }
    let words = if title.begun().is_some() {
        tr("Continue", "Continuar")
    } else {
        tr("Watch", "Assistir")
    };
    vec![step(words, title.leads(source, tr))]
}

/// The words of a title presented large.
fn presented(title: &Title, tr: Tr) -> Hero {
    Hero {
        title: title.name().to_owned(),
        line: title.place(tr),
        facts: title.facts(tr),
        summary: title.summary.clone().unwrap_or_default(),
        reached: title
            .reached()
            .map(|(percent, left)| (percent, count(tr("{n} min left", "faltam {n} min"), left))),
        ..Hero::default()
    }
}

/// One page of a library: its posters, [`ACROSS`] to a row, and the way to
/// the next page.
#[must_use]
pub fn library(page: &TitlePage, here: &Target, tr: Tr) -> Vec<Band> {
    let Target::Library {
        source,
        library,
        title,
        offset,
    } = here
    else {
        return Vec::new();
    };
    let mut items: Vec<Item> = page
        .items
        .iter()
        .map(|title| title.cover(source, tr))
        .collect();
    if let Some(offset) = page.next_offset.filter(|next| next > offset) {
        items.push(step(
            tr("Next page", "Próxima página"),
            Leads::Media(Target::Library {
                source: source.clone(),
                library: library.clone(),
                title: title.clone(),
                offset,
            }),
        ));
    }
    items
        .chunks(ACROSS)
        .map(|row| shelf(String::new(), None, Shape::Cover, row.to_vec()))
        .collect()
}

/// The page of a film or an episode.
#[must_use]
pub fn single(detail: &Detail, source: &str, tr: Tr) -> Vec<Band> {
    let title = &detail.title;
    let mut actions = watch(title, source, tr);
    if title.begun().is_some() {
        actions.push(step(
            tr("From the beginning", "Do início"),
            Leads::Afresh(title.film(source, tr)),
        ));
    }
    if title.kind == Kind::Episode {
        actions.extend(
            title
                .series_page(source)
                .map(|page| step(tr("Episodes", "Episódios"), page)),
        );
    }
    vec![Band::Hero(Hero {
        page: true,
        actions,
        backdrop: title.picture(source, "backdrop", 1280),
        ..presented(title, tr)
    })]
}

/// The season a series opens at: the one asked for, else the one of the next
/// episode, else the first with something to watch, else the first.
#[must_use]
pub fn opening<'a>(series: &'a Detail, asked: Option<&str>) -> Option<&'a Title> {
    let seasons = &series.children;
    let next = series.next.as_ref().and_then(|next| next.season);
    asked
        .and_then(|id| seasons.iter().find(|season| season.id == id))
        .or_else(|| {
            seasons
                .iter()
                .find(|season| next.is_some() && season.season == next)
        })
        .or_else(|| {
            seasons
                .iter()
                .find(|season| season.unwatched.is_some_and(|n| n > 0))
        })
        .or_else(|| seasons.first())
}

/// The page of a series without its episodes: its words and actions, and its
/// seasons, with `chosen` in use.
#[must_use]
pub fn series(series: &Detail, source: &str, chosen: Option<&str>, tr: Tr) -> Vec<Band> {
    let title = &series.title;
    let numbered = |season: &&Title| season.season.is_none_or(|n| n > 0);
    let seasons = series.children.iter().filter(numbered).count();
    let mut facts = Vec::new();
    facts.extend(title.year.map(|year| year.to_string()));
    match seasons {
        0 => {}
        1 => facts.push(tr("1 season here", "1 temporada na casa").to_owned()),
        n => facts.push(count(tr("{n} seasons here", "{n} temporadas na casa"), n)),
    }
    let actions = series.next.iter().map(|next| {
        let first = (next.season, next.episode) == (Some(1), Some(1));
        let words = if next.begun().is_some() {
            tr("Continue", "Continuar")
        } else if first {
            tr("Watch", "Assistir")
        } else {
            tr("Next episode", "Próximo episódio")
        };
        let number = next.number(tr).unwrap_or_default();
        step(
            format!("{words} {number}").trim_end(),
            next.leads(source, tr),
        )
    });
    // The episode's own page is where its subtitles are asked for.
    let subtitles = series
        .next
        .iter()
        .map(|next| step(tr("Subtitles", "Legendas"), next.page(source)));
    let mut bands = vec![Band::Hero(Hero {
        page: true,
        facts: facts.join(", "),
        actions: actions.chain(subtitles).collect(),
        backdrop: title.picture(source, "backdrop", 1280),
        ..presented(title, tr)
    })];
    if !series.children.is_empty() {
        let tabs = series
            .children
            .iter()
            .map(|season| Item {
                title: season.season_name(tr),
                subtitle: season.children.zip(season.unwatched).map(|(all, left)| {
                    tr("{w} of {n} watched", "{w} de {n} vistos")
                        .replace("{w}", &all.saturating_sub(left).to_string())
                        .replace("{n}", &all.to_string())
                }),
                leads: Leads::Season {
                    source: source.to_owned(),
                    item: season.id.clone(),
                },
                here: Some(season.id.as_str()) == chosen,
                ..Item::default()
            })
            .collect();
        bands.push(shelf(String::new(), None, Shape::Season, tabs));
    }
    bands
}

/// The episodes of a season, with the one to watch next in use.
#[must_use]
pub fn episodes(season: &Detail, source: &str, next: Option<&str>, tr: Tr) -> Band {
    if season.children.is_empty() {
        return Band::Message {
            title: String::new(),
            text: tr("Nothing here yet.", "Nada aqui ainda.").to_owned(),
            detail: None,
            wrong: false,
        };
    }
    let next = next.or(season.next.as_ref().map(|next| next.id.as_str()));
    let tiles = season
        .children
        .iter()
        .map(|episode| {
            let length = episode.minutes.map(|n| count(tr("{n} min", "{n} min"), n));
            let left = episode
                .reached()
                .map(|(_, left)| count(tr("{n} left", "faltam {n}"), left));
            let words: Vec<String> = length.into_iter().chain(left).collect();
            Item {
                title: match episode.episode {
                    Some(n) => format!("{n}. {}", episode.title),
                    None => episode.title.clone(),
                },
                subtitle: (!words.is_empty()).then(|| words.join(", ")),
                picture: episode.wide(source),
                here: Some(episode.id.as_str()) == next,
                ..episode.tile(source, tr)
            }
        })
        .collect();
    shelf(String::new(), None, Shape::Episode, tiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn en(en: &'static str, _: &'static str) -> &'static str {
        en
    }

    fn pt(_: &'static str, pt: &'static str) -> &'static str {
        pt
    }

    fn read<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
        serde_json::from_value(value).expect("an answer of the server")
    }

    /// The design's episode, every field shown.
    fn episode() -> serde_json::Value {
        json!({"id":"812","kind":"episode","title":"The Second One","library":"2","year":2024,
            "summary":"What happens.","minutes":24,"series":"A Series","series_id":"800","season":2,
            "episode":3,"watched":false,"position_secs":312,"added":1_766_000_000,
            "ids":{"tvdb":12345},"pictures":["poster","backdrop","still"]})
    }

    fn row(band: &Band) -> &Row {
        match band {
            Band::Part(Part::Row(row)) => row,
            other => panic!("not a row: {other:?}"),
        }
    }

    fn large(band: &Band) -> &Hero {
        match band {
            Band::Hero(hero) => hero,
            other => panic!("not presented large: {other:?}"),
        }
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.title.as_str()).collect()
    }

    fn house() -> Home {
        read(json!({
            "hero": {"source":"films","title":episode()},
            "shelves": [
                {"id":"continue","kind":"continue","source":"films","title":null,"library":null,
                 "items":[episode(),
                    {"id":"5","kind":"film","title":"Kilometre 94","minutes":90,"position_secs":2520,
                     "pictures":["poster","backdrop"]},
                    {"id":"6","kind":"episode","title":"Dawn","series":"Echo Valley","series_id":"60",
                     "season":4,"episode":1,"minutes":40}],
                 "more":false},
                {"id":"recent","kind":"recent","source":"films","title":null,"library":null,
                 "items":[{"id":"9","kind":"season","title":"Season 3","series":"Dark Bay",
                           "series_id":"90","season":3,"unwatched":8,"pictures":["poster"]}],
                 "more":false},
                {"id":"films/1","kind":"library","source":"films","title":"Films","library":"1",
                 "library_kind":"movie",
                 "items":[{"id":"5","kind":"film","title":"Kilometre 94","year":2021,"watched":true,
                           "pictures":["poster"]}],
                 "more":true},
                {"id":"films/2","kind":"library","source":"films","title":"Anime","library":"2",
                 "library_kind":"show",
                 "items":[{"id":"800","kind":"series","title":"A Series","year":2024,"unwatched":3}],
                 "more":false},
                {"id":"films/3","kind":"library","source":"films","title":"Empty","library":"3",
                 "items":[],"more":false}
            ],
            "sources":[{"id":"films","name":"Films","error":null}]
        }))
    }

    #[test]
    fn the_home_is_a_title_and_its_shelves() {
        let bands = home(&house(), en);
        assert_eq!(bands.len(), 5, "a shelf with nothing is left out");
        let hero = large(&bands[0]);
        assert_eq!(hero.eyebrow, "Continue where you left off");
        assert_eq!(hero.title, "A Series");
        assert_eq!(hero.line, "Season 2, episode 3: The Second One");
        assert_eq!(hero.reached, Some((21, "19 min left".into())));
        assert_eq!(names(&hero.actions), ["Continue", "Episodes", "Details"]);
        assert_eq!(hero.backdrop, None, "the night city is the home's ground");
        assert_eq!(hero.summary, "", "what was begun needs no introduction");
        assert_eq!(
            hero.actions[1].leads,
            Leads::Title {
                source: "films".into(),
                item: "800".into(),
                title: "A Series".into()
            }
        );

        let begun = row(&bands[1]);
        assert_eq!(begun.title, "Continue watching");
        assert_eq!(begun.note, None, "with one server nobody asks whose it is");
        assert_eq!(begun.shape, Shape::Still);
        let words: Vec<_> = begun
            .items
            .iter()
            .map(|item| item.subtitle.as_deref().unwrap_or(""))
            .collect();
        assert_eq!(
            words,
            ["S2 E3, 19 min left", "Film, 48 min left", "S4 E1, next"]
        );
        assert_eq!(
            begun.items[0].leads,
            Leads::Media(Target::Film {
                source: "films".into(),
                library: "2".into(),
                item: "812".into(),
                title: "A Series, S2 E3".into()
            })
        );
        let kinds: Vec<_> = begun
            .items
            .iter()
            .map(|item| item.picture.as_ref().map(|p| (p.kind, p.width)))
            .collect();
        assert_eq!(kinds, [Some(("still", 480)), Some(("backdrop", 480)), None]);

        let recent = row(&bands[2]);
        assert_eq!(names(&recent.items), ["Dark Bay"]);
        assert_eq!(recent.items[0].subtitle.as_deref(), Some("Season 3"));
        assert!(
            matches!(&recent.items[0].leads, Leads::Title { item, title, .. } if item == "9" && title == "Dark Bay")
        );

        let films = row(&bands[3]);
        assert_eq!(names(&films.items), ["Kilometre 94", "See all"]);
        assert!(films.items[0].watched);
        assert_eq!(films.items[0].reached, None);
        assert_eq!(
            films.items[1].leads,
            Leads::Media(Target::Library {
                source: "films".into(),
                library: "1".into(),
                title: "Films".into(),
                offset: 0
            })
        );
        let anime = row(&bands[4]);
        assert_eq!(anime.items[0].subtitle.as_deref(), Some("3 left to watch"));
        assert_eq!(anime.items[0].picture, None, "it has none");

        let bar: Vec<_> = libraries(&house())
            .into_iter()
            .map(|library| library.title)
            .collect();
        assert_eq!(bar, ["Films", "Anime", "Empty"]);
        assert_eq!(after_begun(&bands), 2);
        assert_eq!(after_begun(&[]), 0);
    }

    #[test]
    fn the_words_are_the_viewers() {
        let bands = home(&house(), pt);
        assert_eq!(
            large(&bands[0]).line,
            "Temporada 2, episódio 3: The Second One"
        );
        assert_eq!(
            row(&bands[1]).items[0].subtitle.as_deref(),
            Some("T2 E3, faltam 19 min")
        );
        assert_eq!(
            row(&bands[2]).items[0].subtitle.as_deref(),
            Some("Temporada 3")
        );
    }

    #[test]
    fn a_server_that_failed_is_named_and_one_that_has_nothing_shows_nothing() {
        let mut house = house();
        house.sources.push(Asked {
            id: "attic".into(),
            name: "Attic".into(),
            error: Some("connection refused (192.0.2.7:32400)".into()),
        });
        let bands = home(&house, en);
        assert_eq!(row(&bands[1]).note.as_deref(), Some("Films"));
        let last = bands.last().expect("a band");
        assert!(
            matches!(last, Band::Message { title, text, detail: None, wrong: false }
                if title == "Attic" && text == "It is not answering now."),
            "{last:?}"
        );
        // One of its shelves failed, and the others are on the screen.
        house.sources.pop();
        house.sources[0].error = Some("timed out".into());
        let bands = home(&house, en);
        assert!(
            matches!(bands.last(), Some(Band::Message { text, .. })
                if text == "Part of it is not answering now."),
            "{bands:?}"
        );
        house.shelves.clear();
        assert_eq!(home(&house, en), []);
        // A refusal is not an empty home.
        assert!(serde_json::from_value::<Home>(json!({"error":"no such route"})).is_err());
        assert!(serde_json::from_value::<Detail>(json!({"error":"unknown"})).is_err());
    }

    #[test]
    fn a_recent_title_is_introduced() {
        let mut house = house();
        house.hero = Some(read(json!({"source":"films","title":{
            "id":"7","kind":"film","title":"Satellite 12","year":2026,"minutes":102,
            "summary":"A signal.","pictures":["backdrop"]}})));
        let bands = home(&house, en);
        let hero = large(&bands[0]);
        assert_eq!(hero.eyebrow, "Recently added");
        assert_eq!(
            (hero.facts.as_str(), hero.summary.as_str()),
            ("2026, 102 min", "A signal.")
        );
        assert_eq!(names(&hero.actions), ["Watch", "Details"]);
    }

    #[test]
    fn what_was_begun_is_counted_only_when_the_length_is_known() {
        let title = |value| read::<Title>(value).reached();
        let of = |minutes: Option<u64>, at: u64, watched: bool| {
            title(
                json!({"id":"1","kind":"film","title":"F","minutes":minutes,"position_secs":at,"watched":watched}),
            )
        };
        assert_eq!(of(Some(100), 3000, false), Some((50, 50)));
        assert_eq!(of(Some(100), 1, false), Some((1, 100)));
        assert_eq!(of(Some(100), 9_999_999, false), Some((100, 1)));
        assert_eq!(of(Some(100), 0, false), None);
        assert_eq!(of(None, 3000, false), None);
        assert_eq!(of(Some(0), 3000, false), None);
        assert_eq!(of(Some(100), 3000, true), None, "it was watched since");
    }

    #[test]
    fn a_library_is_rows_of_posters_and_the_way_on() {
        let page: TitlePage = read(json!({
            "items": (0..30).map(|n| json!({"id":n.to_string(),"kind":"film","title":format!("Film {n}")})).collect::<Vec<_>>(),
            "next_offset": 30}));
        let here = Target::Library {
            source: "films".into(),
            library: "1".into(),
            title: "Films".into(),
            offset: 0,
        };
        let bands = library(&page, &here, en);
        let lengths: Vec<_> = bands.iter().map(Band::length).collect();
        assert_eq!(lengths, [8, 8, 8, 7]);
        let last = row(&bands[3]).items.last().expect("the next page");
        assert_eq!(last.title, "Next page");
        assert!(matches!(
            last.leads,
            Leads::Media(Target::Library { offset: 30, .. })
        ));
        // A page that leads to itself leads nowhere.
        let page = TitlePage {
            next_offset: Some(0),
            ..TitlePage::default()
        };
        assert_eq!(library(&page, &here, en), []);
    }

    fn a_series() -> Detail {
        read(json!({
            "title":{"id":"800","kind":"series","title":"A Series","year":2024,"summary":"About.",
                     "pictures":["poster","backdrop"]},
            "next": episode(),
            "children":[
                {"id":"s0","kind":"season","title":"Specials","season":0,"children":2,"unwatched":2},
                {"id":"s1","kind":"season","title":"Season 1","season":1,"children":10,"unwatched":0},
                {"id":"s2","kind":"season","title":"Season 2","season":2,"children":8,"unwatched":4}]
        }))
    }

    #[test]
    fn a_series_is_one_page_with_its_seasons() {
        let detail = a_series();
        let chosen = opening(&detail, None).map(|season| season.id.as_str());
        assert_eq!(chosen, Some("s2"), "the season of the next episode");
        assert_eq!(opening(&detail, Some("s1")).map(|s| &*s.id), Some("s1"));
        assert_eq!(opening(&detail, Some("gone")).map(|s| &*s.id), Some("s2"));
        let without = Detail {
            next: None,
            ..a_series()
        };
        assert_eq!(opening(&without, None).map(|s| &*s.id), Some("s0"));
        assert_eq!(opening(&Detail::default(), None), None);

        let bands = series(&detail, "films", chosen, en);
        assert_eq!(bands.len(), 2);
        let hero = large(&bands[0]);
        assert!(hero.page);
        assert_eq!(hero.facts, "2024, 2 seasons here");
        assert_eq!(names(&hero.actions), ["Continue S2 E3", "Subtitles"]);
        assert_eq!(
            hero.backdrop.as_ref().map(PictureRef::key).as_deref(),
            Some("films|800|backdrop|1280")
        );
        let tabs = row(&bands[1]);
        assert_eq!(names(&tabs.items), ["Specials", "Season 1", "Season 2"]);
        assert_eq!(tabs.items[2].subtitle.as_deref(), Some("4 of 8 watched"));
        assert_eq!(bands[1].start(), 2);
        assert_eq!(
            tabs.items[1].leads,
            Leads::Season {
                source: "films".into(),
                item: "s1".into()
            }
        );
    }

    #[test]
    fn the_first_action_says_which_episode_comes() {
        let action = |change: serde_json::Value| {
            let mut next = episode();
            next.as_object_mut()
                .expect("an object")
                .extend(change.as_object().expect("an object").clone());
            let detail = Detail {
                next: Some(read(next)),
                ..a_series()
            };
            large(&series(&detail, "films", None, en)[0]).actions[0]
                .title
                .clone()
        };
        assert_eq!(action(json!({"position_secs":0})), "Next episode S2 E3");
        assert_eq!(
            action(json!({"position_secs":null,"season":1,"episode":1})),
            "Watch S1 E1"
        );
        assert_eq!(action(json!({"season":null})), "Continue");
    }

    #[test]
    fn the_episodes_say_their_number_length_and_what_was_watched() {
        let season: Detail = read(json!({
            "title":{"id":"s2","kind":"season","title":"Season 2","season":2},
            "children":[
                {"id":"811","kind":"episode","title":"The First One","episode":2,"minutes":47,
                 "watched":true,"position_secs":0},
                episode(),
                {"id":"813","kind":"episode","title":"No number"}]
        }));
        let band = episodes(&season, "films", Some("812"), en);
        let row = row(&band);
        assert_eq!(
            names(&row.items),
            ["2. The First One", "3. The Second One", "No number"]
        );
        assert_eq!(row.items[0].subtitle.as_deref(), Some("47 min"));
        assert_eq!(row.items[1].subtitle.as_deref(), Some("24 min, 19 left"));
        assert_eq!(row.items[2].subtitle, None);
        assert!(row.items[0].watched && !row.items[1].watched);
        assert_eq!(band.start(), 1);
        assert!(matches!(
            row.items[1].leads,
            Leads::Media(Target::Film { .. })
        ));
        assert!(matches!(
            episodes(&Detail::default(), "films", None, en),
            Band::Message { wrong: false, .. }
        ));
    }

    #[test]
    fn a_film_begun_goes_on_or_starts_again() {
        let detail = |at: u64| Detail {
            title: read(
                json!({"id":"5","kind":"film","title":"Kilometre 94","minutes":90,
                       "position_secs":at,"summary":"A road."}),
            ),
            ..Detail::default()
        };
        let bands = single(&detail(2520), "films", en);
        let hero = large(&bands[0]);
        assert_eq!(names(&hero.actions), ["Continue", "From the beginning"]);
        assert!(matches!(hero.actions[1].leads, Leads::Afresh(_)));
        assert_eq!(hero.summary, "A road.");
        let bands = single(&detail(0), "films", en);
        assert_eq!(names(&large(&bands[0]).actions), ["Watch"]);
        let bands = single(
            &Detail {
                title: read(episode()),
                ..Detail::default()
            },
            "films",
            en,
        );
        assert_eq!(
            names(&large(&bands[0]).actions),
            ["Continue", "From the beginning", "Episodes"]
        );
    }

    #[test]
    fn pictures_are_asked_for_in_groups_and_none_twice() {
        let picture = |item: usize, kind| PictureRef {
            source: "films".into(),
            item: item.to_string(),
            kind,
            width: 320,
        };
        let mut wanted: Vec<_> = (0..30).map(|n| picture(n, "poster")).collect();
        wanted.insert(3, picture(1, "still"));
        wanted.push(picture(0, "poster"));
        let groups = groups(&wanted);
        let sizes: Vec<_> = groups.iter().map(Vec::len).collect();
        assert_eq!(sizes, [24, 1, 6]);
        assert!(groups
            .iter()
            .all(|group| group.iter().all(|p| p.kind == group[0].kind)));
    }

    #[test]
    fn a_picture_is_set_only_when_it_is_one() {
        let picture = |content_type: &str, data: &str| {
            Picture {
                item: "a".into(),
                content_type: content_type.into(),
                data: data.into(),
            }
            .address()
        };
        assert_eq!(
            picture("image/png", "iVBO+/=").as_deref(),
            Some(r#"url("data:image/png;base64,iVBO+/=")"#)
        );
        assert_eq!(picture("image/svg+xml", "AAAA"), None);
        assert_eq!(picture("text/html", "AAAA"), None);
        assert_eq!(picture("image/jpeg", ""), None);
        assert_eq!(picture("image/jpeg", "AA\"),url(\"//example.org"), None);
        let answer: Pictures = read(
            json!({"pictures":[{"item":"a","type":"image/jpeg","data":"AAAA"}],"missing":["c"]}),
        );
        assert_eq!(answer.pictures[0].item, "a");
        assert_eq!(answer.missing, ["c"]);
    }

    #[test]
    fn a_server_without_shelves_has_its_libraries_on_the_same_ones() {
        let film = |id: &str, title: &str| {
            json!({"id": id, "kind": "film", "title": title, "library": "1", "year": 2021,
                   "minutes": 97, "summary": "What happens."})
        };
        let house: Home = read(json!({
            "shelves": [
                {"kind": "library", "source": "a", "title": "Empty", "library": "0", "items": []},
                {"kind": "library", "source": "a", "title": "Films", "library": "1", "more": true,
                 "items": [film("5", "First"), film("6", "Second")]}],
            "sources": [{"id": "a", "name": "Media source", "error": null}]
        }));
        let bands = plain_home(&house, en);
        let hero = large(&bands[0]);
        // Such a server does not say what is new, nor has a title's page.
        assert_eq!(
            (hero.eyebrow.as_str(), hero.title.as_str()),
            ("Films", "First")
        );
        assert_eq!(names(&hero.actions), ["Watch"]);
        assert_eq!(hero.facts, "2021, 97 min");
        assert_eq!(row(&bands[1]).title, "Films");
        assert_eq!(names(&row(&bands[1]).items), ["First", "Second", "See all"]);
        assert_eq!(bands.len(), 2);
        assert_eq!(libraries(&house).len(), 2, "the bar has the empty one too");
        assert_eq!(plain_home(&Home::default(), en), []);
    }

    #[test]
    fn a_house_with_nothing_to_watch_says_what_to_do() {
        for (refused, tr) in [(false, en as Tr), (true, en), (false, pt), (true, pt)] {
            let Band::Message {
                title,
                text,
                detail,
                wrong,
            } = nothing_to_watch(refused, tr)
            else {
                panic!("a sentence");
            };
            assert!(title.ends_with('.') && text.ends_with('.'));
            assert_eq!((detail, wrong), (None, false), "it is no failure");
            // The gear of the television is not where that is done.
            assert!(text.contains("phone") || text.contains("celular"), "{text}");
        }
        assert_ne!(nothing_to_watch(true, en), nothing_to_watch(false, en));
    }
}
