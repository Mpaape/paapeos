//! What the application is told from outside: where the paapeOS server is,
//! and what the diagnosis page tries.
//!
//! Nothing of a household is compiled in. The values are written into the
//! page when the package is made (`<meta>` elements), and a value in the
//! page's address (`?server=...`) wins, for trying it in a browser.

/// The values the application starts with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings {
    /// The paapeOS server, as `scheme://host[:port]` with no slash at the
    /// end; `None` when none was given.
    pub server: Option<String>,
    /// Whether that address was written on this television, which may then
    /// change it: the page keeps it in its own storage.
    pub chosen_here: bool,
    /// Why the server's address that was given cannot be used.
    pub server_error: Option<String>,
    /// A media address the diagnosis page asks the player to open.
    pub probe_media: Option<String>,
    /// The id of another application the diagnosis page tries to open.
    pub probe_app: Option<String>,
    /// The id of the application this television plays a gaming
    /// computer's stream with.
    pub stream_app: Option<String>,
    /// The language the package was made to speak, as a tag; the
    /// television's own when none was given ([`crate::words::choose`]).
    pub lang: Option<String>,
    /// What this television is called, such as the room it is in.
    pub name: Option<String>,
    /// Whether the application opens on the diagnosis page (`start` is
    /// `diagnosis`), with the home screen behind it. Nothing else opens it.
    pub start_at_diagnosis: bool,
    /// The device credential collected at sign-in, kept by the page in
    /// its own storage (never in a package or an address); sent as a
    /// bearer token. `None` until a person approves this television.
    pub credential: Option<String>,
}

impl Settings {
    /// Reads the settings. `meta` answers the content of a `<meta>` element
    /// by its name; `query` is the part of the page's address after `?`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::settings::Settings;
    ///
    /// let meta = |name: &str| (name == "paapeos-server").then(|| "https://paapeos.example.org/".to_owned());
    /// let settings = Settings::read(meta, "app=org.example.player&x=1");
    /// assert_eq!(settings.server.as_deref(), Some("https://paapeos.example.org"));
    /// assert_eq!(settings.probe_app.as_deref(), Some("org.example.player"));
    /// assert_eq!(settings.probe_media, None);
    /// ```
    #[must_use]
    pub fn read(meta: impl Fn(&str) -> Option<String>, query: &str) -> Settings {
        let value = |name: &str| {
            query_value(query, name)
                .or_else(|| meta(&format!("paapeos-{name}")))
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let mut settings = Settings {
            probe_media: value("probe-media"),
            probe_app: value("probe-app"),
            stream_app: value("stream-app"),
            lang: value("lang"),
            name: value("name"),
            start_at_diagnosis: value("start").as_deref() == Some("diagnosis"),
            ..Settings::default()
        };
        // Short names in an address typed by hand.
        if settings.probe_media.is_none() {
            settings.probe_media = query_value(query, "media").filter(|v| !v.is_empty());
        }
        if settings.probe_app.is_none() {
            settings.probe_app = query_value(query, "app").filter(|v| !v.is_empty());
        }
        match value("server").map(|given| server(&given)) {
            Some(Ok(address)) => settings.server = Some(address),
            Some(Err(why)) => settings.server_error = Some(why),
            None => {}
        }
        settings
    }
}

/// A server's address, checked: `http` or `https`, a host, nothing after it.
pub(crate) fn server(given: &str) -> Result<String, String> {
    let address = given.trim_end_matches('/');
    let host = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .ok_or_else(|| format!("\"{given}\" does not start with https:// or http://"))?;
    if host.is_empty() || host.contains(['/', '?', '#', ' ', '@']) {
        return Err(format!(
            "\"{given}\" is not a server's address (scheme, host and port only)"
        ));
    }
    Ok(address.to_owned())
}

/// The value of `name` in a query string, percent-decoded.
fn query_value(query: &str, name: &str) -> Option<String> {
    query
        .trim_start_matches('?')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| decoded(value))
}

/// Percent-decoding, with `+` as a space; a broken escape stays as it is.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| char::from(*b).to_digit(16));
        match bytes[at] {
            b'%' => {
                if let (Some(high), Some(low)) = (hex(at + 1), hex(at + 2)) {
                    // Two hexadecimal digits are below 256.
                    out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                    at += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn with_nothing_given_nothing_is_set() {
        assert_eq!(Settings::read(none, ""), Settings::default());
        // A placeholder the packer did not fill is an empty value.
        let empty = |_: &str| Some("  ".to_owned());
        assert_eq!(Settings::read(empty, "?"), Settings::default());
    }

    #[test]
    fn the_address_of_the_page_wins_over_the_package() {
        let meta = |name: &str| match name {
            "paapeos-server" => Some("https://paapeos.example.org".to_owned()),
            "paapeos-probe-media" => Some("https://media.example.org/film.mkv".to_owned()),
            _ => None,
        };
        let settings = Settings::read(
            meta,
            "?server=http%3A%2F%2F192.0.2.10%3A8080%2F&app=org.example.player",
        );
        assert_eq!(settings.server.as_deref(), Some("http://192.0.2.10:8080"));
        assert_eq!(
            settings.probe_media.as_deref(),
            Some("https://media.example.org/film.mkv")
        );
        assert_eq!(settings.probe_app.as_deref(), Some("org.example.player"));
        assert_eq!(settings.stream_app, None);
        assert_eq!(
            Settings::read(none, "stream-app=org.example.stream")
                .stream_app
                .as_deref(),
            Some("org.example.stream")
        );
        assert!(!settings.start_at_diagnosis);
        assert_eq!(settings.lang, None);
        assert_eq!(
            Settings::read(none, "lang=pt-BR").lang.as_deref(),
            Some("pt-BR")
        );
        assert!(Settings::read(none, "start=diagnosis").start_at_diagnosis);
        assert!(!Settings::read(none, "start=elsewhere").start_at_diagnosis);
    }

    #[test]
    fn an_address_that_is_not_a_server_is_refused_with_the_reason() {
        for bad in [
            "paapeos.example.org",
            "ftp://example.org",
            "https://",
            "https://example.org/path",
            "https://user@example.org",
            "https://example.org?x",
        ] {
            let settings = Settings::read(|_| Some(bad.to_owned()), "");
            assert_eq!(settings.server, None, "{bad}");
            assert!(settings.server_error.is_some_and(|why| why.contains(bad)));
        }
    }

    #[test]
    fn decoding_keeps_what_it_cannot_read() {
        assert_eq!(decoded("a+b%20c"), "a b c");
        assert_eq!(decoded("100%"), "100%");
        assert_eq!(decoded("%zz%4"), "%zz%4");
        assert_eq!(decoded("a%C3%A7%C3%A3o"), "ação");
    }
}
