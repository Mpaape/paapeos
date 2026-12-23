//! "Watch" on the television (ADR 62): the media server's own application
//! plays, and the player inside paapeOS is for where there is none.
//!
//! What the three answers of the server hold, which application this
//! television opens, what each state is called and what the hand-over screen
//! says. The half that asks and opens is `web/watch.rs`.

use crate::draw::escaped;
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
/// that "Play here" is not offered for them.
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
pub fn unopened(why: String) -> Why {
    if not_found(&why) {
        Why::NotInstalled
    } else {
        Why::Refused(why)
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
    /// The television would not open it, in its own words.
    Refused(String),
}

/// What to do with a chosen film.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Ask the server, then open this application.
    HandOver {
        /// What the television opens it by.
        application: String,
        /// The source's name.
        source: String,
    },
    /// Play it inside paapeOS, and say why.
    Here {
        /// The reason.
        why: Why,
        /// The source's name, when the server listed it.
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
    let name = listed.map_or_else(String::new, |listed| listed.name.clone());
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

/// A sentence in English and in Portuguese.
pub type Words = (String, String);

fn words_of(en: &str, pt: &str, application: &str) -> Words {
    (
        en.replace("{application}", application),
        pt.replace("{application}", application),
    )
}

/// What the screen says of a state the server answered.
#[must_use]
pub fn words(state: State, reason: Option<&str>, application: &str) -> Words {
    let (en, pt) = match (state, reason) {
        (State::Waiting, _) => (
            "Opening {application} on this television…",
            "Abrindo o {application} nesta televisão…",
        ),
        (State::Playing, _) => (
            "It is playing in {application}.",
            "Está passando no {application}.",
        ),
        (State::Open, Some("several")) => (
            "Which of these is this television?",
            "Qual destes é esta televisão?",
        ),
        // `no_player`, `unconfirmed`, and a reason this build does not know.
        (State::Open, _) => (
            "{application} is open: choose the title there.",
            "O {application} está aberto: escolha o título nele.",
        ),
        (State::Failed, Some("refused")) => (
            "{application} refused the title: choose it there.",
            "O {application} recusou o título: escolha-o nele.",
        ),
        (State::Failed, _) => (
            "The media server could not be asked: choose the title in {application}.",
            "Não foi possível pedir ao servidor de mídia: escolha o título no {application}.",
        ),
    };
    words_of(en, pt, application)
}

/// What the screen says of a request that was refused at once: the
/// application was not opened.
#[must_use]
pub fn refused_words(reason: Option<&str>, application: &str) -> Words {
    let (en, pt) = if reason == Some("refused") {
        (
            "{application} refused the title.",
            "O {application} recusou o título.",
        )
    } else {
        (
            "The media server could not be asked for {application}.",
            "Não foi possível pedir o {application} ao servidor de mídia.",
        )
    };
    words_of(en, pt, application)
}

/// What the screen says when the server no longer keeps the request: it does
/// for some minutes only, and a film is longer.
#[must_use]
pub fn forgotten_words(application: &str) -> Words {
    words_of(
        "{application} was opened. What came of the title there is no longer known.",
        "O {application} foi aberto. O que houve com o título lá já não se sabe.",
        application,
    )
}

/// Why the film plays here, as the screen says it.
#[must_use]
pub fn why_words(why: &Why, application: &str) -> Words {
    let (en, pt) = match why {
        Why::NotOffered => (
            "This server cannot hand a film to another application: playing here.",
            "Este servidor não passa filmes a outro aplicativo: reproduzindo aqui.",
        ),
        Why::NoApplication => (
            "There is no application for this television: playing here.",
            "Não há aplicativo para esta televisão: reproduzindo aqui.",
        ),
        Why::NotInstalled => (
            "{application} is not installed on this television: playing here.",
            "O {application} não está instalado nesta televisão: reproduzindo aqui.",
        ),
        Why::Refused(_) => (
            "{application} did not open on this television: playing here.",
            "O {application} não abriu nesta televisão: reproduzindo aqui.",
        ),
    };
    with_what_was_said(why, words_of(en, pt, application))
}

/// What the screen says in place of [`why_words`] when the film cannot play
/// here either.
#[must_use]
pub fn elsewhere_words(why: &Why, application: &str) -> Words {
    let (en, pt) = match why {
        Why::NotOffered => (
            "This server cannot hand this film to {application}, and it plays only there.",
            "Este servidor não passa este filme ao {application}, e ele só toca lá.",
        ),
        Why::NoApplication => (
            "There is no application for this television, and this film plays only in {application}.",
            "Não há aplicativo para esta televisão, e este filme só toca no {application}.",
        ),
        Why::NotInstalled => (
            "{application} is not installed on this television, and this film plays only there.",
            "O {application} não está instalado nesta televisão, e este filme só toca nele.",
        ),
        Why::Refused(_) => (
            "{application} did not open on this television, and this film plays only there.",
            "O {application} não abriu nesta televisão, e este filme só toca nele.",
        ),
    };
    with_what_was_said(why, words_of(en, pt, application))
}

/// The sentences, followed by what the television said when it would not
/// open the application.
fn with_what_was_said(why: &Why, (mut en, mut pt): Words) -> Words {
    if let Why::Refused(said) = why {
        for sentence in [&mut en, &mut pt] {
            sentence.push_str(" (");
            sentence.push_str(&crate::diagnosis::shortened(said, 80));
            sentence.push(')');
        }
    }
    (en, pt)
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
    /// The film.
    pub title: String,
    /// What happened and what is happening.
    pub steps: Vec<(Mark, String)>,
    /// The line at the bottom.
    pub leave: String,
}

/// The screen as HTML, every text escaped.
#[must_use]
pub fn html(screen: &Screen) -> String {
    let mut out = format!(
        r#"<h1>{}</h1><p class="what">{}</p>"#,
        escaped(&screen.heading),
        escaped(&screen.title)
    );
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
                "Opening Films on this television…",
            ),
            (
                r#"{"state":"playing","player":{"id":"p1","name":"Living room"}}"#,
                "It is playing in Films.",
            ),
            (
                r#"{"state":"open","player":null,"reason":"no_player"}"#,
                "Films is open: choose the title there.",
            ),
            (
                r#"{"state":"open","player":{"id":"p1","name":"Living room"},"reason":"unconfirmed"}"#,
                "Films is open: choose the title there.",
            ),
            (
                r#"{"state":"open","reason":"a_word_of_a_newer_server"}"#,
                "Films is open: choose the title there.",
            ),
            (
                r#"{"state":"open","reason":"several","players":[{"id":"p1","name":"A"},{"id":"p2","name":"B"}]}"#,
                "Which of these is this television?",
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
            let (en, pt) = words(status.state, status.reason.as_deref(), "Films");
            assert_eq!(en, sentence);
            assert!(!pt.is_empty() && pt != en && !pt.contains('{'), "{pt}");
            assert_eq!(status.several(), sentence.starts_with("Which"));
        }
        let (en, pt) = forgotten_words("Films");
        assert!(
            en.starts_with("Films was opened.") && !en.contains("playing"),
            "{en}"
        );
        assert!(pt.starts_with("O Films foi aberto."), "{pt}");
        // A state this build does not know is not read as another.
        assert!(serde_json::from_str::<Status>(r#"{"state":"paused"}"#).is_err());
        // Nothing to choose from is no question.
        assert!(!status(r#"{"state":"open","reason":"several"}"#).several());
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
            let (en, pt) = refused_words(reason, "Films");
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
        assert_eq!(unopened(no_match.into()), Why::NotInstalled);
        let other = "UnknownError: busy".to_owned();
        assert_eq!(unopened(other.clone()), Why::Refused(other));
    }

    #[test]
    fn each_reason_to_play_here_has_its_sentence() {
        for (why, sentence) in [
            (
                Why::NotOffered,
                "This server cannot hand a film to another application: playing here.",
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
                Why::Refused("UnknownError".into()),
                "Films did not open on this television: playing here. (UnknownError)",
            ),
        ] {
            let (en, pt) = why_words(&why, "Films");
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
        for why in [
            Why::NotOffered,
            Why::NoApplication,
            Why::NotInstalled,
            Why::Refused("UnknownError".into()),
        ] {
            let (en, pt) = elsewhere_words(&why, "House");
            assert!(en.contains("House") && pt.contains("House"), "{en} {pt}");
            assert!(!en.contains("playing here"), "{en}");
            assert!(!pt.contains("reproduzindo aqui"), "{pt}");
            assert_eq!(
                en.ends_with("(UnknownError)"),
                matches!(why, Why::Refused(_)),
                "{en}"
            );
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
            title: hostile.into(),
            steps: vec![(Mark::Done, hostile.into()), (Mark::Doing, hostile.into())],
            leave: hostile.into(),
        });
        assert!(!shown.contains("<img"), "{shown}");
        assert!(shown.contains(r#"<li class="done">"#) && shown.contains(r#"<li class="doing">"#));
        let empty = html(&Screen::default());
        assert!(!empty.contains("<ul>") && !empty.contains("leave"));
    }
}
