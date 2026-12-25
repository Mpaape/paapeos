//! What a reader chose for the interface, kept in cookies so that it works
//! without script: the theme and whether pages refresh by themselves. The
//! language is kept the same way (see `LANG_COOKIE`).

use crate::cookie_value;
use axum::http::HeaderMap;
use paapeos_core::shell::theme::Base;

/// The cookie that keeps the theme.
pub(crate) const THEME_COOKIE: &str = "paapeos_theme";
/// The cookie that turns the automatic refresh off.
pub(crate) const REFRESH_COOKIE: &str = "paapeos_refresh";
/// The client hint a Chromium browser sends when asked to, with the reader's
/// motion preference. A reader who asked for less motion gets no refresh.
pub(crate) const REDUCED_MOTION_HINT: &str = "sec-ch-prefers-reduced-motion";

/// What the reader asked of the pages with a navigation: light, dark, or
/// nothing, which leaves them in the theme of the person or the server. The
/// cookie of nothing says `auto`, as it did before there was a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Theme {
    Auto,
    Light,
    Dark,
}

impl Theme {
    pub(crate) const ALL: [Theme; 3] = [Theme::Auto, Theme::Light, Theme::Dark];

    pub(crate) fn slug(self) -> &'static str {
        match self {
            Theme::Auto => "auto",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub(crate) fn parse(slug: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|theme| theme.slug() == slug)
    }

    /// The text that names it.
    pub(crate) fn text_key(self) -> &'static str {
        match self {
            Theme::Auto => "prefs.theme_default",
            Theme::Light => "theme.light",
            Theme::Dark => "theme.dark",
        }
    }

    /// The base asked for, if one was.
    pub(crate) fn base(self) -> Option<Base> {
        match self {
            Theme::Auto => None,
            Theme::Light => Some(Base::Light),
            Theme::Dark => Some(Base::Dark),
        }
    }

    /// The icon that stands for it.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Theme::Auto => "auto",
            Theme::Light => "sun",
            Theme::Dark => "moon",
        }
    }
}

/// The reader's choices, read from the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Prefs {
    pub(crate) theme: Theme,
    /// The reader turned the automatic refresh off.
    pub(crate) refresh_off: bool,
    /// The browser said the reader prefers less motion.
    pub(crate) reduced_motion: bool,
}

impl Prefs {
    pub(crate) fn from_headers(headers: &HeaderMap) -> Prefs {
        let theme = cookie_value(headers, THEME_COOKIE)
            .and_then(Theme::parse)
            .unwrap_or(Theme::Auto);
        let refresh_off = cookie_value(headers, REFRESH_COOKIE) == Some("off");
        let reduced_motion = headers
            .get(REDUCED_MOTION_HINT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim().trim_matches('"') == "reduce");
        Prefs {
            theme,
            refresh_off,
            reduced_motion,
        }
    }

    /// Seconds between refreshes for this reader; 0 for none.
    pub(crate) fn refresh_seconds(self, configured: u64) -> u64 {
        if self.refresh_off || self.reduced_motion {
            0
        } else {
            configured
        }
    }
}

/// A cookie that keeps a choice for a year.
///
/// It is deliberately not `Secure`: it holds no secret (a language, a theme,
/// whether to refresh), and browsers drop a `Secure` cookie set by a plain
/// `http://` origin other than `localhost`, so the choice would never stick
/// on a server reached over HTTP on the local network. The session cookie,
/// which does hold a secret, stays `Secure`.
pub(crate) fn cookie(name: &str, value: &str) -> String {
    format!("{name}={value}; Path=/; Max-Age=31536000; SameSite=Lax")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn choices_come_from_cookies_and_the_motion_hint() {
        let mut headers = HeaderMap::new();
        assert_eq!(
            Prefs::from_headers(&headers),
            Prefs {
                theme: Theme::Auto,
                refresh_off: false,
                reduced_motion: false
            }
        );
        headers.insert(
            "cookie",
            HeaderValue::from_static("paapeos_theme=dark; paapeos_refresh=off"),
        );
        headers.insert(REDUCED_MOTION_HINT, HeaderValue::from_static("reduce"));
        let prefs = Prefs::from_headers(&headers);
        assert_eq!(prefs.theme, Theme::Dark);
        assert!(prefs.refresh_off && prefs.reduced_motion);
        assert_eq!(prefs.refresh_seconds(30), 0);
    }

    #[test]
    fn less_motion_turns_the_refresh_off() {
        let mut headers = HeaderMap::new();
        headers.insert(REDUCED_MOTION_HINT, HeaderValue::from_static("reduce"));
        assert_eq!(Prefs::from_headers(&headers).refresh_seconds(30), 0);
        headers.insert(
            REDUCED_MOTION_HINT,
            HeaderValue::from_static("no-preference"),
        );
        assert_eq!(Prefs::from_headers(&headers).refresh_seconds(30), 30);
    }

    #[test]
    fn preference_cookies_work_over_plain_http() {
        let cookie = cookie(THEME_COOKIE, "dark");
        assert!(!cookie.contains("Secure"), "{cookie}");
        assert!(cookie.contains("SameSite=Lax") && cookie.contains("Path=/"));
    }
}
