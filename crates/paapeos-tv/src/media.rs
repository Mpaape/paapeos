//! The television's media catalogue and the control actions it exposes.
#[cfg(any(test, target_arch = "wasm32"))]
use serde::Deserialize;

/// A catalogue location or a selected film.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Listed sources and their libraries.
    Catalog,
    /// One page of a library.
    Library {
        /// Source identifier.
        source: String,
        /// Library identifier.
        library: String,
        /// Display name.
        title: String,
        /// First item of this page.
        offset: u64,
    },
    /// A film to watch: the media server's own application plays it, and
    /// [`Target::Here`] is what happens where there is none.
    Film {
        /// Source identifier.
        source: String,
        /// Library identifier.
        library: String,
        /// Item identifier.
        item: String,
        /// Display name.
        title: String,
        /// Whether it is an episode, which the screens about it say.
        episode: bool,
        /// The point reached, in seconds, of one begun and not finished.
        begun: Option<u64>,
    },
    /// A film played by the player inside paapeOS.
    Here {
        /// Source identifier.
        source: String,
        /// Library identifier.
        library: String,
        /// Item identifier.
        item: String,
        /// Display name.
        title: String,
        /// The point reached, in seconds, of one begun and not finished.
        begun: Option<u64>,
    },
}

/// The control the person chooses while the film is playing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// Pause or resume playback.
    Toggle,
    /// Pause it.
    Pause,
    /// Go on with it.
    Resume,
    /// Go back (negative) or on by so many milliseconds.
    Jump(i32),
    /// Select the audio track by its native index.
    Audio(i32),
    /// Select the subtitle track by its native index.
    Subtitle(i32),
    /// Turn subtitles off.
    NoSubtitles,
    /// Show the sounds and subtitles to choose from.
    Choose,
}

#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct Catalog {
    pub sources: Vec<Source>,
}
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct Source {
    pub id: String,
    pub name: String,
    pub libraries: Vec<Library>,
    pub error: Option<String>,
}
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct Library {
    pub id: String,
    pub title: String,
    pub kind: String,
}
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct Items {
    pub items: Vec<Film>,
    pub next_offset: Option<u64>,
}
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct Film {
    pub year: Option<u64>,
    pub minutes: Option<u64>,
    pub summary: Option<String>,
    pub id: String,
    pub title: String,
}
#[cfg(any(test, target_arch = "wasm32"))]
#[derive(Deserialize)]
pub(crate) struct Ticket {
    pub path: String,
    #[serde(default)]
    pub cookie: String,
    pub expires_in: u64,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl Ticket {
    /// Only the server's own stream route may receive this playback credential.
    pub fn valid(&self, browser: bool) -> bool {
        let opaque = |value: &str| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        self.expires_in > 0
            && self
                .path
                .strip_prefix("/api/v1/media/stream/")
                .is_some_and(opaque)
            && ((browser && self.cookie.is_empty())
                || (!browser
                    && self
                        .cookie
                        .strip_prefix("paapeos_media=")
                        .is_some_and(opaque)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tickets_cannot_send_cookies_elsewhere() {
        let mut ticket = Ticket {
            path: "/api/v1/media/stream/a_12".into(),
            cookie: "paapeos_media=abc-123".into(),
            expires_in: 60,
        };
        assert!(ticket.valid(false));
        assert!(!ticket.valid(true));
        let secret = std::mem::take(&mut ticket.cookie);
        assert!(ticket.valid(true));
        assert!(!ticket.valid(false));
        ticket.cookie = secret;
        for bad in [
            "//example.org/api/v1/media/stream/a",
            "/api/v1/media/stream/../other",
            "/api/v1/media/stream/a?secret=x",
        ] {
            ticket.path = bad.into();
            assert!(!ticket.valid(false));
        }
        ticket.path = "/api/v1/media/stream/a".into();
        ticket.cookie = "paapeos_media=abc; another=x".into();
        assert!(!ticket.valid(false));
    }
}
