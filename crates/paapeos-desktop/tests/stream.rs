//! Starting the streaming program, with this test executable standing in for
//! it: run again with the arguments, it writes down what it was given.

use paapeos_core::gaming::{ComputerEntry, ComputerState, ComputerStatus, ComputersView};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::Section;
use paapeos_desktop::page::{render, Play, Screen};
use paapeos_desktop::stream::{self, LaunchError, Next, Places, System};

/// Where the stand-in writes its arguments.
const RECORD: &str = "PAAPEOS_TEST_RECORD";

/// The stand-in: the only test whose name holds `stream`, so that the
/// argument `stream` picks it. Without the variable it does nothing.
#[test]
fn stand_in_for_stream() {
    if let Some(file) = std::env::var_os(RECORD) {
        let given: Vec<String> = std::env::args().skip(1).collect();
        std::fs::write(file, given.join("\n")).unwrap();
    }
}

#[test]
fn the_program_gets_each_value_as_one_argument() {
    let file = std::env::temp_dir().join(format!("paapeos-play-{}", std::process::id()));
    let app = "Big Picture \"4K\" & more";
    let ran = stream::command(&std::env::current_exe().unwrap(), "192.0.2.40:47989", app)
        .unwrap()
        .env(RECORD, &file)
        .status()
        .unwrap();
    assert!(ran.success());
    let given = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        given.lines().collect::<Vec<_>>(),
        ["stream", "192.0.2.40:47989", app]
    );
}

#[test]
fn a_value_that_looks_like_an_option_starts_nothing() {
    let program = std::env::current_exe().unwrap();
    let refused = stream::command(&program, "192.0.2.40", "--quit-after");
    assert!(matches!(refused, Err(LaunchError::Refused(_))));
}

#[test]
fn a_missing_program_is_said_in_the_window() {
    let nowhere = Places {
        system: System::Linux,
        path: Vec::new(),
        program_files: Vec::new(),
        applications: Vec::new(),
        flatpak: Vec::new(),
    };
    assert!(matches!(
        stream::launch(&nowhere, "192.0.2.40", "Desktop"),
        Err(LaunchError::Missing)
    ));
    let page = render(
        &Screen::Play {
            computer: "Tower <1>".into(),
            state: Play::Missing {
                program: stream::PROGRAM.into(),
            },
        },
        &I18n::load().unwrap(),
        Lang::En,
    );
    assert!(page.contains("Moonlight was not found on this computer"));
    assert!(page.contains("Tower &lt;1&gt;"));
    assert!(page.contains("data-send=\"play_again\""));
    assert!(page.contains("data-send=\"back\""));
}

#[test]
fn it_starts_only_when_the_server_shows_the_computer_ready() {
    let entry = |status, waking| ComputerEntry {
        id: "tower".into(),
        name: "Tower".into(),
        address: "192.0.2.40:47989".into(),
        program: "Moonlight".into(),
        apps: vec!["Desktop".into(), "Steam Big Picture".into()],
        state: Section::Ready(ComputerState {
            status,
            hostname: None,
            client_id: None,
        }),
        may_wake: true,
        waking,
        may_release: false,
        yours: false,
    };
    let next = |entry, app| {
        let view = ComputersView {
            computers: vec![entry],
        };
        stream::next(&view, "tower", app)
    };
    for status in [ComputerStatus::Free, ComputerStatus::Busy] {
        assert_eq!(
            next(entry(status, false), 1),
            Next::Start {
                computer: "Tower".into(),
                host: "192.0.2.40:47989".into(),
                app: "Steam Big Picture".into(),
            }
        );
    }
    assert!(matches!(
        next(entry(ComputerStatus::Off, true), 0),
        Next::Wait { .. }
    ));
    assert!(matches!(
        next(entry(ComputerStatus::Off, false), 0),
        Next::Off { .. }
    ));
    // What is missing is told apart, for a sentence in the person's language.
    assert_eq!(
        next(entry(ComputerStatus::Free, false), 2),
        Next::NoApp {
            computer: "Tower".into()
        }
    );
    let nothing = ComputersView {
        computers: Vec::new(),
    };
    assert_eq!(stream::next(&nothing, "tower", 0), Next::Unlisted);
    let mut other = entry(ComputerStatus::Free, false);
    other.program = "Parsec".into();
    assert!(matches!(next(other, 0), Next::Other { .. }));
}
