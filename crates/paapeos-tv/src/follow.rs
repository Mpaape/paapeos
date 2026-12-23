//! What was asked for and is on its way, and the subtitles of a title: the
//! server's two answers, and what of them is shown.
//!
//! Nothing is made up: a number, a time or a language the server did not send
//! is not drawn.

use crate::catalog::{Kind, Title, Tr};
use crate::draw::Band;
use crate::page::{Item, Leads, Part, PictureRef, Row, Shape, Standing};
use serde::{Deserialize, Serialize};

/// How many of what arrived the place shows.
const ARRIVED: usize = 10;

/// How many of what is still on its way the home shows.
const ON_HOME: usize = 8;

/// How many arrived titles the television remembers, so that none is told
/// twice.
const REMEMBERED: usize = 200;

/// The answer of `GET /api/v1/media/requests`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Following {
    /// The requests, newest first. Required, so that the body of a refusal is
    /// not read as an answer with nothing in it.
    pub items: Vec<Followed>,
}

/// How far a request has got.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    /// Waiting for approval.
    Asked,
    /// Approved, with nothing more known.
    Approved,
    /// Approved and in no download queue yet.
    Searching,
    /// In a download queue and moving.
    Downloading,
    /// In a download queue with something wrong.
    Stuck,
    /// Part of it is in the library.
    Partial,
    /// In the library.
    Available,
    /// Refused by whoever approves.
    Declined,
    /// The request manager could not send it on.
    Failed,
    /// Something a newer server knows.
    #[default]
    #[serde(other)]
    Other,
}

/// What opens a title that arrived.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Open {
    /// The catalogue source.
    pub source: String,
    /// The item in it.
    pub item: String,
}

/// One request, followed to where it is now.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Followed {
    /// `<source>/<request id>`.
    pub id: String,
    /// `movie` or `tv`.
    pub kind: String,
    /// Name to show.
    pub title: String,
    /// Release year, empty if unknown.
    pub year: String,
    /// Where it is.
    pub state: Progress,
    /// How much of the download is here.
    pub percent: Option<u8>,
    /// Time left of the download, in seconds.
    pub eta_secs: Option<u64>,
    /// Why it is not moving.
    pub reason: Option<String>,
    /// Who asked.
    pub asked_by: Option<String>,
    /// What opens it.
    pub open: Option<Open>,
    /// Where the server serves its poster, while the house does not have it.
    pub picture: Option<String>,
}

impl Open {
    fn page(&self, title: &str) -> Leads {
        Leads::Title {
            source: self.source.clone(),
            item: self.item.clone(),
            title: title.to_owned(),
        }
    }
}

/// What is said of a title that arrived, when the server does not know what
/// opens it.
fn in_its_library(tr: Tr) -> String {
    tr(
        "It is in the house: find it in its library.",
        "Já está na casa: procure na biblioteca.",
    )
    .to_owned()
}

impl Followed {
    fn arrived(&self) -> bool {
        matches!(self.state, Progress::Available | Progress::Partial)
    }

    fn wrong(&self) -> bool {
        matches!(
            self.state,
            Progress::Stuck | Progress::Failed | Progress::Declined
        )
    }
}

/// The three groups of the place, each newest first.
#[derive(Debug, Default, PartialEq)]
pub struct Rows<'a> {
    /// Asked, approved, searching, downloading.
    pub on_the_way: Vec<&'a Followed>,
    /// Stuck, failed, declined.
    pub attention: Vec<&'a Followed>,
    /// Available and partial, the newest ten.
    pub arrived: Vec<&'a Followed>,
}

/// Sorts what was asked for into the three groups. What a newer server calls
/// by a name this build does not know is in none.
#[must_use]
pub fn rows(following: &Following) -> Rows<'_> {
    let mut rows = Rows::default();
    for item in &following.items {
        if item.arrived() {
            if rows.arrived.len() < ARRIVED {
                rows.arrived.push(item);
            }
        } else if item.wrong() {
            rows.attention.push(item);
        } else if item.state != Progress::Other {
            rows.on_the_way.push(item);
        }
    }
    rows
}

/// The titles that arrived since the television last looked, and what it has
/// to remember now. A television that never looked (`remembered` is `None`)
/// has nothing to tell.
#[must_use]
pub fn news(following: &Following, remembered: Option<&[String]>) -> (Vec<String>, Vec<String>) {
    let here = following.items.iter().filter(|item| item.arrived());
    let fresh: Vec<String> = remembered.map_or_else(Vec::new, |known| {
        here.clone()
            .filter(|item| !known.contains(&item.id))
            .map(|item| item.id.clone())
            .collect()
    });
    // What a source that did not answer holds is not forgotten.
    let mut kept: Vec<String> = here.map(|item| item.id.clone()).collect();
    for id in remembered.unwrap_or_default() {
        if kept.len() < REMEMBERED && !kept.contains(id) {
            kept.push(id.clone());
        }
    }
    (fresh, kept)
}

/// "{title} is available."
#[must_use]
pub fn available(title: &str, tr: Tr) -> String {
    tr("{title} is available.", "{title} chegou.").replace("{title}", title)
}

/// The time left of a download, in words.
#[must_use]
pub fn time_left(seconds: u64, tr: Tr) -> String {
    let minutes = seconds.div_ceil(60).max(1);
    let words = if minutes < 60 {
        tr("{n} min left", "faltam {n} min")
    } else {
        tr("{h} h {n} min left", "faltam {h} h {n} min")
    };
    words
        .replace("{h}", &(minutes / 60).to_string())
        .replace("{n}", &(minutes % 60).to_string())
}

/// Why it does not move, in the television's words.
fn why(reason: Option<&str>, tr: Tr) -> Option<&'static str> {
    Some(match reason? {
        "stalled" => tr("the download stopped.", "o download parou."),
        "import_blocked" => tr(
            "it arrived and could not be put in the library.",
            "chegou e não pôde ser guardado na biblioteca.",
        ),
        "client_error" => tr(
            "something went wrong with the download.",
            "algo deu errado com o download.",
        ),
        "no_release" => tr("it was not found yet.", "ainda não foi encontrado."),
        _ => return None,
    })
}

/// Where a request stands, as a tile says it.
#[must_use]
pub fn words(item: &Followed, tr: Tr) -> String {
    let with_why = |state: &str| match why(item.reason.as_deref(), tr) {
        Some(why) => format!("{state}: {why}"),
        None => format!("{state}."),
    };
    match item.state {
        Progress::Asked => tr("Asked", "Pedido").to_owned(),
        Progress::Approved if item.reason.as_deref() == Some("manager_unreachable") => tr(
            "Approved. How far it is could not be read.",
            "Aprovado. Não deu para saber o andamento.",
        )
        .to_owned(),
        Progress::Approved => tr("Approved", "Aprovado").to_owned(),
        Progress::Searching => tr("Searching", "Procurando").to_owned(),
        Progress::Downloading => {
            let mut parts = vec![tr("Downloading", "Baixando").to_owned()];
            parts.extend(item.percent.map(|n| format!("{}%", n.min(100))));
            parts.extend(item.eta_secs.map(|seconds| time_left(seconds, tr)));
            parts.join(" · ")
        }
        Progress::Stuck => with_why(tr("Stuck", "Parado")),
        Progress::Failed => with_why(tr("Failed", "Falhou")),
        Progress::Declined => tr("Declined", "Recusado").to_owned(),
        Progress::Available => tr("Arrived", "Chegou").to_owned(),
        Progress::Partial => tr("Part of it arrived", "Chegou em parte").to_owned(),
        Progress::Other => String::new(),
    }
}

fn steps(tr: Tr) -> [&'static str; 5] {
    [
        tr("Asked", "Pedido"),
        tr("Approved", "Aprovado"),
        tr("Searching", "Procurando"),
        tr("Downloading", "Baixando"),
        tr("Ready", "Pronto"),
    ]
}

/// What the card and the details of a request say.
fn tile(item: &Followed, tr: Tr) -> Item {
    let kind = if item.kind == "tv" {
        tr("Series", "Série")
    } else {
        tr("Film", "Filme")
    };
    let mut meta = vec![kind.to_owned()];
    if !item.year.is_empty() {
        meta.push(item.year.clone());
    }
    if let Some(who) = &item.asked_by {
        meta.push(tr("asked by {who}", "pedido por {who}").replace("{who}", who));
    }
    let meta = meta.join(" · ");
    let mut lines = Vec::new();
    if item.wrong() {
        lines.push(
            if item.state == Progress::Declined {
                tr(
                    "Ask whoever looks after the house why.",
                    "Pergunte o motivo a quem cuida da casa.",
                )
            } else {
                tr(
                    "You can wait, or ask whoever looks after the house.",
                    "Dá para esperar ou chamar quem cuida da casa.",
                )
            }
            .to_owned(),
        );
    } else if item.arrived() && item.open.is_none() {
        lines.push(in_its_library(tr));
    }
    let leads = match &item.open {
        Some(open) if item.arrived() => open.page(&item.title),
        _ => Leads::Nowhere,
    };
    let percent = (item.state == Progress::Downloading)
        .then_some(item.percent)
        .flatten()
        .map(|n| n.min(100));
    let standing = Standing {
        meta: meta.clone(),
        needs: item.wrong(),
        time: item
            .eta_secs
            .filter(|_| percent.is_some())
            .map(|seconds| time_left(seconds, tr)),
        step: match item.state {
            Progress::Asked => Some(0),
            Progress::Approved => Some(1),
            Progress::Searching => Some(2),
            Progress::Downloading => Some(3),
            _ => None,
        },
        names: steps(tr).map(str::to_owned).to_vec(),
        button: matches!(leads, Leads::Title { .. }).then(|| tr("Open", "Abrir").to_owned()),
        large: false,
    };
    Item {
        title: item.title.clone(),
        eyebrow: Some(meta),
        subtitle: Some(words(item, tr)),
        lines,
        reached: percent,
        leads,
        standing: Some(Box::new(standing)),
        ..Item::default()
    }
}

/// The picture of a title the house does not have, by the address the server
/// gave of its poster: `.../picture/<item>?...`. It is asked for in a group,
/// from the request manager, as the catalogue's are.
fn wanted(
    source: &str,
    address: Option<&str>,
    kind: &'static str,
    width: u32,
) -> Option<PictureRef> {
    let path = address?.split('?').next()?;
    let (_, item) = path.rsplit_once("/picture/")?;
    Some(PictureRef {
        source: source.to_owned(),
        item: item.to_owned(),
        kind,
        width,
    })
}

fn picture(item: &Followed, kind: &'static str, width: u32) -> Option<PictureRef> {
    let Some(open) = item.open.as_ref().filter(|_| item.arrived()) else {
        let (source, _) = item.id.split_once('/')?;
        return wanted(source, item.picture.as_deref(), kind, width);
    };
    Some(PictureRef {
        source: open.source.clone(),
        item: open.item.clone(),
        kind,
        width,
    })
}

fn row(title: String, note: Option<String>, shape: Shape, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title,
        note,
        shape,
        items,
    }))
}

/// "1 downloading, 1 on the way, 1 with a problem".
#[must_use]
pub fn summary(rows: &Rows<'_>, tr: Tr) -> String {
    let moving = rows
        .on_the_way
        .iter()
        .filter(|item| item.state == Progress::Downloading)
        .count();
    [
        (moving, tr("{n} downloading", "{n} baixando")),
        (
            rows.on_the_way.len() - moving,
            tr("{n} on the way", "{n} a caminho"),
        ),
        (
            rows.attention.len(),
            tr("{n} with a problem", "{n} com problema"),
        ),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, words)| words.replace("{n}", &n.to_string()))
    .collect::<Vec<_>>()
    .join(", ")
}

/// The place: its name with what is going on, then one card a request. What
/// just arrived is first, then what downloads, what has a problem, what else
/// is on its way and what arrived before.
#[must_use]
pub fn place(following: &Following, fresh: &[String], tr: Tr) -> Vec<Band> {
    let groups = rows(following);
    let new = |item: &Followed| fresh.contains(&item.id);
    let downloads = |item: &&&Followed| item.state == Progress::Downloading;
    let ordered = groups
        .arrived
        .iter()
        .filter(|item| new(item))
        .chain(groups.on_the_way.iter().filter(downloads))
        .chain(&groups.attention)
        .chain(groups.on_the_way.iter().filter(|item| !downloads(item)))
        .chain(groups.arrived.iter().filter(|item| !new(item)));
    let mut bands = vec![row(
        tr("Requests", "Pedidos").to_owned(),
        Some(summary(&groups, tr)).filter(|words| !words.is_empty()),
        Shape::Request,
        Vec::new(),
    )];
    for (at, followed) in ordered.enumerate() {
        let mut item = tile(followed, tr);
        item.picture = picture(followed, "poster", 320);
        if let Some(standing) = &mut item.standing {
            standing.large = at == 0 && item.reached.is_some();
        }
        bands.push(row(String::new(), None, Shape::Request, vec![item]));
    }
    if bands.len() == 1 {
        bands.push(Band::Message {
            title: String::new(),
            text: tr(
                "Nothing was asked for. Search for a title to ask for it.",
                "Nada foi pedido. Busque um título para pedir.",
            )
            .to_owned(),
            detail: None,
            wrong: false,
        });
    }
    bands
}

/// The row of the home: what just arrived, then the first of what did not yet.
/// `None` when there is neither.
#[must_use]
pub fn home_row(following: &Following, fresh: &[String], tr: Tr) -> Option<Band> {
    let new = following
        .items
        .iter()
        .filter(|item| item.arrived() && fresh.contains(&item.id));
    let waiting = following
        .items
        .iter()
        .filter(|item| !item.arrived() && item.state != Progress::Other)
        .take(ON_HOME);
    let items: Vec<Item> = new
        .chain(waiting)
        .map(|followed| {
            let mut item = tile(followed, tr);
            item.picture = picture(followed, "backdrop", 480);
            // The wide tile says where it stands, and no more.
            item.eyebrow = None;
            item
        })
        .collect();
    (!items.is_empty()).then(|| {
        let title = tr("Requests on their way", "Pedidos a caminho").to_owned();
        row(title, None, Shape::Still, items)
    })
}

/// The answer of `GET /api/v1/media/subtitles`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Listing {
    /// Each subtitle manager, with what it says.
    pub sources: Vec<Subtitles>,
}

/// What one subtitle manager says of a title.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Subtitles {
    /// Its identifier.
    pub id: String,
    /// Whether it has the title at all.
    pub known: bool,
    /// The subtitles that are there.
    pub has: Vec<Language>,
    /// Those it wants and does not have.
    pub missing: Vec<Language>,
    /// What was asked of it lately.
    pub asks: Vec<Ask>,
    /// Whether this account may ask it.
    pub can_ask: bool,
}

/// The language of a subtitle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Language {
    /// Two or three letters.
    pub code: String,
    /// Its name.
    pub name: String,
    /// Only what is spoken in another language is subtitled.
    pub forced: bool,
}

/// A subtitle asked for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Ask {
    /// The language.
    pub code: String,
    /// `searching`, `found`, `not_found` or `failed`.
    pub state: String,
}

impl Listing {
    /// The manager that has the title. `None` when there is none, and then
    /// the page says nothing of subtitles.
    #[must_use]
    pub fn known(&self) -> Option<&Subtitles> {
        self.sources.iter().find(|source| source.known)
    }

    /// Whether a search goes on.
    #[must_use]
    pub fn searching(&self) -> bool {
        self.known()
            .is_some_and(|source| source.asks.iter().any(|ask| ask.state == "searching"))
    }

    /// Says that a search began, before the server is asked again.
    pub fn began(&mut self, source: &str, code: &str) {
        for found in self.sources.iter_mut().filter(|s| s.id == source) {
            found.asks.retain(|ask| ask.code != code);
            found.asks.push(Ask {
                code: code.to_owned(),
                state: "searching".to_owned(),
            });
        }
    }
}

/// A film or an episode as the subtitle routes name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Work {
    /// `film` or `episode`.
    pub kind: &'static str,
    /// TMDB id, of the film or of the episode's series.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmdb: Option<u64>,
    /// TVDB id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tvdb: Option<u64>,
    /// `IMDb` id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imdb: Option<String>,
    /// Season of an episode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<u32>,
    /// Its number in the season.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode: Option<u32>,
}

impl Work {
    /// What to ask about `title`; `None` without an id, and for what is
    /// neither a film nor a numbered episode.
    #[must_use]
    pub fn of(title: &Title) -> Option<Work> {
        let ids = &title.ids;
        let imdb = ids
            .imdb
            .clone()
            .filter(|id| id.bytes().all(|b| b.is_ascii_alphanumeric()));
        if ids.tmdb.is_none() && ids.tvdb.is_none() && imdb.is_none() {
            return None;
        }
        let (kind, season, episode) = match title.kind {
            Kind::Film => ("film", None, None),
            Kind::Episode => ("episode", Some(title.season?), Some(title.episode?)),
            _ => return None,
        };
        Some(Work {
            kind,
            tmdb: ids.tmdb,
            tvdb: ids.tvdb,
            imdb,
            season,
            episode,
        })
    }

    /// The same, as the query of an address.
    #[must_use]
    pub fn query(&self) -> String {
        let mut query = format!("kind={}", self.kind);
        let fields = [
            ("tmdb", self.tmdb.map(|n| n.to_string())),
            ("tvdb", self.tvdb.map(|n| n.to_string())),
            ("imdb", self.imdb.clone()),
            ("season", self.season.map(|n| n.to_string())),
            ("episode", self.episode.map(|n| n.to_string())),
        ];
        for (name, value) in fields {
            if let Some(value) = value {
                query.push_str(&format!("&{name}={value}"));
            }
        }
        query
    }

    /// What asking for a language sends.
    #[must_use]
    pub fn ask(&self, language: &str) -> String {
        let mut body = serde_json::json!(self);
        body["language"] = language.into();
        body["confirm"] = true.into();
        body.to_string()
    }
}

/// Whether `code` is the viewer's own language.
fn mine(code: &str, viewer: &str) -> bool {
    match viewer {
        "pt" => matches!(code, "pt" | "pb" | "por" | "pob"),
        _ => matches!(code, "en" | "eng"),
    }
}

/// A language by the name the manager sent, or in Portuguese for the few a
/// house here is likely to see.
fn named(language: &Language, viewer: &str) -> String {
    let own = match (viewer, language.code.as_str()) {
        ("pt", "pt") => Some("Português"),
        ("pt", "pb") => Some("Português (Brasil)"),
        ("pt", "en") => Some("Inglês"),
        ("pt", "es") => Some("Espanhol"),
        ("pt", "fr") => Some("Francês"),
        ("pt", "de") => Some("Alemão"),
        ("pt", "it") => Some("Italiano"),
        ("pt", "ja") => Some("Japonês"),
        _ => None,
    };
    own.map_or_else(|| language.name.clone(), str::to_owned)
}

/// The subtitles of a title, under its actions: the line that says which are
/// there, then one card a language, the viewer's first. Empty when no manager
/// has the title. `viewer` is `pt` or `en`.
#[must_use]
pub fn subtitles(listing: &Listing, viewer: &str, tr: Tr) -> Vec<Band> {
    let Some(source) = listing.known() else {
        return Vec::new();
    };
    // Forced ones translate a few lines only: they are not the film's.
    let mut languages: Vec<(&Language, bool)> = Vec::new();
    let there = source.has.iter().map(|language| (language, true));
    let wanted = source.missing.iter().map(|language| (language, false));
    for (language, has) in there.chain(wanted) {
        if !language.forced && !languages.iter().any(|(l, _)| l.code == language.code) {
            languages.push((language, has));
        }
    }
    let have: Vec<String> = languages
        .iter()
        .filter(|(_, has)| *has)
        .map(|(language, _)| named(language, viewer))
        .collect();
    let have = if have.is_empty() {
        tr("None", "Nenhuma").to_owned()
    } else {
        have.join(", ")
    };
    languages.sort_by_key(|(language, _)| !mine(&language.code, viewer));
    let line = tr("Subtitles: {languages}", "Legendas: {languages}");
    let mut bands = vec![row(
        tr("Subtitles", "Legendas").to_owned(),
        Some(line.replace("{languages}", &have)),
        Shape::Subtitles,
        Vec::new(),
    )];
    for (language, has) in languages {
        let name = named(language, viewer);
        let asked = source.asks.iter().find(|ask| ask.code == language.code);
        let asked = asked.map(|ask| ask.state.as_str());
        let (shape, note) = match asked {
            Some("found") => (
                Shape::Ready,
                tr(
                    "Found: it is there when you watch.",
                    "Encontrada: já aparece quando você assistir.",
                ),
            ),
            _ if has => (Shape::Ready, tr("Ready", "Pronta")),
            Some("not_found") => (
                Shape::Language,
                tr(
                    "None was found for now.",
                    "Nenhuma encontrada por enquanto.",
                ),
            ),
            Some("failed") => (Shape::Language, tr("The search failed.", "A busca falhou.")),
            _ => (Shape::Language, tr("Not there", "Não tem")),
        };
        let button = match asked {
            _ if shape == Shape::Ready => None,
            Some("searching") => Some(tr("Searching for {language}…", "Procurando {language}…")),
            _ => source
                .can_ask
                .then(|| tr("Ask for {language}", "Pedir {language}")),
        };
        let items = button
            .map(|words| Item {
                title: words.replace("{language}", &name),
                leads: Leads::Subtitle {
                    source: source.id.clone(),
                    language: language.code.clone(),
                },
                ..Item::default()
            })
            .into_iter()
            .collect();
        bands.push(row(name, Some(note.to_owned()), shape, items));
    }
    bands
}

/// The answer of `GET /api/v1/media/requests/search`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Search {
    /// Whether this account may ask.
    pub can_request: bool,
    /// What each request manager found.
    pub sources: Vec<Source>,
}

/// What one request manager found.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Source {
    /// Its identifier.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Why it did not answer.
    #[serde(default)]
    pub error: Option<String>,
    /// The titles.
    #[serde(default)]
    pub items: Vec<Found>,
}

/// One title of a search.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Found {
    /// The request manager's identifier of it.
    pub id: u64,
    /// `movie` or `tv`.
    pub kind: String,
    /// Name to show.
    pub title: String,
    /// Release year, empty if unknown.
    #[serde(default)]
    pub year: String,
    /// What it is about.
    #[serde(default)]
    pub summary: String,
    /// `available`, `requested`, `partial`, `missing` or `unknown`.
    pub state: String,
    /// Where the server serves its poster.
    #[serde(default)]
    pub picture: Option<String>,
    /// What opens it, when it is in the house and the server knows.
    #[serde(default)]
    pub open: Option<Open>,
}

/// Whether what a person asks for may be sent to the house at `server`: over
/// a secure connection, or to this very device.
#[must_use]
pub fn may_ask(server: &str) -> bool {
    let host = |rest: &str| rest.split(['/', ':']).next().unwrap_or_default().to_owned();
    server.starts_with("https://")
        || server
            .strip_prefix("http://")
            .is_some_and(|rest| matches!(host(rest).as_str(), "127.0.0.1" | "localhost"))
}

/// What a house without a request manager answers to a search.
#[must_use]
pub fn no_asking(tr: Tr) -> Band {
    Band::Message {
        title: String::new(),
        text: tr(
            "Titles cannot be asked for in this house yet.",
            "Ainda não dá para pedir títulos nesta casa.",
        )
        .to_owned(),
        detail: None,
        wrong: false,
    }
}

/// How many answers stand under the best one: what the row has room for.
const ALIKE: usize = 6;

fn found(source: &str, entry: &Found, can_request: bool, tr: Tr) -> Item {
    let can = can_request && entry.state == "missing" && matches!(&*entry.kind, "movie" | "tv");
    let status = match entry.state.as_str() {
        "available" => tr("In the house", "Na casa"),
        "requested" => tr("On its way", "A caminho"),
        "partial" => tr("Partly in the house", "Em parte na casa"),
        "missing" if can => tr("Can be asked for", "Dá para pedir"),
        "missing" => tr("Permission required", "Sem permissão para pedir"),
        _ => tr("Unavailable", "Indisponível"),
    };
    let kind = if entry.kind == "tv" {
        tr("Series", "Série")
    } else {
        tr("Film", "Filme")
    };
    let here = matches!(entry.state.as_str(), "available" | "partial");
    let open = entry.open.as_ref().filter(|_| here);
    let mut lines: Vec<String> = Some(entry.summary.clone())
        .filter(|summary| !summary.is_empty())
        .into_iter()
        .collect();
    if here && open.is_none() {
        lines.push(in_its_library(tr));
    }
    let meta: Vec<&str> = [kind, &entry.year, status]
        .into_iter()
        .filter(|word| !word.is_empty())
        .collect();
    Item {
        title: entry.title.clone(),
        eyebrow: Some(entry.year.clone()).filter(|year| !year.is_empty()),
        subtitle: Some(format!("{kind} · {status}")),
        lines,
        leads: if let Some(open) = open {
            open.page(&entry.title)
        } else if can {
            Leads::Request {
                source: source.to_owned(),
                id: entry.id,
                kind: entry.kind.clone(),
            }
        } else {
            Leads::Nowhere
        },
        picture: wanted(source, entry.picture.as_deref(), "poster", 320),
        standing: Some(Box::new(Standing {
            meta: meta.join(" · "),
            button: match open {
                Some(_) => Some(tr("Open", "Abrir").to_owned()),
                None => can.then(|| tr("Request", "Pedir").to_owned()),
            },
            time: can.then(|| {
                tr(
                    "The TV tells you when it arrives.",
                    "A TV avisa quando chegar.",
                )
                .to_owned()
            }),
            ..Standing::default()
        })),
        ..Item::default()
    }
}

/// What a search found: the first answer large, the next ones under it, and
/// the managers that did not answer.
#[must_use]
pub fn answers(search: &Search, tr: Tr) -> Vec<Band> {
    if search.sources.is_empty() {
        return vec![no_asking(tr)];
    }
    let mut items = Vec::new();
    let mut failures = Vec::new();
    for source in &search.sources {
        match &source.error {
            Some(_) => failures.push(Band::Message {
                title: source.name.clone(),
                text: tr("It is not answering now.", "Não está respondendo agora.").to_owned(),
                detail: None,
                wrong: true,
            }),
            None => items.extend(
                source
                    .items
                    .iter()
                    .map(|entry| found(&source.id, entry, search.can_request, tr)),
            ),
        }
    }
    let mut items = items.into_iter();
    let mut bands = Vec::new();
    if let Some(best) = items.next() {
        bands.push(row(String::new(), None, Shape::Best, vec![best]));
        let alike: Vec<Item> = items.take(ALIKE).collect();
        if !alike.is_empty() {
            let title = tr("Similar", "Parecidos").to_owned();
            bands.push(row(title, None, Shape::Similar, alike));
        }
    } else if failures.is_empty() {
        bands.push(Band::Message {
            title: tr("No results", "Sem resultados").to_owned(),
            text: tr(
                "See whether the title is written as it is called.",
                "Veja se o nome está escrito como o título se chama.",
            )
            .to_owned(),
            detail: None,
            wrong: false,
        });
    }
    bands.extend(failures);
    bands
}

/// The letters of the search, six to a row.
const LETTERS: [&str; 6] = ["abcdef", "ghijkl", "mnopqr", "stuvwx", "yz0123", "456789"];

/// The longest a search gets, in characters.
const LONGEST: usize = 100;

/// The field of the search, and the letters under it. What was written is
/// in the field itself, which the drawing half makes.
#[must_use]
pub fn keyboard(tr: Tr) -> Vec<Band> {
    let key = |title: &str, leads| Item {
        title: title.to_owned(),
        leads,
        ..Item::default()
    };
    let field = key("", Leads::Search);
    let mut bands = vec![row(String::new(), None, Shape::Field, vec![field])];
    for letters in LETTERS {
        let keys = letters
            .chars()
            .map(|letter| key(&letter.to_string(), Leads::Type(letter)))
            .collect();
        bands.push(row(String::new(), None, Shape::Letters, keys));
    }
    let words = vec![
        key(tr("Space", "Espaço"), Leads::Type(' ')),
        key(tr("Delete", "Apagar"), Leads::Erase),
        key(tr("Clear", "Limpar"), Leads::Clear),
    ];
    bands.push(row(String::new(), None, Shape::Words, words));
    bands
}

/// What the search holds after a key of its own; `None` for anything else.
#[must_use]
pub fn typed(query: &str, key: &Leads) -> Option<String> {
    let mut query = query.to_owned();
    match key {
        Leads::Type(' ') if query.is_empty() || query.ends_with(' ') => {}
        Leads::Type(letter) => {
            if query.chars().count() < LONGEST {
                query.push(*letter);
            }
        }
        Leads::Erase => {
            query.pop();
        }
        Leads::Clear => query.clear(),
        _ => return None,
    }
    Some(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn en(en: &'static str, _: &'static str) -> &'static str {
        en
    }

    fn pt(_: &'static str, pt: &'static str) -> &'static str {
        pt
    }

    fn request(id: &str, state: &str, more: Value) -> Value {
        let mut item = json!({"id": format!("asks/{id}"), "source": "asks", "kind": "movie",
            "title": format!("Title {id}"), "year": "2024", "state": state, "percent": null,
            "eta_secs": null, "reason": null, "detail": null, "asked_by": "ana",
            "asked_at": "2026-12-20T18:00:00Z", "tmdb": 603, "tvdb": null, "open": null});
        for (key, value) in more.as_object().expect("fields") {
            item[key] = value.clone();
        }
        item
    }

    fn following(items: Vec<Value>) -> Following {
        serde_json::from_value(json!({"can_request": true, "items": items, "errors": []}))
            .expect("the server's answer")
    }

    fn house() -> Following {
        following(vec![
            request("1", "asked", json!({})),
            request(
                "2",
                "downloading",
                json!({"percent":37,"eta_secs":1260,"title":"A Film"}),
            ),
            request(
                "3",
                "stuck",
                json!({"reason":"stalled","detail":"No peers."}),
            ),
            request(
                "4",
                "available",
                json!({"open":{"source":"films","item":"123"}}),
            ),
            request("5", "searching", json!({})),
            request("6", "declined", json!({"reason":"declined"})),
            request("7", "partial", json!({"kind":"tv"})),
            request("8", "something newer", json!({})),
        ])
    }

    fn ids<'a>(items: &[&'a Followed]) -> Vec<&'a str> {
        items
            .iter()
            .map(|item| item.id.trim_start_matches("asks/"))
            .collect()
    }

    fn cards(bands: &[Band]) -> Vec<&Item> {
        bands.iter().flat_map(Band::items).collect()
    }

    #[test]
    fn requests_are_three_rows_and_the_place_keeps_the_pictures_order() {
        let following = house();
        let groups = rows(&following);
        assert_eq!(ids(&groups.on_the_way), ["1", "2", "5"]);
        assert_eq!(ids(&groups.attention), ["3", "6"]);
        assert_eq!(ids(&groups.arrived), ["4", "7"]);
        assert_eq!(
            summary(&groups, en),
            "1 downloading, 2 on the way, 2 with a problem"
        );
        let bands = place(&following, &[], en);
        let titles: Vec<_> = cards(&bands).iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            ["A Film", "Title 3", "Title 6", "Title 1", "Title 5", "Title 4", "Title 7"]
        );
        let first = cards(&bands)[0].standing.clone().expect("a card");
        assert!(first.large && !first.needs);
        assert_eq!(first.time.as_deref(), Some("21 min left"));
        assert_eq!(first.meta, "Film · 2024 · asked by ana");
        // What just arrived comes first, and no card is large for it.
        let bands = place(&following, &["asks/4".to_owned()], en);
        assert_eq!(cards(&bands)[0].title, "Title 4");
        assert!(!cards(&bands)[1].standing.as_ref().expect("a card").large);
        let mut many = following.clone();
        many.items = vec![many.items[3].clone(); 14];
        assert_eq!(rows(&many).arrived.len(), 10);
    }

    #[test]
    fn a_title_on_its_way_has_the_managers_poster_until_the_house_has_it() {
        let address = "/api/v1/media/requests/asks/picture/tv-1399?kind=poster&width=320";
        let open = json!({"source":"films","item":"123"});
        let house = following(vec![
            request("1", "searching", json!({ "picture": address })),
            request("2", "available", json!({"picture": address, "open": open})),
            request("3", "available", json!({ "picture": address })),
            request("4", "asked", json!({})),
            request("5", "asked", json!({"picture": "https://192.0.2.7/x.jpg"})),
        ]);
        let of = |source: &str, item: &str, kind, width| {
            Some(PictureRef {
                source: source.into(),
                item: item.into(),
                kind,
                width,
            })
        };
        let bands = place(&house, &[], en);
        let mut found: Vec<_> = cards(&bands)
            .into_iter()
            .map(|card| (card.title.as_str(), card.picture.clone()))
            .collect();
        found.sort_by_key(|(title, _)| *title);
        assert_eq!(
            found,
            [
                ("Title 1", of("asks", "tv-1399", "poster", 320)),
                ("Title 2", of("films", "123", "poster", 320)),
                ("Title 3", of("asks", "tv-1399", "poster", 320)),
                ("Title 4", None),
                ("Title 5", None),
            ]
        );
        let home = home_row(&house, &[], en).expect("a row");
        assert_eq!(
            home.items()[0].picture,
            of("asks", "tv-1399", "backdrop", 480)
        );
    }

    #[test]
    fn every_state_has_its_words() {
        let say = |state: &str, more: Value, tr: Tr| {
            words(&following(vec![request("1", state, more)]).items[0], tr)
        };
        assert_eq!(say("asked", json!({}), en), "Asked");
        assert_eq!(say("approved", json!({}), en), "Approved");
        assert_eq!(
            say("approved", json!({"reason":"manager_unreachable"}), en),
            "Approved. How far it is could not be read."
        );
        assert_eq!(say("searching", json!({}), en), "Searching");
        assert_eq!(
            say("downloading", json!({"percent":37,"eta_secs":1260}), en),
            "Downloading · 37% · 21 min left"
        );
        assert_eq!(say("downloading", json!({}), en), "Downloading");
        assert_eq!(
            say("stuck", json!({"reason":"stalled"}), en),
            "Stuck: the download stopped."
        );
        assert_eq!(say("stuck", json!({}), en), "Stuck.");
        assert_eq!(
            say("stuck", json!({"reason":"import_blocked"}), pt),
            "Parado: chegou e não pôde ser guardado na biblioteca."
        );
        assert_eq!(
            say("failed", json!({"reason":"client_error"}), en),
            "Failed: something went wrong with the download."
        );
        assert_eq!(
            say("stuck", json!({"reason":"no_release"}), en),
            "Stuck: it was not found yet."
        );
        assert_eq!(
            say("declined", json!({"reason":"declined"}), en),
            "Declined"
        );
        assert_eq!(say("available", json!({}), en), "Arrived");
        assert_eq!(say("partial", json!({}), en), "Part of it arrived");
    }

    #[test]
    fn the_time_left_is_said_in_words() {
        assert_eq!(time_left(0, en), "1 min left");
        assert_eq!(time_left(61, en), "2 min left");
        assert_eq!(time_left(1260, pt), "faltam 21 min");
        assert_eq!(time_left(3600 + 600, en), "1 h 10 min left");
    }

    #[test]
    fn only_what_arrived_since_the_television_looked_is_told() {
        let following = house();
        // Never looked: nothing to tell, and everything to remember.
        let (fresh, kept) = news(&following, None);
        assert!(fresh.is_empty());
        assert_eq!(kept, ["asks/4", "asks/7"]);
        let known = ["asks/7".to_owned(), "asks/gone".to_owned()];
        let (fresh, kept) = news(&following, Some(&known));
        assert_eq!(fresh, ["asks/4"]);
        assert_eq!(kept, ["asks/4", "asks/7", "asks/gone"]);
        assert_eq!(news(&following, Some(&kept)).0, Vec::<String>::new());
        assert_eq!(available("A Film", en), "A Film is available.");
    }

    #[test]
    fn the_home_has_what_just_arrived_then_eight_on_their_way() {
        let following = house();
        let row = home_row(&following, &["asks/4".to_owned()], en).expect("a row");
        let titles: Vec<_> = row.items().iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Title 4", "Title 1", "A Film", "Title 3", "Title 5", "Title 6"]
        );
        assert_eq!(row.items()[2].reached, Some(37));
        assert_eq!(
            row.items()[0].leads,
            Leads::Title {
                source: "films".into(),
                item: "123".into(),
                title: "Title 4".into()
            }
        );
        assert_eq!(row.items()[3].leads, Leads::Nowhere);
        assert_eq!(
            row.items()[3].lines,
            ["You can wait, or ask whoever looks after the house."],
            "and not the manager's own sentence"
        );
        let many: Vec<_> = (0..12)
            .map(|n| request(&n.to_string(), "asked", json!({})))
            .collect();
        let full = home_row(&self::following(many), &[], en).expect("a row");
        assert_eq!(full.items().len(), 8);
        let arrived = self::following(vec![request("1", "available", json!({}))]);
        assert_eq!(home_row(&arrived, &[], en), None);
    }

    fn listing(value: Value) -> Listing {
        serde_json::from_value(value).expect("the server's answer")
    }

    fn subtitled() -> Listing {
        listing(
            json!({"sources":[{"id":"subs","name":"Subtitles","known":true,
            "has":[{"code":"en","name":"English","forced":false,"hi":false},
                   {"code":"fr","name":"French","forced":true,"hi":false}],
            "missing":[{"code":"es","name":"Spanish","forced":false,"hi":false},
                       {"code":"pt","name":"Portuguese","forced":false,"hi":false}],
            "asks":[],"can_ask":true,"error":null}]}),
        )
    }

    fn said(bands: &[Band]) -> Vec<(String, String, Vec<String>)> {
        bands
            .iter()
            .map(|band| match band {
                Band::Part(Part::Row(row)) => (
                    row.title.clone(),
                    row.note.clone().unwrap_or_default(),
                    row.items.iter().map(|i| i.title.clone()).collect(),
                ),
                other => panic!("not a row: {other:?}"),
            })
            .collect()
    }

    fn one(a: &str, b: &str, action: &[&str]) -> (String, String, Vec<String>) {
        (
            a.to_owned(),
            b.to_owned(),
            action.iter().map(|&a| a.to_owned()).collect(),
        )
    }

    #[test]
    fn the_subtitles_line_and_actions_put_the_viewers_language_first() {
        let mut listing = subtitled();
        assert_eq!(
            said(&subtitles(&listing, "pt", pt)),
            [
                one("Legendas", "Legendas: Inglês", &[]),
                one("Português", "Não tem", &["Pedir Português"]),
                one("Inglês", "Pronta", &[]),
                one("Espanhol", "Não tem", &["Pedir Espanhol"]),
            ]
        );
        listing.began("subs", "pt");
        assert!(listing.searching());
        let bands = subtitles(&listing, "en", en);
        assert_eq!(
            said(&bands)[3],
            one("Portuguese", "Not there", &["Searching for Portuguese…"])
        );
        listing.sources[0].asks[0].state = "found".into();
        assert!(!listing.searching());
        assert_eq!(
            said(&subtitles(&listing, "en", en))[3],
            one("Portuguese", "Found: it is there when you watch.", &[])
        );
        listing.sources[0].asks[0].state = "not_found".into();
        assert_eq!(
            said(&subtitles(&listing, "en", en))[3],
            one(
                "Portuguese",
                "None was found for now.",
                &["Ask for Portuguese"]
            )
        );
        listing.sources[0].can_ask = false;
        listing.sources[0].has.clear();
        let bands = said(&subtitles(&listing, "en", en));
        assert_eq!(bands[0].1, "Subtitles: None");
        assert!(bands.iter().all(|band| band.2.is_empty()));
        listing.sources[0].known = false;
        assert!(subtitles(&listing, "en", en).is_empty());
        assert!(subtitles(&Listing::default(), "en", en).is_empty());
    }

    #[test]
    fn a_search_shows_the_best_answer_large_and_where_each_one_stands() {
        let entry = |id: u64, state: &str| {
            json!({"id": id, "kind": "movie", "title": format!("T{id}"), "year": "2024",
                   "summary": "About it.", "state": state, "picture": (id != 2).then(|| format!(
                    "/api/v1/media/requests/asks/picture/movie-{id}?kind=poster&width=320"))})
        };
        let search: Search = serde_json::from_value(json!({"can_request": true, "sources": [
            {"id": "asks", "name": "Requests", "url": null, "error": null, "items": [
                entry(1, "missing"), entry(2, "available"), entry(3, "requested"),
                entry(4, "partial"), entry(5, "unknown"), entry(6, "missing"),
                entry(7, "missing"), entry(8, "missing")]},
            {"id": "other", "name": "Another", "error": "timed out", "items": []}]}))
        .expect("the server's answer");
        let bands = answers(&search, en);
        let best = &bands[0].items()[0];
        assert_eq!(
            best.leads,
            Leads::Request {
                source: "asks".into(),
                id: 1,
                kind: "movie".into()
            }
        );
        assert_eq!(
            best.picture.as_ref().map(PictureRef::key).as_deref(),
            Some("asks|movie-1|poster|320")
        );
        assert_eq!(bands[1].items()[0].picture, None);
        let standing = best.standing.as_ref().expect("a card");
        assert_eq!(standing.meta, "Film · 2024 · Can be asked for");
        assert_eq!(standing.button.as_deref(), Some("Request"));
        let alike: Vec<_> = bands[1]
            .items()
            .iter()
            .filter_map(|item| item.subtitle.as_deref())
            .collect();
        assert_eq!(
            alike,
            [
                "Film · In the house",
                "Film · On its way",
                "Film · Partly in the house",
                "Film · Unavailable",
                "Film · Can be asked for",
                "Film · Can be asked for",
            ]
        );
        let Band::Message { text, wrong, .. } = &bands[2] else {
            panic!("{:?}", bands[2]);
        };
        assert_eq!((text.as_str(), *wrong), ("It is not answering now.", true));
    }

    #[test]
    fn a_search_that_nobody_could_answer_does_not_blame_the_spelling() {
        let search = |sources: Value| -> Search {
            serde_json::from_value(json!({"can_request": false, "sources": sources}))
                .expect("the server's answer")
        };
        assert_eq!(answers(&search(json!([])), en), [no_asking(en)]);
        let looked = json!([{"id": "asks", "name": "Requests", "error": null, "items": []}]);
        let [Band::Message { title, .. }] = &answers(&search(looked), en)[..] else {
            panic!("one sentence");
        };
        assert_eq!(title, "No results");
    }

    #[test]
    fn a_title_found_in_the_house_opens_there() {
        let found = |state: &str, open: Value| {
            let entry = json!({"id": 1, "kind": "movie", "title": "A Film", "year": "2024",
                               "summary": "About it.", "state": state, "open": open});
            let search = serde_json::from_value(json!({"can_request": true, "sources": [
                {"id": "asks", "name": "Requests", "error": null, "items": [entry]}]}))
            .expect("the server's answer");
            answers(&search, en)[0].items()[0].clone()
        };
        let there = json!({"source": "films", "item": "123"});
        for state in ["available", "partial"] {
            let item = found(state, there.clone());
            assert_eq!(
                item.leads,
                Leads::Title {
                    source: "films".into(),
                    item: "123".into(),
                    title: "A Film".into()
                }
            );
            let button = item.standing.expect("a card").button;
            assert_eq!(button.as_deref(), Some("Open"));
            // Without what opens it, where to look.
            let item = found(state, Value::Null);
            assert_eq!(item.leads, Leads::Nowhere);
            assert_eq!(item.lines[1], "It is in the house: find it in its library.");
        }
        assert!(matches!(
            found("missing", there).leads,
            Leads::Request { .. }
        ));
    }

    #[test]
    fn a_request_goes_over_a_secure_connection_or_stays_on_this_device() {
        for server in [
            "https://paapeos.example.org",
            "http://127.0.0.1:8080",
            "http://localhost",
        ] {
            assert!(may_ask(server), "{server}");
        }
        for server in [
            "http://paapeos.example.org",
            "http://192.0.2.7:8080",
            "http://localhost.example.org",
            "http://127.0.0.1.example.org",
            "",
        ] {
            assert!(!may_ask(server), "{server}");
        }
    }

    #[test]
    fn the_letters_write_the_search() {
        let bands = keyboard(en);
        assert_eq!(bands.len(), 8);
        assert_eq!(bands[0].items()[0].leads, Leads::Search);
        assert_eq!(bands[1].items()[0].leads, Leads::Type('a'));
        assert_eq!(bands[6].items()[5].leads, Leads::Type('9'));
        assert_eq!(bands[7].items().len(), 3);
        assert_eq!(typed("ab", &Leads::Type('c')).as_deref(), Some("abc"));
        assert_eq!(typed("ab", &Leads::Type(' ')).as_deref(), Some("ab "));
        assert_eq!(typed("ab ", &Leads::Type(' ')).as_deref(), Some("ab "));
        assert_eq!(typed("ab", &Leads::Erase).as_deref(), Some("a"));
        assert_eq!(typed("ab", &Leads::Clear).as_deref(), Some(""));
        assert_eq!(typed("ab", &Leads::Back), None);
        let long = "a".repeat(100);
        assert_eq!(typed(&long, &Leads::Type('b')), Some(long));
    }

    #[test]
    fn a_title_is_asked_about_by_its_ids() {
        let title = |value: Value| serde_json::from_value::<Title>(value).expect("a title");
        let episode = title(json!({"id":"812","kind":"episode","title":"One","season":2,
            "episode":3,"ids":{"tvdb":12345}}));
        let work = Work::of(&episode).expect("a work");
        assert_eq!(work.query(), "kind=episode&tvdb=12345&season=2&episode=3");
        assert_eq!(
            serde_json::from_str::<Value>(&work.ask("pt")).expect("JSON"),
            json!({"kind":"episode","tvdb":12345,"season":2,"episode":3,"language":"pt",
                   "confirm":true})
        );
        let film = title(json!({"id":"1","kind":"film","title":"A","ids":{"imdb":"tt0133093"}}));
        assert_eq!(
            Work::of(&film).expect("a work").query(),
            "kind=film&imdb=tt0133093"
        );
        assert_eq!(
            Work::of(&title(json!({"id":"1","kind":"film","title":"A"}))),
            None
        );
    }
}
