//! "Watch" on the television (ADR 62): the media server's own application
//! plays, and the player inside paapeOS is for where there is none.
//!
//! What the three answers of the server hold, which application this
//! television opens, what each state is called and what the hand-over screen
//! says. The half that asks and opens is `web/watch.rs`.

use crate::draw::escaped;
use crate::words::Tr;
use serde::Deserialize;

/// The answer of `GET /api/v1/media/players`, as far as the television reads.
#[derive(Debug, Clone, Deserialize)]
pub struct Players {
    /// One for each media source the account sees.
    pub sources: Vec<Source>,
}

/// A media source and the applications of it.
#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    /// The source, as the catalogue names it.
    pub id: String,
    /// What the household calls it.
    pub name: String,
    /// Its application on each kind of device.
    #[serde(default)]
    pub apps: Vec<App>,
    /// What that application is called on a device; an older server does not
    /// say.
    #[serde(default)]
    pub application: Option<String>,
}

/// The application of a media source on one kind of device.
#[derive(Debug, Clone, Deserialize)]
pub struct App {
    /// The kind of device.
    pub platform: String,
    /// What the device opens the application by.
    pub id: String,
}

/// The answer of `GET /api/v1/media/catalog`, as far as handing over reads.
#[derive(Debug, Clone, Deserialize)]
pub struct Catalogue {
    /// One for each media source the account sees.
    pub sources: Vec<Catalogued>,
}

/// A media source of the catalogue.
#[derive(Debug, Clone, Deserialize)]
pub struct Catalogued {
    /// The source.
    pub id: String,
    /// What the household calls it.
    pub name: String,
    /// Whether paapeOS can play its titles itself. A server that does not say
    /// is one that does.
    #[serde(default = "yes")]
    pub plays_here: bool,
}

fn yes() -> bool {
    true
}

/// The name of `source` when its titles play only in its own application, so
/// that "Watch in paapeOS" is not offered for them.
#[must_use]
pub fn only_in_its_application(catalogue: &Catalogue, source: &str) -> Option<String> {
    catalogue
        .sources
        .iter()
        .find(|listed| listed.id == source && !listed.plays_here)
        .map(|listed| listed.name.clone())
}

/// Where a request to watch stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The server looks for the player.
    Waiting,
    /// The player was seen on the title.
    Playing,
    /// No player was found in time, or it played nothing: the person chooses
    /// in the application.
    Open,
    /// The player refused, or the media server could not be asked.
    Failed,
}

/// The answer of `POST /api/v1/media/catalog/{source}/watch`.
#[derive(Debug, Clone, Deserialize)]
pub struct Started {
    /// Identifier to ask what happened with.
    pub watch: String,
    /// Where it stands: `failed` when it was refused at once.
    pub state: State,
    /// Why it failed.
    #[serde(default)]
    pub reason: Option<String>,
}

/// A player, as far as the television shows one.
#[derive(Debug, Clone, Deserialize)]
pub struct Player {
    /// Identifier within its source.
    pub id: String,
    /// The name the device gave itself.
    pub name: String,
    /// The application's own name.
    #[serde(default)]
    pub product: Option<String>,
}

/// The answer of `GET /api/v1/media/watch/{id}`.
#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    /// Where it stands.
    pub state: State,
    /// Who plays it, when somebody does.
    #[serde(default)]
    pub player: Option<Player>,
    /// Why it is `open` or `failed`.
    #[serde(default)]
    pub reason: Option<String>,
    /// The players to choose from, when there are several.
    #[serde(default)]
    pub players: Vec<Player>,
}

impl Status {
    /// Of a film that did not start by itself, for the person to choose.
    #[must_use]
    pub fn unstarted() -> Status {
        Status {
            state: State::Open,
            player: None,
            reason: None,
            players: Vec::new(),
        }
    }

    /// Whether the person has to say which player is this television.
    #[must_use]
    pub fn several(&self) -> bool {
        self.state == State::Open
            && self.reason.as_deref() == Some("several")
            && !self.players.is_empty()
    }
}

/// What the television does with the player it remembers for a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// The title was seen on this player: it is this television.
    Remember,
    /// The one remembered did not play: it may be another, or gone.
    Forget,
    /// Nothing was learnt.
    Keep,
}

/// What the end of a watch says of the player that was remembered.
#[must_use]
pub fn memory(state: State, reason: Option<&str>) -> Memory {
    match (state, reason) {
        (State::Playing, _) => Memory::Remember,
        (State::Failed, _) | (State::Open, Some("unconfirmed")) => Memory::Forget,
        (State::Open | State::Waiting, _) => Memory::Keep,
    }
}

/// Whether to try to open the application `id`, from what the television
/// answered when asked about it (`refused` is the error, its name first). An
/// identifier made only of digits is the store's number: the television opens
/// an application by it and does not know it when asked.
#[must_use]
pub fn may_open(id: &str, refused: Option<&str>) -> bool {
    refused.is_none_or(|why| {
        not_found(why) && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
    })
}

/// Why the application did not open, from the television's error.
#[must_use]
pub fn unopened(why: &str) -> Why {
    if not_found(why) {
        Why::NotInstalled
    } else {
        Why::Refused
    }
}

fn not_found(why: &str) -> bool {
    why.split(':').next() == Some("NotFoundError")
}

/// The platform this television is, as the server names it; `None` for a
/// browser, which has no application to open.
#[must_use]
pub fn platform(tizen: bool, android: bool) -> Option<&'static str> {
    if tizen {
        Some("tizen")
    } else if android {
        Some("android-tv")
    } else {
        None
    }
}

/// Whether an identifier the server sent may be handed on as it is: 1 to 128
/// of `[A-Za-z0-9._-]`.
///
/// # Examples
///
/// ```
/// assert!(paapeos_tv::watch::plain_id("org.example.player"));
/// assert!(!paapeos_tv::watch::plain_id("player; other"));
/// ```
#[must_use]
pub fn plain_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Why a film plays inside paapeOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The server offers no way to hand a film over.
    NotOffered,
    /// The source has no application for this kind of television.
    NoApplication,
    /// The application is not installed here.
    NotInstalled,
    /// The television would not open it.
    Refused,
}

/// Whether a film can play inside paapeOS on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inside {
    /// It can be tried.
    Ready,
    /// The television gives the page no player.
    NoPlayer,
    /// The house is not at a secure address, and hands no film out.
    Insecure,
    /// paapeOS cannot play this source's titles: they play only in its own
    /// application ([`only_in_its_application`]).
    Elsewhere,
}

/// Says it for the house at `server`: `player` is the television's own, and
/// `android` the host of an Android television, whose page has none. Any
/// other page is a browser's, which plays by itself.
#[must_use]
pub fn inside(server: &str, player: bool, android: bool) -> Inside {
    if android && !player {
        Inside::NoPlayer
    } else if server.starts_with("https://") {
        Inside::Ready
    } else {
        Inside::Insecure
    }
}

/// What to do with a chosen film.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Ask the server, then open this application.
    HandOver {
        /// What the television opens it by.
        application: String,
        /// What it is called, else the source's name.
        source: String,
    },
    /// Play it inside paapeOS, and say why.
    Here {
        /// The reason.
        why: Why,
        /// What its application is called, else the source's name, when the
        /// server listed it.
        source: String,
    },
}

/// Decides between the source's application and the player inside paapeOS.
/// `players` is `None` when the server has no such route; `installed` asks
/// the television, and only about a plain identifier.
pub fn plan(
    players: Option<&Players>,
    source: &str,
    platform: Option<&str>,
    installed: impl FnOnce(&str) -> bool,
) -> Plan {
    let listed =
        players.and_then(|players| players.sources.iter().find(|listed| listed.id == source));
    let name = listed.map_or_else(String::new, |listed| {
        listed.application.as_ref().unwrap_or(&listed.name).clone()
    });
    let here = |why| Plan::Here {
        why,
        source: name.clone(),
    };
    let Some(platform) = platform else {
        return here(Why::NoApplication);
    };
    if players.is_none() {
        return here(Why::NotOffered);
    }
    let app = listed.and_then(|listed| {
        listed
            .apps
            .iter()
            .find(|app| app.platform == platform && plain_id(&app.id))
    });
    match app {
        None => here(Why::NoApplication),
        Some(app) if !installed(&app.id) => here(Why::NotInstalled),
        Some(app) => Plan::HandOver {
            application: app.id.clone(),
            source: name,
        },
    }
}

/// The body of the request to watch `item` on this television itself, from
/// the point reached when `resume` is set, else from the beginning.
#[must_use]
pub fn request(item: &str, platform: &str, player: Option<&str>, resume: bool) -> String {
    let mut body = serde_json::json!({
        "item": item,
        "own": true,
        "platform": platform,
        "resume": resume,
    });
    if let Some(player) = player {
        body["player"] = player.into();
    }
    body.to_string()
}

/// Where the television remembers which player of a source it is.
#[must_use]
pub fn player_key(server: &str, source: &str) -> String {
    format!("paapeos-tv-player:{server}|{source}")
}

/// A sentence with the application's name in it.
fn of(sentence: &str, application: &str) -> String {
    sentence.replace("{application}", application)
}

/// What the screen says while the film is on its way.
#[must_use]
pub fn opening(application: &str, tr: Tr) -> String {
    of(tr.watch_waiting, application)
}

/// The film that was handed over, as the screens about it tell of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Film {
    /// Its name.
    pub title: String,
    /// Whether it is an episode.
    pub episode: bool,
    /// The point reached, in seconds, of one begun and not finished.
    pub begun: Option<u64>,
}

/// The screen for what became of `film`, from what the server answered.
#[must_use]
pub fn outcome(status: &Status, film: &Film, application: &str, tr: Tr) -> Screen {
    let screen = |heading: &str| Screen {
        heading: of(heading, application),
        title: film.title.clone(),
        ..Screen::default()
    };
    match (status.state, status.reason.as_deref()) {
        (State::Playing, _) => Screen {
            note: status.player.as_ref().map_or_else(String::new, |player| {
                tr.on_the_television.replace("{player}", &player.name)
            }),
            ..screen(tr.watch_playing)
        },
        (State::Open, _) if status.several() => which(&status.players, application, tr),
        // `no_player`, `unconfirmed`, and a reason this build does not know.
        // A server still looking after all that time found nobody.
        (State::Open | State::Waiting, _) => {
            let (heading, line) = if film.episode {
                (tr.the_episode_did_not_start, tr.choose_the_episode_there)
            } else {
                (tr.the_film_did_not_start, tr.choose_the_film_there)
            };
            Screen {
                line: of(line, application),
                note: film.begun.map_or_else(String::new, |at| {
                    #[allow(clippy::cast_precision_loss)] // far below 2^52
                    let point = crate::player::clock(at as f64 * 1000.0);
                    tr.stopped_at.replace("{point}", &point)
                }),
                ..screen(heading)
            }
        }
        (State::Failed, Some("refused")) => screen(tr.watch_refused),
        (State::Failed, _) => screen(tr.watch_unreachable),
    }
}

/// The question of which of `players` is this television. None is known to
/// be: even one alone may be in another room.
fn which(players: &[Player], application: &str, tr: Tr) -> Screen {
    if let [one] = players {
        return Screen {
            heading: tr.is_it_this_tv.replace("{player}", &one.name),
            ..Screen::default()
        };
    }
    Screen {
        heading: tr.which_tv.to_owned(),
        line: of(tr.choose_the_one_in_front, application)
            .replace("{n}", &players.len().to_string()),
        ..Screen::default()
    }
}

/// How far on a film played inside paapeOS goes once it moves, in
/// milliseconds: to the point reached (`begun`, in seconds), unless it was
/// chosen from its beginning (`afresh`).
#[must_use]
pub fn goes_on(begun: Option<u64>, afresh: bool) -> Option<i32> {
    begun
        .filter(|at| *at > 0 && !afresh)
        .and_then(|at| i32::try_from(at.checked_mul(1000)?).ok())
}

/// What the screen says of a request that was refused at once: the
/// application was not opened.
#[must_use]
pub fn refused_words(reason: Option<&str>, application: &str, tr: Tr) -> String {
    let sentence = if reason == Some("refused") {
        tr.refused_at_once
    } else {
        tr.refused_unreachable
    };
    of(sentence, application)
}

/// What somebody whose house is not at a secure address reads, where that is
/// needed.
#[must_use]
pub fn insecure(tr: Tr) -> &'static str {
    tr.insecure_house
}

/// Why a film does not play on this television at all, and what to do: not
/// in the application because of `why`, and not inside paapeOS either. `None`
/// when `inside` could have been, and only failed: its own reason is said.
#[must_use]
pub fn nowhere(why: Option<&Why>, inside: Inside, application: &str, tr: Tr) -> Option<String> {
    let words = match (why, inside) {
        (Some(Why::NotInstalled), _) => tr.install_to_watch,
        (Some(Why::Refused), _) => tr.open_it_yourself,
        (_, Inside::Ready) => return None,
        (_, Inside::Insecure) => insecure(tr),
        (Some(Why::NotOffered), Inside::NoPlayer | Inside::Elsewhere) => tr.house_cannot_open_films,
        (_, Inside::Elsewhere) => tr.plays_only_there,
        (_, Inside::NoPlayer) => tr.does_not_play_here_yet,
    };
    Some(words.replace("{application}", application))
}

/// Why the film plays here, as the screen says it over the film: only once
/// it does.
#[must_use]
pub fn why_words(why: &Why, application: &str, tr: Tr) -> String {
    let sentence = match why {
        Why::NotOffered => tr.here_not_offered,
        Why::NoApplication => tr.here_no_application,
        Why::NotInstalled => tr.here_not_installed,
        Why::Refused => tr.here_not_opened,
    };
    of(sentence, application)
}

/// How far one step of the hand-over is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// It happened.
    Done,
    /// It is happening.
    Doing,
}

/// The hand-over screen: one sentence large, the title under it, what has
/// happened so far and, while there is nothing to choose, how to leave.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    /// The large sentence.
    pub heading: String,
    /// What to do, under it.
    pub line: String,
    /// The film.
    pub title: String,
    /// What is known of the film, quieter.
    pub note: String,
    /// What happened and what is happening.
    pub steps: Vec<(Mark, String)>,
    /// The line at the bottom.
    pub leave: String,
}

/// The screen as HTML, every text escaped.
#[must_use]
pub fn html(screen: &Screen) -> String {
    let mut out = format!("<h1>{}</h1>", escaped(&screen.heading));
    for (class, text) in [
        ("do", &screen.line),
        ("what", &screen.title),
        ("note", &screen.note),
    ] {
        if !text.is_empty() {
            out.push_str(&format!(r#"<p class="{class}">{}</p>"#, escaped(text)));
        }
    }
    if !screen.steps.is_empty() {
        out.push_str("<ul>");
        for (mark, text) in &screen.steps {
            let (class, shape) = match mark {
                Mark::Done => ("done", r#"<path d="M4.5 12.5l5 5 10-11"/>"#),
                Mark::Doing => (
                    "doing",
                    r#"<circle cx="12" cy="12" r="8.5" opacity=".3"/><path d="M12 3.5a8.5 8.5 0 0 1 8.5 8.5"/>"#,
                ),
            };
            out.push_str(&format!(
                r#"<li class="{class}"><svg aria-hidden="true" viewBox="0 0 24 24">{shape}</svg>{}</li>"#,
                escaped(text)
            ));
        }
        out.push_str("</ul>");
    }
    if !screen.leave.is_empty() {
        out.push_str(&format!(
            r#"<p class="leave">{}</p>"#,
            escaped(&screen.leave)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::words as of_language;
    use paapeos_core::presentation::i18n::Lang;

    const EN: Tr = of_language(Lang::En);
    const PT: Tr = of_language(Lang::Pt);

    /// The answer as the server's route writes it.
    const PLAYERS: &str = r#"{"sources":[{"id":"films","name":"Films","players":[
        {"id":"p1","name":"Living room","product":"Films for TV","platform":"tizen","controllable":true}],
        "apps":[{"platform":"android-tv","id":"org.example.films"},{"platform":"tizen","id":"AbCdE12345.Films"}],
        "error":null}]}"#;

    fn players() -> Players {
        serde_json::from_str(PLAYERS).unwrap()
    }

    #[test]
    fn a_television_is_one_platform_and_a_browser_none() {
        assert_eq!(platform(true, false), Some("tizen"));
        assert_eq!(platform(false, true), Some("android-tv"));
        assert_eq!(platform(false, false), None);
    }

    #[test]
    fn the_application_of_this_platform_is_handed_the_film() {
        let players = players();
        for (platform, id) in [
            ("tizen", "AbCdE12345.Films"),
            ("android-tv", "org.example.films"),
        ] {
            assert_eq!(
                plan(Some(&players), "films", Some(platform), |asked| asked == id),
                Plan::HandOver {
                    application: id.into(),
                    source: "Films".into()
                }
            );
        }
    }

    #[test]
    fn the_application_is_told_of_by_its_own_name_when_the_server_says_it() {
        let mut players = players();
        let named = |players: &Players, installed: bool| {
            let planned = plan(Some(players), "films", Some("tizen"), |_| installed);
            match planned {
                Plan::HandOver { source, .. } | Plan::Here { source, .. } => source,
            }
        };
        assert_eq!(named(&players, true), "Films", "an older server");
        players.sources[0].application = Some("Player".into());
        assert_eq!(named(&players, true), "Player");
        assert_eq!(named(&players, false), "Player");
    }

    #[test]
    fn a_film_played_here_goes_on_only_when_it_was_begun_and_not_chosen_afresh() {
        for (begun, afresh, expected) in [
            (None, false, None),
            (Some(0), false, None),
            (Some(3_960), true, None),
            (Some(3_960), false, Some(3_960_000)),
            (Some(u64::MAX), false, None),
        ] {
            assert_eq!(goes_on(begun, afresh), expected, "{begun:?} {afresh}");
        }
    }

    #[test]
    fn without_an_application_it_plays_here_and_says_why() {
        let players = players();
        let why = |players: Option<&Players>, source: &str, platform, installed| match plan(
            players,
            source,
            platform,
            |_| installed,
        ) {
            Plan::Here { why, .. } => why,
            over => panic!("{over:?}"),
        };
        let all = Some(&players);
        assert_eq!(why(None, "films", Some("tizen"), true), Why::NotOffered);
        assert_eq!(why(all, "films", None, true), Why::NoApplication);
        assert_eq!(why(all, "other", Some("tizen"), true), Why::NoApplication);
        assert_eq!(why(all, "films", Some("webos"), true), Why::NoApplication);
        assert_eq!(why(all, "films", Some("tizen"), false), Why::NotInstalled);
    }

    #[test]
    fn an_identifier_that_is_not_plain_never_reaches_the_television() {
        let long = "a".repeat(129);
        for bad in ["", "a b", "a/b", "a;b", "org.example\n", "é", long.as_str()] {
            assert!(!plain_id(bad), "{bad:?}");
            let mut players = players();
            players.sources[0].apps = vec![App {
                platform: "tizen".into(),
                id: bad.into(),
            }];
            let planned = plan(Some(&players), "films", Some("tizen"), |_| {
                panic!("the television was asked about {bad:?}")
            });
            assert!(matches!(
                planned,
                Plan::Here {
                    why: Why::NoApplication,
                    ..
                }
            ));
        }
        assert!(plain_id(&"a".repeat(128)));
        assert!(plain_id("A1.b_c-d"));
    }

    #[test]
    fn each_state_the_server_answers_has_its_sentence() {
        let status = |json: &str| serde_json::from_str::<Status>(json).unwrap();
        for (json, sentence) in [
            (
                r#"{"state":"waiting","player":null,"reason":null,"players":[]}"#,
                "The film did not start",
            ),
            (
                r#"{"state":"playing","player":{"id":"p1","name":"Living room"}}"#,
                "It is playing in Films.",
            ),
            (
                r#"{"state":"open","player":null,"reason":"no_player"}"#,
                "The film did not start",
            ),
            (
                r#"{"state":"open","player":{"id":"p1","name":"Living room"},"reason":"unconfirmed"}"#,
                "The film did not start",
            ),
            (
                r#"{"state":"open","reason":"a_word_of_a_newer_server"}"#,
                "The film did not start",
            ),
            (
                r#"{"state":"open","reason":"several","players":[{"id":"p1","name":"A"},{"id":"p2","name":"B"}]}"#,
                "Which TV are you at?",
            ),
            (
                r#"{"state":"open","reason":"several","players":[{"id":"p1","name":"Living room"}]}"#,
                "Is Living room this TV?",
            ),
            (
                r#"{"state":"failed","reason":"refused"}"#,
                "Films refused the title: choose it there.",
            ),
            (
                r#"{"state":"failed","reason":"unreachable"}"#,
                "The media server could not be asked: choose the title in Films.",
            ),
        ] {
            let status = status(json);
            let film = Film::default();
            let [en, pt] = [EN, PT].map(|tr| outcome(&status, &film, "Films", tr).heading);
            assert_eq!(en, sentence);
            assert!(!pt.is_empty() && pt != en && !pt.contains('{'), "{pt}");
            assert_eq!(status.several(), sentence.ends_with('?'));
        }
        // A state this build does not know is not read as another.
        assert!(serde_json::from_str::<Status>(r#"{"state":"paused"}"#).is_err());
        // Nothing to choose from is no question.
        assert!(!status(r#"{"state":"open","reason":"several"}"#).several());
    }

    #[test]
    fn the_screens_say_who_plays_and_what_to_look_for() {
        let read = |json: &str| serde_json::from_str::<Status>(json).unwrap();
        let film = Film {
            title: "Glass Moons, S2 E5".into(),
            episode: true,
            begun: Some(1_512),
        };
        let playing = read(r#"{"state":"playing","player":{"id":"p1","name":"Bedroom"}}"#);
        let playing = outcome(&playing, &film, "Player", EN);
        assert_eq!(playing.heading, "It is playing in Player.");
        assert_eq!(playing.note, "On the television: Bedroom");
        let unnamed = outcome(&read(r#"{"state":"playing"}"#), &film, "Player", EN);
        assert_eq!(unnamed.note, "");

        let open = read(r#"{"state":"open","reason":"no_player"}"#);
        let told = outcome(&open, &film, "Player", EN);
        assert_eq!(told.heading, "The episode did not start");
        assert_eq!(told.line, "Open Player and choose the episode there:");
        assert_eq!(told.title, film.title);
        assert_eq!(told.note, "Stopped at 25:12");
        let told = outcome(&open, &Film::default(), "Player", PT);
        assert_eq!(told.heading, "O filme não começou");
        assert_eq!(told.line, "Abra o Player e escolha o filme lá:");
        assert_eq!(told.note, "");

        let several = read(
            r#"{"state":"open","reason":"several","players":[{"id":"p1","name":"A"},{"id":"p2","name":"B"}]}"#,
        );
        assert_eq!(
            outcome(&several, &film, "Player", EN).line,
            "Player shows 2 TVs of the house. Choose the one in front of you: paapeOS will try \
             to open the title on it."
        );
    }

    #[test]
    fn a_player_is_remembered_only_when_the_title_was_seen_on_it() {
        for (state, reason, expected) in [
            (State::Playing, None, Memory::Remember),
            (State::Open, Some("unconfirmed"), Memory::Forget),
            (State::Failed, Some("refused"), Memory::Forget),
            (State::Failed, Some("unreachable"), Memory::Forget),
            (State::Open, Some("several"), Memory::Keep),
            (State::Open, Some("no_player"), Memory::Keep),
            (State::Open, None, Memory::Keep),
            (State::Waiting, None, Memory::Keep),
        ] {
            assert_eq!(memory(state, reason), expected, "{state:?} {reason:?}");
        }
    }

    #[test]
    fn a_request_refused_at_once_opens_nothing() {
        let started: Started = serde_json::from_str(
            r#"{"watch":"w_3f9a","state":"failed","app":null,"player":null,"wait_secs":0,"reason":"refused"}"#,
        )
        .unwrap();
        assert_eq!(started.state, State::Failed);
        for (reason, sentence) in [
            (started.reason.as_deref(), "Films refused the title."),
            (
                Some("unreachable"),
                "The media server could not be asked for Films.",
            ),
        ] {
            let [en, pt] = [EN, PT].map(|tr| refused_words(reason, "Films", tr));
            assert_eq!(en, sentence);
            assert!(!en.contains("choose") && pt != en && pt.contains("Films"));
        }
    }

    #[test]
    fn a_store_number_is_tried_and_opening_says_whether_it_is_there() {
        let no_match = "NotFoundError: No matched application found.";
        let unknown = Some(no_match);
        assert!(may_open("AbCdE12345.Films", None));
        assert!(may_open("3201500000000", unknown));
        assert!(may_open("3201500000000", Some("NotFoundError")));
        assert!(!may_open("AbCdE12345.Films", unknown));
        assert!(!may_open("3201500000000", Some("SecurityError: no")));
        assert!(!may_open("3201500000000", Some("NotFoundErrors")));
        assert!(!may_open("", unknown));
        assert_eq!(unopened(no_match), Why::NotInstalled);
        assert_eq!(unopened("UnknownError: busy"), Why::Refused);
    }

    #[test]
    fn each_reason_to_play_here_has_its_sentence() {
        for (why, sentence) in [
            (
                Why::NotOffered,
                "This house cannot hand a film to another application yet: playing here.",
            ),
            (
                Why::NoApplication,
                "There is no application for this television: playing here.",
            ),
            (
                Why::NotInstalled,
                "Films is not installed on this television: playing here.",
            ),
            (
                Why::Refused,
                "Films did not open on this television: playing here.",
            ),
        ] {
            let [en, pt] = [EN, PT].map(|tr| why_words(&why, "Films", tr));
            assert_eq!(en, sentence);
            assert!(pt.contains("reproduzindo aqui"), "{pt}");
        }
    }

    #[test]
    fn a_source_that_plays_only_in_its_application_is_named_and_never_plays_here() {
        let catalogue: Catalogue = serde_json::from_str(
            r#"{"sources":[
                {"id":"films","name":"Films","libraries":[],"plays_here":true},
                {"id":"older","name":"Older","libraries":[]},
                {"id":"house","name":"House","libraries":[],"plays_here":false}]}"#,
        )
        .unwrap();
        for (source, name) in [
            ("films", None),
            ("older", None),
            ("house", Some("House")),
            ("gone", None),
        ] {
            let found = only_in_its_application(&catalogue, source);
            assert_eq!(found.as_deref(), name, "{source}");
        }
        let words = |why| nowhere(why, Inside::Elsewhere, "House", EN).expect("a sentence");
        for why in [None, Some(&Why::NoApplication)] {
            assert_eq!(
                words(why),
                "This plays only in House, which this television does not have. Watch it on a \
                 phone or a computer."
            );
        }
        assert!(words(Some(&Why::NotInstalled)).starts_with("House is not installed"));
        assert!(words(Some(&Why::Refused)).starts_with("House did not open"));
        assert!(words(Some(&Why::NotOffered)).starts_with("This house cannot open films"));
    }

    #[test]
    fn a_film_plays_inside_paapeos_only_where_it_can() {
        let house = "https://paapeos.example.org";
        assert_eq!(inside(house, true, false), Inside::Ready);
        assert_eq!(inside(house, false, false), Inside::Ready, "a browser");
        assert_eq!(inside(house, false, true), Inside::NoPlayer);
        let plain = "http://192.0.2.7";
        assert_eq!(inside(plain, true, false), Inside::Insecure);
        assert_eq!(inside(plain, false, true), Inside::NoPlayer);
    }

    #[test]
    fn a_film_that_plays_nowhere_has_one_sentence_with_what_to_do() {
        let every = [
            Why::NotOffered,
            Why::NoApplication,
            Why::NotInstalled,
            Why::Refused,
        ];
        for why in &every {
            for inside in [Inside::NoPlayer, Inside::Insecure] {
                let words = nowhere(Some(why), inside, "Films", EN).expect("a sentence");
                assert!(!words.contains("playing here"), "{words}");
                assert!(!words.contains('{'), "{words}");
            }
        }
        assert_eq!(
            nowhere(Some(&Why::NotInstalled), Inside::NoPlayer, "Films", EN).as_deref(),
            Some(
                "Films is not installed on this television. Install it from the television's \
                 store to watch."
            )
        );
        // It could play here, and only failed: the failure has its own words,
        // unless something can be done about the application.
        for (why, said) in [
            (None, false),
            (Some(&Why::NoApplication), false),
            (Some(&Why::NotOffered), false),
            (Some(&Why::NotInstalled), true),
            (Some(&Why::Refused), true),
        ] {
            let words = nowhere(why, Inside::Ready, "Films", EN);
            assert_eq!(words.is_some(), said, "{why:?}");
        }
    }

    #[test]
    fn the_request_is_for_this_television_and_names_the_remembered_player() {
        let body = |player| {
            serde_json::from_str::<serde_json::Value>(&request("812", "tizen", player, true))
                .unwrap()
        };
        assert_eq!(
            body(None),
            serde_json::json!({"item":"812","own":true,"platform":"tizen","resume":true})
        );
        assert_eq!(body(Some("p1"))["player"], "p1");
        assert!(request("812", "tizen", None, false).contains(r#""resume":false"#));
        assert_eq!(
            player_key("https://paapeos.example.org", "films"),
            "paapeos-tv-player:https://paapeos.example.org|films"
        );
        let started: Started = serde_json::from_str(
            r#"{"watch":"w_3f9a","state":"waiting","app":{"platform":"tizen","id":"a"},"player":null,"wait_secs":25}"#,
        )
        .unwrap();
        assert_eq!(started.watch, "w_3f9a");
        assert!(serde_json::from_str::<Started>(r#"{"error":"not found"}"#).is_err());
    }

    #[test]
    fn what_the_screen_shows_is_never_markup() {
        let hostile = "<img src=x>";
        let shown = html(&Screen {
            heading: hostile.into(),
            line: hostile.into(),
            title: hostile.into(),
            note: hostile.into(),
            steps: vec![(Mark::Done, hostile.into()), (Mark::Doing, hostile.into())],
            leave: hostile.into(),
        });
        assert!(!shown.contains("<img"), "{shown}");
        assert!(shown.contains(r#"<li class="done">"#) && shown.contains(r#"<li class="doing">"#));
        let empty = html(&Screen::default());
        assert!(!empty.contains("<ul>") && !empty.contains("leave"));
    }
}
