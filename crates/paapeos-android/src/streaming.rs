//! Playing a gaming computer's stream in the application a person installed
//! for it (ADR 50). This file is the adapter for `Moonlight`: the activity and
//! the names of its extras are its internal interface, read in its version
//! 12.2 (`ShortcutTrampoline`, made for its launcher shortcuts). The activity
//! is exported and has no intent filter, so no browser can start it.
//!
//! The computer has to be paired in that application already; the server
//! cannot tell whether it is, and neither can this client.

use crate::intent::{Intent, Target};
use paapeos_client::Url;
use paapeos_core::gaming::{ComputerStatus, ComputersView};
use paapeos_core::section::FailureKind;
use paapeos_core::Section;

/// The program's name, as the server gives it for a computer it plays.
pub const PROGRAM: &str = "Moonlight";
/// The client's manifest lists it under `<queries>`.
pub(crate) const PACKAGE: &str = "com.limelight";
const ACTIVITY: &str = "com.limelight.ShortcutTrampoline";
const COMPUTER: &str = "UUID";
const APP: &str = "AppName";

/// What the server's page `/games/computers/{id}/play?app=N` asks to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The computer's id.
    pub computer: String,
    /// Which of its declared apps; without one, the program lists them.
    pub app: Option<usize>,
    /// The page, which says in words what to open.
    pub page: Url,
}

/// What the page at `address` asks to play. Its origin is the caller's to
/// check: only the server's own pages count.
///
/// # Examples
///
/// ```
/// use paapeos_android::streaming::asked;
///
/// let page = "https://paapeos.homelab.example/games/computers/tower/play?app=1";
/// let asked = asked(&page.parse()?).expect("a page to play");
/// assert_eq!((asked.computer.as_str(), asked.app), ("tower", Some(1)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn asked(address: &Url) -> Option<Asked> {
    let computer = address
        .path()
        .strip_prefix("/games/computers/")?
        .strip_suffix("/play")?;
    if !crate::links::is_id(computer) {
        return None;
    }
    let app = address
        .query_pairs()
        .find(|(name, _)| name == "app")
        .map(|(_, place)| place.parse())
        .transpose()
        .ok()?;
    Some(Asked {
        computer: computer.to_owned(),
        app,
        page: address.clone(),
    })
}

/// How to play what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Play {
    /// Start this program.
    Start {
        /// The program's name.
        program: &'static str,
        /// What starts it.
        intent: Intent,
    },
    /// The computer, by this name, is off or could not be reached.
    Silent(String),
    /// The computer, by this name, answered without what tells the program
    /// which one it is.
    Unknown(String),
    /// Nothing this client can start: the server's page says the rest.
    Page,
}

/// Decides how to play what was `asked`, by what the server says of its
/// computers. Nothing of the page's own reaches the program.
#[must_use]
pub fn play(asked: &Asked, view: &ComputersView) -> Play {
    let Some(computer) = view
        .computers
        .iter()
        .find(|computer| computer.id == asked.computer && computer.program == PROGRAM)
    else {
        return Play::Page;
    };
    let app = match asked.app {
        None => None,
        Some(place) => match computer.apps.get(place) {
            Some(app) => Some(app),
            None => return Play::Page,
        },
    };
    let name = || computer.name.clone();
    let client_id = match &computer.state {
        Section::Ready(state) if state.status == ComputerStatus::Off => {
            return Play::Silent(name());
        }
        Section::Ready(state) => state.client_id.as_ref(),
        Section::Failed(failure)
            if matches!(
                failure.kind,
                FailureKind::Timeout | FailureKind::Unreachable
            ) =>
        {
            return Play::Silent(name());
        }
        Section::Failed(_) | Section::NotConfigured => None,
    };
    let Some(client_id) = client_id else {
        return Play::Unknown(name());
    };
    let mut extras = vec![(COMPUTER, client_id.clone())];
    extras.extend(app.map(|app| (APP, app.clone())));
    Play::Start {
        program: PROGRAM,
        intent: Intent {
            target: Target::Activity {
                package: PACKAGE,
                class: ACTIVITY,
            },
            address: None,
            extras,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::gaming::{ComputerEntry, ComputerState, ComputerStatus};

    const UUID: &str = "00000000-0000-4000-8000-000000000001";

    fn at(rest: &str) -> Option<Asked> {
        asked(
            &format!("https://paapeos.homelab.example{rest}")
                .parse()
                .unwrap(),
        )
    }

    fn view(state: ComputerState, program: &str) -> ComputersView {
        ComputersView {
            computers: vec![ComputerEntry {
                id: "tower".into(),
                name: "Tower".into(),
                address: "192.0.2.40:47989".into(),
                program: program.into(),
                apps: vec!["Desktop".into(), "Steam Big Picture".into()],
                state: Section::Ready(state),
                may_wake: false,
                waking: false,
                may_release: false,
                yours: false,
            }],
        }
    }

    fn free() -> ComputerState {
        ComputerState {
            status: ComputerStatus::Free,
            hostname: Some("tower".into()),
            client_id: Some(UUID.into()),
        }
    }

    #[test]
    fn only_a_page_to_play_asks_to_play() {
        let found = at("/games/computers/tower/play").unwrap();
        assert_eq!((found.computer.as_str(), found.app), ("tower", None));
        assert_eq!(
            at("/games/computers/tower/play?app=1").unwrap().app,
            Some(1)
        );
        for other in [
            "/games/computers/tower",
            "/games/computers//play",
            "/games/computers/a/b/play",
            "/games/computers/a%20b/play",
            "/games/computers/tower/play/x",
            "/games/computers/tower/play?app=x",
            "/games/computers/tower/play?app=-1",
            "/x/games/computers/tower/play",
            "/games",
        ] {
            assert_eq!(at(other), None, "{other}");
        }
    }

    #[test]
    fn the_program_is_told_the_computer_and_the_app_the_server_declares() {
        let target = Target::Activity {
            package: "com.limelight",
            class: "com.limelight.ShortcutTrampoline",
        };
        for (page, extras) in [
            (
                "/games/computers/tower/play?app=1&UUID=other&AppName=other",
                vec![
                    ("UUID", UUID.to_owned()),
                    ("AppName", "Steam Big Picture".to_owned()),
                ],
            ),
            (
                "/games/computers/tower/play",
                vec![("UUID", UUID.to_owned())],
            ),
        ] {
            assert_eq!(
                play(&at(page).unwrap(), &view(free(), "Moonlight")),
                Play::Start {
                    program: "Moonlight",
                    intent: Intent {
                        target,
                        address: None,
                        extras,
                    },
                },
                "{page}"
            );
        }
    }

    #[test]
    fn what_cannot_be_started_is_left_to_the_page_or_said() {
        let tower = at("/games/computers/tower/play?app=0").unwrap();
        assert_eq!(play(&tower, &view(free(), "Another client")), Play::Page);
        for unknown in [
            "/games/computers/tower/play?app=2",
            "/games/computers/other/play?app=0",
        ] {
            assert_eq!(
                play(&at(unknown).unwrap(), &view(free(), "Moonlight")),
                Play::Page
            );
        }
    }

    #[test]
    fn a_computer_that_answered_is_never_said_to_be_silent() {
        use paapeos_core::section::Failure;

        let tower = at("/games/computers/tower/play?app=0").unwrap();
        let nameless = |status| ComputerState {
            status,
            client_id: None,
            ..free()
        };
        let failed = |kind| Section::Failed(Failure::new(kind, "synthetic"));
        let silent = || Play::Silent("Tower".into());
        let unknown = || Play::Unknown("Tower".into());
        for (state, expected) in [
            (Section::Ready(ComputerState::off()), silent()),
            (failed(FailureKind::Timeout), silent()),
            (failed(FailureKind::Unreachable), silent()),
            (Section::Ready(nameless(ComputerStatus::Free)), unknown()),
            (Section::Ready(nameless(ComputerStatus::Busy)), unknown()),
            (failed(FailureKind::Unauthorized), unknown()),
            (failed(FailureKind::NotFound), unknown()),
            (failed(FailureKind::Invalid), unknown()),
            (failed(FailureKind::Unsupported), unknown()),
            (failed(FailureKind::Other), unknown()),
            (Section::NotConfigured, unknown()),
        ] {
            let mut view = view(free(), "Moonlight");
            view.computers[0].state = state.clone();
            assert_eq!(play(&tower, &view), expected, "{state:?}");
        }
        // Busy with an identifier: the program takes over what it streams.
        let busy = ComputerState {
            status: ComputerStatus::Busy,
            ..free()
        };
        assert!(matches!(
            play(&tower, &view(busy, "Moonlight")),
            Play::Start { .. }
        ));
    }
}
