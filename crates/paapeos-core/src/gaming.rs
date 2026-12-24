//! Gaming computers (ADR 50): whether one is off, free or busy, and waking
//! it up. paapeOS neither streams nor pairs: the person's device does both
//! with the streaming product's own client. An adapter
//! (`paapeos-providers`) fills the port, and the section `games` shows it.

use crate::ports::{ProviderError, ProviderResult};
use crate::Section;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// What a computer is doing, as far as its streaming service says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ComputerStatus {
    /// Nothing answers at its address: off, asleep or out of reach.
    Off,
    /// It answers and streams nothing.
    Free,
    /// It answers and runs something for a stream.
    Busy,
}

impl ComputerStatus {
    /// The word used in JSON and in the keys of texts.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ComputerStatus::Off => "off",
            ComputerStatus::Free => "free",
            ComputerStatus::Busy => "busy",
        }
    }
}

/// What a computer's streaming service answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerState {
    /// Off, free or busy.
    pub status: ComputerStatus,
    /// The name the computer gives itself, when it answered. Untrusted.
    #[serde(default)]
    pub hostname: Option<String>,
    /// The stable id a streaming client knows the computer by, when it
    /// answered. Untrusted.
    #[serde(default)]
    pub client_id: Option<String>,
}

impl ComputerState {
    /// A computer that does not answer: nothing else is known of it.
    #[must_use]
    pub fn off() -> ComputerState {
        ComputerState {
            status: ComputerStatus::Off,
            hostname: None,
            client_id: None,
        }
    }
}

/// An application the owner declared a computer streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerApp {
    /// Its name, as the streaming service has it.
    pub name: String,
    /// The game it is, by the name that joins it to the same game on another
    /// computer; `None` for what is no game, such as the whole desktop.
    pub game: Option<String>,
}

/// One gaming computer and its streaming service.
#[async_trait]
pub trait GamingComputer: Send + Sync {
    /// The name people read.
    fn name(&self) -> String;
    /// Where its streaming service answers, as `host:port`.
    fn address(&self) -> String;
    /// The apps the owner declared it streams, in the order declared.
    fn apps(&self) -> Vec<ComputerApp>;
    /// The program a person opens on their device to play its stream.
    fn program(&self) -> String;
    /// Whether it can be woken: the address its wake-up needs is configured.
    fn can_wake(&self) -> bool;
    /// How long a wake-up waits for the streaming service to answer.
    fn wake_wait(&self) -> Duration;
    /// What its streaming service says now. A computer that does not answer
    /// is [`ComputerStatus::Off`], not an error.
    async fn state(&self) -> ProviderResult<ComputerState>;
    /// Sends the wake-up. That it was sent says nothing about whether the
    /// computer got it.
    async fn wake(&self) -> ProviderResult<()>;
    /// Whether what it streams can be ended from here: what that needs is
    /// configured.
    fn can_release(&self) -> bool {
        false
    }
    /// Ends what it streams, so that it is free. Progress that was not saved
    /// is lost.
    async fn release(&self) -> ProviderResult<()> {
        Err(ProviderError::Invalid(
            "nothing here ends what this computer streams".to_string(),
        ))
    }
}

/// One computer, as `GET /api/v1/games/computers` answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerEntry {
    /// Its `[[services]]` id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Where its streaming service answers, as `host:port`.
    pub address: String,
    /// The program a person opens on their device to play.
    pub program: String,
    /// The apps the owner declared.
    pub apps: Vec<String>,
    /// What its streaming service said.
    pub state: Section<ComputerState>,
    /// Whether this caller may wake it, or stop waiting for it.
    pub may_wake: bool,
    /// Whether a wake-up of it is being waited for now.
    pub waking: bool,
    /// Whether this caller may end what it streams now.
    #[serde(default)]
    pub may_release: bool,
    /// Whether this caller is who started, through paapeOS, what it streams.
    #[serde(default)]
    pub yours: bool,
}

/// Every gaming computer the caller is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputersView {
    /// The computers, in the order of the configuration.
    pub computers: Vec<ComputerEntry>,
}

/// What joins two applications that are one game: the name without the
/// spaces around it, its case or its accents. The key of a key is itself, so
/// a game is found by its name and by its id alike.
///
/// # Examples
///
/// ```
/// use paapeos_core::gaming::game_key;
///
/// assert_eq!(game_key(" Pokémon Café "), game_key("POKEMON CAFE"));
/// assert_ne!(game_key("Portal"), game_key("Portal 2"));
/// assert_eq!(game_key(&game_key("Rally™")), game_key("Rally™"));
/// ```
#[must_use]
pub fn game_key(name: &str) -> String {
    // Taken apart first: that may bring capitals (`™` is `TM`) and spaces.
    let plain: String = icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd()
        .normalize(name)
        .chars()
        .filter(|letter| !('\u{300}'..='\u{36f}').contains(letter))
        .collect();
    plain.to_lowercase().trim().to_string()
}

/// A computer as the choice of one for a game sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    /// What it is doing; `None` when it could not be read.
    pub status: Option<ComputerStatus>,
    /// Whether a wake-up of it is being waited for.
    pub waking: bool,
    /// Whether paapeOS has what waking it needs.
    pub can_wake: bool,
    /// Whether this person may wake it.
    pub may_wake: bool,
    /// Whether this person started this game on it, and it was not free since.
    pub yours: bool,
    /// Whether this person started another game on it, and it was not free
    /// since.
    pub yours_other: bool,
    /// Whether this person played this game on it last.
    pub last: bool,
}

/// Why a computer is chosen for a game, or why none can be, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Reason {
    /// It runs this game for this person already.
    Yours,
    /// It answers and streams nothing.
    Free,
    /// It is being woken already.
    Waking,
    /// It is off, and this person may wake it.
    Off,
    /// It streams for somebody else, or for nobody paapeOS knows of.
    Busy,
    /// It streams another game this person started.
    OtherGame,
    /// It is off, and this person may not wake it.
    MayNotWake,
    /// It is off, and paapeOS has nothing to wake it with.
    CannotWake,
    /// It could not be read.
    Unread,
}

impl Reason {
    /// The word used in JSON and in the keys of texts.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Reason::Yours => "yours",
            Reason::Free => "free",
            Reason::Waking => "waking",
            Reason::Off => "off",
            Reason::Busy => "busy",
            Reason::OtherGame => "other_game",
            Reason::MayNotWake => "may_not_wake",
            Reason::CannotWake => "cannot_wake",
            Reason::Unread => "unread",
        }
    }

    /// Whether the game can be played there: what is busy is never taken.
    #[must_use]
    pub fn takes(self) -> bool {
        self <= Reason::Off
    }
}

impl Candidate {
    /// What it means for the game now.
    #[must_use]
    pub fn reason(&self) -> Reason {
        match self.status {
            Some(ComputerStatus::Free) => Reason::Free,
            Some(ComputerStatus::Busy) if self.yours => Reason::Yours,
            Some(ComputerStatus::Busy) if self.yours_other => Reason::OtherGame,
            Some(ComputerStatus::Busy) => Reason::Busy,
            _ if self.waking => Reason::Waking,
            None => Reason::Unread,
            Some(_) if self.may_wake => Reason::Off,
            Some(_) if self.can_wake => Reason::MayNotWake,
            Some(_) => Reason::CannotWake,
        }
    }
}

/// The computer to play a game on: the place of the best of `candidates`,
/// which come in the order of the configuration, and why. Among equals it is
/// the one this person played the game on last, then the first. `None` only
/// without a candidate; a reason that does not [take](Reason::takes) says why
/// the game cannot be played now.
///
/// # Examples
///
/// ```
/// use paapeos_core::gaming::{choose, Candidate, ComputerStatus, Reason};
///
/// let busy = Candidate {
///     status: Some(ComputerStatus::Busy),
///     waking: false,
///     can_wake: true,
///     may_wake: true,
///     yours: false,
///     yours_other: false,
///     last: true,
/// };
/// let off = Candidate { status: Some(ComputerStatus::Off), last: false, ..busy };
/// assert_eq!(choose(&[busy, off]), Some((1, Reason::Off)));
/// ```
#[must_use]
pub fn choose(candidates: &[Candidate]) -> Option<(usize, Reason)> {
    candidates
        .iter()
        .enumerate()
        .min_by_key(|(place, one)| (one.reason(), !one.last, *place))
        .map(|(place, one)| (place, one.reason()))
}

/// One computer that has a game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameComputer {
    /// Its `[[services]]` id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The game's place in its declared apps.
    pub app: usize,
    /// What it means for the game now.
    pub reason: Reason,
    /// The same, as a sentence in the caller's language.
    pub text: String,
    /// Whether this caller may end what it streams now.
    pub may_release: bool,
}

/// One game, on every computer that has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameTile {
    /// What names it: its [`game_key`].
    pub id: String,
    /// The name people read, as the first computer has it.
    pub name: String,
    /// The path of the cover a game library holds of a game of this name.
    #[serde(default)]
    pub cover: Option<String>,
    /// The computers that have it, in the order of the configuration.
    pub computers: Vec<GameComputer>,
    /// The computer it is played on unless the caller names another; `None`
    /// when it cannot be played now.
    pub computer: Option<String>,
    /// Why that one, or why none.
    pub reason: Reason,
    /// The same, as a sentence in the caller's language.
    pub text: String,
}

/// `GET /api/v1/games/play`: the games of the gaming computers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GamesToPlay {
    /// The games, by name.
    pub games: Vec<GameTile>,
}

/// One game of [`join`]: its key, its name, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    /// Its [`game_key`].
    pub key: String,
    /// The name people read, as the first computer has it.
    pub name: String,
    /// Each computer that has it, by its place in the list, and the game's
    /// place in its apps.
    pub on: Vec<(usize, usize)>,
}

/// The games of `computers`, each with the applications that are it, sorted
/// by name. What is no game is left out, and of two applications of one
/// computer that are one game the first counts.
///
/// # Examples
///
/// ```
/// use paapeos_core::gaming::{join, ComputerApp};
///
/// let app = |name: &str| ComputerApp { name: name.into(), game: Some(name.into()) };
/// let desktop = ComputerApp { name: "Desktop".into(), game: None };
/// let games = join(&[vec![desktop, app("Céleste")], vec![app("CELESTE ")]]);
/// assert_eq!(games.len(), 1);
/// assert_eq!(games[0].on, [(0, 1), (1, 0)]);
/// ```
#[must_use]
pub fn join(computers: &[Vec<ComputerApp>]) -> Vec<Joined> {
    let mut games: Vec<Joined> = Vec::new();
    for (computer, apps) in computers.iter().enumerate() {
        for (app, declared) in apps.iter().enumerate() {
            let Some(name) = declared.game.as_deref().map(str::trim) else {
                continue;
            };
            let key = game_key(name);
            if key.is_empty() {
                continue;
            }
            match games.iter_mut().find(|game| game.key == key) {
                Some(game) if game.on.iter().any(|(on, _)| *on == computer) => {}
                Some(game) => game.on.push((computer, app)),
                None => games.push(Joined {
                    key,
                    name: name.to_string(),
                    on: vec![(computer, app)],
                }),
            }
        }
    }
    games.sort_by(|one, other| one.key.cmp(&other.key));
    games
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: Candidate = Candidate {
        status: Some(ComputerStatus::Off),
        waking: false,
        can_wake: true,
        may_wake: true,
        yours: false,
        yours_other: false,
        last: false,
    };
    const FREE: Candidate = Candidate {
        status: Some(ComputerStatus::Free),
        ..OFF
    };
    const BUSY: Candidate = Candidate {
        status: Some(ComputerStatus::Busy),
        ..OFF
    };

    #[test]
    fn the_best_computer_that_is_free_is_chosen_and_what_is_busy_never_taken() {
        let last = |one: Candidate| Candidate { last: true, ..one };
        let waking = Candidate {
            waking: true,
            may_wake: false,
            ..OFF
        };
        let not_mine = Candidate {
            may_wake: false,
            ..OFF
        };
        let no_address = Candidate {
            can_wake: false,
            ..not_mine
        };
        let mine = Candidate {
            yours: true,
            ..BUSY
        };
        let other_of_mine = Candidate {
            yours_other: true,
            ..BUSY
        };
        let silent = Candidate {
            status: None,
            ..OFF
        };
        for (candidates, expected) in [
            // One that answers and is free, wherever it is in the list.
            (vec![BUSY, OFF, FREE], (2, Reason::Free)),
            (vec![last(BUSY), last(OFF), FREE], (2, Reason::Free)),
            // Else one that is woken, already or by this person.
            (vec![BUSY, OFF], (1, Reason::Off)),
            (vec![OFF, waking], (1, Reason::Waking)),
            // Else it is said why none is.
            (vec![not_mine, BUSY], (1, Reason::Busy)),
            (vec![no_address, not_mine], (1, Reason::MayNotWake)),
            (vec![silent, no_address], (1, Reason::CannotWake)),
            (vec![silent], (0, Reason::Unread)),
            // Among equals the one played on last, then the first.
            (vec![FREE, last(FREE)], (1, Reason::Free)),
            (vec![OFF, OFF], (0, Reason::Off)),
            (vec![BUSY, last(BUSY)], (1, Reason::Busy)),
            // What this person left running is where they go on.
            (vec![FREE, mine], (1, Reason::Yours)),
            (vec![FREE, other_of_mine], (0, Reason::Free)),
            (vec![other_of_mine], (0, Reason::OtherGame)),
        ] {
            assert_eq!(choose(&candidates), Some(expected), "{candidates:?}");
            let takes = matches!(
                expected.1,
                Reason::Yours | Reason::Free | Reason::Waking | Reason::Off
            );
            assert_eq!(expected.1.takes(), takes, "{expected:?}");
        }
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn a_game_is_found_by_its_id_whatever_its_name_is_written_with() {
        for name in [
            "Rally™",
            "Ａｃｅ ²",
            "İzmir",
            "\u{a0}¨Ünder ﬁre\u{a0}",
            "ΟΔΟΣ",
            "Ação",
        ] {
            let key = game_key(name);
            assert_eq!(game_key(&key), key, "{name}");
        }
        assert_eq!(game_key("Rally™"), game_key("RALLY™ "));
    }

    #[test]
    fn one_game_of_two_computers_is_joined_by_its_name_or_by_what_it_is_said_to_be() {
        let app = |name: &str, game: Option<&str>| ComputerApp {
            name: name.into(),
            game: game.map(str::to_string),
        };
        let named = |name: &str| app(name, Some(name));
        let games = join(&[
            vec![app("Desktop", None), named("Ação Total"), named("Rally")],
            vec![
                app("Desktop", None),
                named("  ACAO TOTAL "),
                app("rally-launcher.exe", Some("rally")),
                named("Rally"),
                named(" "),
            ],
        ]);
        let found: Vec<_> = games
            .iter()
            .map(|game| (game.name.as_str(), game.on.as_slice()))
            .collect();
        assert_eq!(
            found,
            [
                ("Ação Total", &[(0, 1), (1, 1)][..]),
                ("Rally", &[(0, 2), (1, 2)][..]),
            ]
        );
    }
}
