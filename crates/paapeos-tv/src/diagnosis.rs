//! What the diagnosis page measures, as values: each check, its state and
//! what it found, and the arithmetic behind them.
//!
//! The page exists to be photographed on a real television, so every result
//! is a short word and a number. The measuring itself needs a browser and
//! lives in the WebAssembly half of the crate; the rules are here, tested as
//! plain Rust.

/// How one check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not started.
    Waiting,
    /// Started, no answer yet.
    Running,
    /// It worked.
    Passed,
    /// It was tried and did not work.
    Failed,
    /// This device has no such interface (a browser on a desk, for one).
    Absent,
    /// Nothing was given to try it with.
    NotAsked,
}

impl State {
    /// The word drawn on screen, in capitals so a photograph reads it.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            State::Waiting => "WAITING",
            State::Running => "RUNNING",
            State::Passed => "OK",
            State::Failed => "FAILED",
            State::Absent => "NOT ON THIS DEVICE",
            State::NotAsked => "NOT ASKED",
        }
    }

    /// The name the style sheet colours it by.
    #[must_use]
    pub fn class(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Running => "running",
            State::Passed => "passed",
            State::Failed => "failed",
            State::Absent => "absent",
            State::NotAsked => "not-asked",
        }
    }
}

/// Which check a result belongs to. The order is the order on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Probe {
    /// The web engine and the screen.
    Engine,
    /// How long the application took to start.
    Load,
    /// Frames per second while focus moves.
    Frames,
    /// Whether the paapeOS server answers.
    Server,
    /// Whether the television's player opens a given address.
    Player,
    /// Whether another application opens by its id.
    Launch,
}

impl Probe {
    /// Every check, in the order of the page.
    pub const ALL: [Probe; 6] = [
        Probe::Engine,
        Probe::Load,
        Probe::Frames,
        Probe::Server,
        Probe::Player,
        Probe::Launch,
    ];

    /// The name drawn on screen.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Probe::Engine => "Engine",
            Probe::Load => "Load time",
            Probe::Frames => "Frames while navigating",
            Probe::Server => "Server",
            Probe::Player => "Player",
            Probe::Launch => "Open another app",
        }
    }
}

/// One check and what it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// Which check.
    pub probe: Probe,
    /// How it stands.
    pub state: State,
    /// The one value worth reading first.
    pub value: String,
    /// More lines, in order.
    pub details: Vec<String>,
}

impl Check {
    /// A check that has not started.
    #[must_use]
    pub fn waiting(probe: Probe) -> Check {
        Check {
            probe,
            state: State::Waiting,
            value: String::new(),
            details: Vec::new(),
        }
    }
}

/// The web engine, read from a `User-Agent`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Engine {
    /// The Chromium version, such as `94.0.4606.31`.
    pub chromium: Option<String>,
    /// The Tizen version, such as `7.0`; `None` on anything else.
    pub tizen: Option<String>,
    /// The Android version, such as `12`; `None` on anything else.
    pub android: Option<String>,
}

impl Engine {
    /// Reads the engine from a `User-Agent`. Nothing is guessed: a part the
    /// text does not carry is `None`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::diagnosis::Engine;
    ///
    /// let engine = Engine::from_user_agent(
    ///     "Mozilla/5.0 (SMART-TV; LINUX; Tizen 7.0) AppleWebKit/537.36 \
    ///      (KHTML, like Gecko) 94.0.4606.31/7.0 TV Safari/537.36",
    /// );
    /// assert_eq!(engine.tizen.as_deref(), Some("7.0"));
    /// assert_eq!(engine.chromium.as_deref(), Some("94.0.4606.31"));
    /// assert_eq!(Engine::from_user_agent("Mozilla/5.0 (Linux; Android 12; TV) AppleWebKit Chrome/120 Safari/537.36").android.as_deref(), Some("12"));
    /// assert_eq!(engine.chromium_major(), Some(94));
    /// ```
    #[must_use]
    pub fn from_user_agent(user_agent: &str) -> Engine {
        Engine {
            chromium: after(user_agent, "Chrome/")
                .or_else(|| after(user_agent, "Chromium/"))
                .or_else(|| bare_version(user_agent)),
            tizen: after(user_agent, "Tizen "),
            android: after(user_agent, "Android "),
        }
    }

    /// The first number of the Chromium version.
    #[must_use]
    pub fn chromium_major(&self) -> Option<u32> {
        self.chromium.as_deref()?.split('.').next()?.parse().ok()
    }
}

/// The version that follows `marker`: digits and dots.
fn after(text: &str, marker: &str) -> Option<String> {
    let rest = &text[text.find(marker)? + marker.len()..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    let version = rest[..end].trim_end_matches('.');
    (!version.is_empty()).then(|| version.to_owned())
}

/// A television's `User-Agent` names the engine without the word `Chrome`:
/// a token of four numbers, a slash and the system's version.
fn bare_version(user_agent: &str) -> Option<String> {
    user_agent.split_whitespace().find_map(|token| {
        let version = token.split('/').next()?;
        let numbers = version.split('.').collect::<Vec<_>>();
        (token.contains('/')
            && numbers.len() == 4
            && numbers
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
        .then(|| version.to_owned())
    })
}

/// A frame longer than this missed at least one refresh of a 60 Hz screen
/// by a clear margin (a refresh is 16.7 ms).
pub const SLOW_FRAME_MS: f64 = 25.0;

/// The frames drawn while focus moved, as the gaps between them.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Frames {
    count: u32,
    total_ms: f64,
    worst_ms: f64,
    slow: u32,
}

impl Frames {
    /// Adds one frame: the time since the one before, in milliseconds. A
    /// gap that is not a positive, finite number is not a frame.
    pub fn add(&mut self, gap_ms: f64) {
        if !(gap_ms.is_finite() && gap_ms > 0.0) {
            return;
        }
        self.count += 1;
        self.total_ms += gap_ms;
        self.worst_ms = self.worst_ms.max(gap_ms);
        if gap_ms > SLOW_FRAME_MS {
            self.slow += 1;
        }
    }

    /// How many frames were measured.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Frames per second over everything measured; `None` before the first.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::diagnosis::Frames;
    ///
    /// let mut frames = Frames::default();
    /// assert_eq!(frames.per_second(), None);
    /// for _ in 0..30 {
    ///     frames.add(20.0);
    /// }
    /// assert_eq!(frames.per_second(), Some(50.0));
    /// ```
    #[must_use]
    pub fn per_second(&self) -> Option<f64> {
        (self.count > 0).then(|| f64::from(self.count) * 1000.0 / self.total_ms)
    }

    /// The longest gap between two frames, in milliseconds.
    #[must_use]
    pub fn worst_ms(&self) -> f64 {
        self.worst_ms
    }

    /// How many frames were longer than [`SLOW_FRAME_MS`].
    #[must_use]
    pub fn slow(&self) -> u32 {
        self.slow
    }

    /// The check as drawn: waiting until focus has moved.
    #[must_use]
    pub fn check(&self) -> Check {
        let Some(per_second) = self.per_second() else {
            return Check {
                probe: Probe::Frames,
                state: State::Waiting,
                value: "move focus with the arrows".to_owned(),
                details: Vec::new(),
            };
        };
        Check {
            probe: Probe::Frames,
            state: State::Passed,
            value: format!("{per_second:.1} fps"),
            details: vec![format!(
                "{} frames, longest {:.0} ms, {} over {SLOW_FRAME_MS:.0} ms",
                self.count, self.worst_ms, self.slow
            )],
        }
    }
}

/// One track the player found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// Its kind, as the player names it: `VIDEO`, `AUDIO` or `TEXT`.
    pub kind: String,
    /// Its number, which selecting it takes.
    pub index: i64,
    /// What the player says about it (language, codec), as it came.
    pub info: String,
}

/// The lines the player check shows for the tracks it found: how many of
/// each kind, then every audio and subtitle track.
///
/// # Examples
///
/// ```
/// use paapeos_tv::diagnosis::{track_lines, Track};
///
/// let track = |kind: &str, index, info: &str| Track {
///     kind: kind.into(),
///     index,
///     info: info.into(),
/// };
/// let lines = track_lines(&[
///     track("VIDEO", 0, "{}"),
///     track("AUDIO", 1, r#"{"language":"por"}"#),
///     track("TEXT", 2, r#"{"track_lang":"eng"}"#),
/// ]);
/// assert_eq!(lines[0], "1 video, 1 audio, 1 subtitle tracks");
/// assert_eq!(lines[1], r#"AUDIO 1 {"language":"por"}"#);
/// ```
#[must_use]
pub fn track_lines(tracks: &[Track]) -> Vec<String> {
    let count = |kind: &str| tracks.iter().filter(|track| track.kind == kind).count();
    let mut lines = vec![format!(
        "{} video, {} audio, {} subtitle tracks",
        count("VIDEO"),
        count("AUDIO"),
        count("TEXT")
    )];
    lines.extend(
        tracks
            .iter()
            .filter(|track| track.kind != "VIDEO")
            .map(|track| {
                let info: String = track.info.split_whitespace().collect::<Vec<_>>().join(" ");
                format!("{} {} {}", track.kind, track.index, shortened(&info, 110))
            }),
    );
    lines
}

/// At most `limit` characters of `text`, with an ellipsis when cut.
#[must_use]
pub fn shortened(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(limit.saturating_sub(1)).collect();
    short.push('\u{2026}');
    short
}

/// A length of time for the screen: whole milliseconds under ten seconds,
/// seconds with one decimal above.
#[must_use]
pub fn duration(ms: f64) -> String {
    if !ms.is_finite() || ms < 0.0 {
        "\u{2014}".to_owned()
    } else if ms < 10_000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_of_a_desktop_browser_and_of_televisions() {
        let desktop = Engine::from_user_agent(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
             HeadlessChrome/141.0.7390.37 Safari/537.36",
        );
        assert_eq!(desktop.chromium.as_deref(), Some("141.0.7390.37"));
        assert_eq!(desktop.chromium_major(), Some(141));
        assert_eq!(desktop.tizen, None);

        let newer = Engine::from_user_agent(
            "Mozilla/5.0 (SMART-TV; LINUX; Tizen 8.0) AppleWebKit/537.36 \
             (KHTML, like Gecko) 108.0.5359.1/8.0 TV Safari/537.36",
        );
        assert_eq!(newer.tizen.as_deref(), Some("8.0"));
        assert_eq!(newer.chromium_major(), Some(108));

        let with_the_word = Engine::from_user_agent(
            "Mozilla/5.0 (SMART-TV; Linux; Tizen 6.0) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/76.0.3809.146 TV Safari/537.36",
        );
        assert_eq!(with_the_word.chromium_major(), Some(76));
        assert_eq!(with_the_word.tizen.as_deref(), Some("6.0"));
    }

    #[test]
    fn nothing_is_guessed_from_a_text_that_says_nothing() {
        for text in ["", "curl/8.5.0", "Mozilla/5.0 Tizen ", "Chrome/"] {
            let engine = Engine::from_user_agent(text);
            assert_eq!(engine, Engine::default(), "{text:?}");
            assert_eq!(engine.chromium_major(), None);
        }
    }

    #[test]
    fn frames_count_only_real_gaps() {
        let mut frames = Frames::default();
        for gap in [f64::NAN, f64::INFINITY, 0.0, -4.0] {
            frames.add(gap);
        }
        assert_eq!(frames.count(), 0);
        assert_eq!(frames.check().state, State::Waiting);

        for gap in [16.0, 16.0, 16.0, 52.0] {
            frames.add(gap);
        }
        assert_eq!(frames.count(), 4);
        assert_eq!(frames.per_second(), Some(40.0));
        assert_eq!(frames.worst_ms(), 52.0);
        assert_eq!(frames.slow(), 1);
        let check = frames.check();
        assert_eq!(check.state, State::Passed);
        assert_eq!(check.value, "40.0 fps");
        assert_eq!(check.details, ["4 frames, longest 52 ms, 1 over 25 ms"]);
    }

    #[test]
    fn tracks_are_counted_and_long_descriptions_cut() {
        assert_eq!(track_lines(&[]), ["0 video, 0 audio, 0 subtitle tracks"]);
        let long = Track {
            kind: "TEXT".into(),
            index: 7,
            info: format!("{{\n  \"note\": \"{}\"\n}}", "x".repeat(300)),
        };
        let lines = track_lines(&[long]);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].starts_with("TEXT 7 { \"note\""));
        assert!(lines[1].ends_with('\u{2026}'));
        assert_eq!(lines[1].chars().count(), "TEXT 7 ".len() + 110);
    }

    #[test]
    fn durations_and_shortening() {
        assert_eq!(duration(0.4), "0 ms");
        assert_eq!(duration(812.6), "813 ms");
        assert_eq!(duration(12_340.0), "12.3 s");
        assert_eq!(duration(f64::NAN), "\u{2014}");
        assert_eq!(duration(-1.0), "\u{2014}");
        assert_eq!(shortened("abc", 3), "abc");
        assert_eq!(shortened("abcd", 3), "ab\u{2026}");
        assert_eq!(shortened("ação", 4), "ação");
    }

    #[test]
    fn every_probe_has_a_name_and_every_state_a_word() {
        for probe in Probe::ALL {
            assert!(!probe.name().is_empty());
            assert_eq!(Check::waiting(probe).state, State::Waiting);
        }
        for state in [
            State::Waiting,
            State::Running,
            State::Passed,
            State::Failed,
            State::Absent,
            State::NotAsked,
        ] {
            assert_eq!(state.word(), state.word().to_uppercase());
            assert!(!state.class().contains(' '));
        }
    }
}
