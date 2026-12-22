//! What the remote does while a film plays, and what is said over it.
//!
//! The film has the whole screen. Any key brings the controls, which go away
//! a few seconds after the last one; while they are away, the arrows and the
//! centre key act on the film itself. Nothing here knows a player or a
//! browser: the rules are tested as plain Rust.

use crate::focus::Key;

/// Where the film is drawn: left, top, width and height.
///
/// A television lays a page out on 1920 by 1080 whatever its panel has, and
/// places its player in the same units: this is the whole screen on every
/// model, for a file of any size. The player keeps the shape of the picture
/// inside it.
pub const WHOLE_SCREEN: [i32; 4] = [0, 0, 1920, 1080];

/// How long the controls stay after the last key, in milliseconds.
pub const STAY_MS: f64 = 5_000.0;

/// How far one press goes back, in milliseconds.
pub const BACK_MS: i32 = 10_000;

/// How far one press goes on, in milliseconds.
pub const ON_MS: i32 = 30_000;

/// What a key does while a film plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Moves in the controls or uses one, as on any screen.
    Controls,
    /// Pauses the film, or goes on with it when it is paused.
    Toggle,
    /// Pauses it.
    Pause,
    /// Goes on with it.
    Resume,
    /// Goes back (negative) or on by so many milliseconds.
    Jump(i32),
    /// Only brings the controls.
    Show,
    /// Puts the controls away.
    Hide,
    /// Leaves the film.
    Leave,
    /// Means nothing here.
    Nothing,
}

/// The controls over a film, which come with a key and go by themselves.
///
/// # Examples
///
/// ```
/// use paapeos_tv::focus::Key;
/// use paapeos_tv::player::{Controls, Press, ON_MS, STAY_MS};
///
/// let mut controls = Controls::shown(0.0);
/// // While they show, the arrows move in them.
/// assert_eq!(controls.press(Key::Right, 100.0, false), Press::Controls);
/// // Left alone they go, and the same arrow goes on in the film.
/// let later = 100.0 + STAY_MS;
/// assert!(!controls.visible(later, false));
/// assert_eq!(controls.press(Key::Right, later, false), Press::Jump(ON_MS));
/// assert!(controls.visible(later, false));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Controls {
    until: f64,
}

impl Controls {
    /// The controls as they are when a film starts at `now`: on the screen.
    #[must_use]
    pub fn shown(now: f64) -> Controls {
        Controls {
            until: now + STAY_MS,
        }
    }

    /// Whether they are on the screen. While the film is paused they stay.
    #[must_use]
    pub fn visible(&self, now: f64, paused: bool) -> bool {
        paused || now < self.until
    }

    /// What `key` does at `now`.
    pub fn press(&mut self, key: Key, now: f64, paused: bool) -> Press {
        let visible = self.visible(now, paused);
        let press = match key {
            Key::Other => return Press::Nothing,
            Key::PlayPause => Press::Toggle,
            Key::Play => Press::Resume,
            Key::Pause => Press::Pause,
            Key::Stop => Press::Leave,
            Key::Rewind => Press::Jump(-BACK_MS),
            Key::Forward => Press::Jump(ON_MS),
            // The first return clears the picture, the next one leaves. A
            // paused film keeps its controls, so there one is enough.
            Key::Back if visible && !paused => Press::Hide,
            Key::Back => Press::Leave,
            Key::Up | Key::Down | Key::Left | Key::Right | Key::Enter if visible => Press::Controls,
            Key::Enter => Press::Toggle,
            Key::Left => Press::Jump(-BACK_MS),
            Key::Right => Press::Jump(ON_MS),
            Key::Up | Key::Down => Press::Show,
        };
        self.until = if press == Press::Hide {
            now
        } else {
            now + STAY_MS
        };
        press
    }
}

/// A moment of a film as people read it: `4:07`, `1:52:32`.
///
/// # Examples
///
/// ```
/// assert_eq!(paapeos_tv::player::clock(247_900.0), "4:07");
/// assert_eq!(paapeos_tv::player::clock(6_752_256.0), "1:52:32");
/// ```
#[must_use]
pub fn clock(ms: f64) -> String {
    let seconds = if ms.is_finite() {
        (ms.max(0.0) / 1000.0) as u64
    } else {
        0
    };
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// How much of a film of `length` milliseconds is behind `at`, in percent.
/// Nothing is known of a stream that does not say its length.
#[must_use]
pub fn share(at: f64, length: f64) -> f64 {
    if length.is_finite() && length > 0.0 && at.is_finite() {
        (at / length * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// What a track of sound is called: its language, when the file says it, and
/// its channels; `otherwise` for a track that says neither.
///
/// # Examples
///
/// ```
/// use paapeos_tv::player::sound;
///
/// assert_eq!(sound(Some("English"), Some(6), "Track 2"), "English 5.1");
/// assert_eq!(sound(None, None, "Track 2"), "Track 2");
/// ```
#[must_use]
pub fn sound(language: Option<&str>, channels: Option<u32>, otherwise: &str) -> String {
    let channels = match channels {
        Some(1) => Some("1.0"),
        Some(2) => Some("2.0"),
        Some(6) => Some("5.1"),
        Some(8) => Some("7.1"),
        _ => None,
    };
    match (language, channels) {
        (Some(language), Some(channels)) => format!("{language} {channels}"),
        (Some(language), None) => language.to_owned(),
        (None, Some(channels)) => format!("{otherwise} {channels}"),
        (None, None) => otherwise.to_owned(),
    }
}

/// The words of a subtitle: line breaks as such, and none of the marks a
/// file or the player leaves in them (`<i>`, `{\\an8}`, a closing NUL).
///
/// # Examples
///
/// ```
/// use paapeos_tv::player::words;
///
/// assert_eq!(words("<i>First,\r<br>second</i>\r\0"), "First,\nsecond");
/// ```
#[must_use]
pub fn words(text: &str) -> String {
    let text = text
        .replace("<br/>", "\n")
        .replace("<br>", "\n")
        .replace("\\N", "\n");
    let mut out = String::new();
    let mut inside = None;
    for letter in text.chars() {
        match (inside, letter) {
            (Some(end), _) if letter == end => inside = None,
            (Some(_), _) => {}
            (None, '<') => inside = Some('>'),
            (None, '{') => inside = Some('}'),
            (None, '\r' | '\0') => {}
            (None, _) => out.push(letter),
        }
    }
    out.trim().to_owned()
}

/// How long a subtitle stays, in milliseconds: as long as the player says,
/// or long enough to read it when it does not.
#[must_use]
pub fn reading_ms(said: Option<f64>, words: &str) -> i32 {
    match said {
        Some(ms) if ms.is_finite() && ms >= 1.0 => ms.min(60_000.0) as i32,
        _ => i32::try_from(words.chars().count())
            .unwrap_or(i32::MAX)
            .saturating_mul(70)
            .clamp(1_500, 7_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subtitle_is_clean_and_stays_long_enough_to_read() {
        assert_eq!(
            words("- Oh.\r<br>- Abbiamo una foto!\r\0"),
            "- Oh.\n- Abbiamo una foto!"
        );
        assert_eq!(words("{\\an8}Up <i>here</i>"), "Up here");
        assert_eq!(words("\r\0"), "");
        assert_eq!(reading_ms(Some(2_300.0), "x"), 2_300);
        assert_eq!(reading_ms(Some(0.0), "Oh."), 1_500);
        assert_eq!(reading_ms(None, &"a".repeat(50)), 3_500);
    }

    const ARROWS: [Key; 4] = [Key::Up, Key::Down, Key::Left, Key::Right];

    #[test]
    fn the_film_has_the_whole_screen() {
        // The page is laid out on 1920 by 1080 (app/index.html).
        assert_eq!(WHOLE_SCREEN, [0, 0, 1920, 1080]);
        let page = include_str!("../app/index.html");
        assert!(page.contains("content=\"width=1920\""));
        let style = include_str!("../app/tv.css");
        for part in ["#native-video", "#browser-video:not([hidden])"] {
            let rule = style
                .lines()
                .find(|line| line.contains(part) && line.contains("width: 100vw"))
                .unwrap_or_else(|| panic!("no rule draws {part}"));
            assert!(rule.contains("height: 100vh"), "{rule}");
        }
    }

    #[test]
    fn the_controls_go_by_themselves_and_come_with_any_key() {
        let mut controls = Controls::shown(1_000.0);
        assert!(controls.visible(1_000.0 + STAY_MS - 1.0, false));
        assert!(!controls.visible(1_000.0 + STAY_MS, false));
        for key in ARROWS.into_iter().chain([Key::Enter]) {
            let mut away = Controls::default();
            assert_ne!(away.press(key, 9_000.0, false), Press::Controls, "{key:?}");
            assert!(away.visible(9_001.0, false), "{key:?} brings them");
            assert_eq!(away.press(key, 9_002.0, false), Press::Controls, "{key:?}");
        }
        // A key while they show keeps them.
        assert_eq!(controls.press(Key::Down, 5_000.0, false), Press::Controls);
        assert!(controls.visible(5_000.0 + STAY_MS - 1.0, false));
    }

    #[test]
    fn without_controls_the_arrows_and_the_centre_key_act_on_the_film() {
        let away = |key| Controls::default().press(key, 60_000.0, false);
        assert_eq!(away(Key::Enter), Press::Toggle);
        assert_eq!(away(Key::Left), Press::Jump(-BACK_MS));
        assert_eq!(away(Key::Right), Press::Jump(ON_MS));
        assert_eq!(away(Key::Up), Press::Show);
        assert_eq!(away(Key::Down), Press::Show);
        assert_eq!(away(Key::Other), Press::Nothing);
    }

    #[test]
    fn return_clears_the_picture_and_then_leaves() {
        let mut controls = Controls::shown(0.0);
        assert_eq!(controls.press(Key::Back, 10.0, false), Press::Hide);
        assert!(!controls.visible(10.0, false));
        assert_eq!(controls.press(Key::Back, 20.0, false), Press::Leave);
        // Paused, the controls stay, so return leaves at once.
        let mut paused = Controls::default();
        assert!(paused.visible(90_000.0, true));
        assert_eq!(paused.press(Key::Back, 90_000.0, true), Press::Leave);
    }

    #[test]
    fn the_keys_of_a_player_work_with_and_without_the_controls() {
        for controls in [Controls::default(), Controls::shown(50_000.0)] {
            let press = |key| {
                let mut controls = controls;
                controls.press(key, 50_001.0, false)
            };
            assert_eq!(press(Key::PlayPause), Press::Toggle);
            assert_eq!(press(Key::Play), Press::Resume);
            assert_eq!(press(Key::Pause), Press::Pause);
            assert_eq!(press(Key::Stop), Press::Leave);
            assert_eq!(press(Key::Rewind), Press::Jump(-BACK_MS));
            assert_eq!(press(Key::Forward), Press::Jump(ON_MS));
        }
    }

    #[test]
    fn times_shares_and_tracks_in_words() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(-5.0), "0:00");
        assert_eq!(clock(f64::NAN), "0:00");
        assert_eq!(clock(59_999.0), "0:59");
        assert_eq!(clock(3_600_000.0), "1:00:00");
        assert_eq!(share(50.0, 200.0), 25.0);
        assert_eq!(share(300.0, 200.0), 100.0);
        assert_eq!(share(10.0, 0.0), 0.0);
        assert_eq!(share(10.0, f64::INFINITY), 0.0);
        assert_eq!(
            sound(Some("Português"), Some(2), "Faixa 1"),
            "Português 2.0"
        );
        assert_eq!(sound(Some("Português"), None, "Faixa 1"), "Português");
        assert_eq!(sound(None, Some(6), "Faixa 1"), "Faixa 1 5.1");
        assert_eq!(sound(None, Some(3), "Faixa 1"), "Faixa 1");
    }
}
