//! One way to say what went wrong, for every client (ADR 60): the kinds of
//! failure, what a person can do about each, the code that names one, and
//! the report a person may send to their own server.
//!
//! The sentences live in the locales, under `failure.<kind>`. Nothing here
//! sends anything: [`Report::cleaned`] only makes sure that what is sent
//! holds no secret, address, path or title.

use crate::apps::Version;
use serde::{Deserialize, Serialize};

/// What went wrong, as a person can understand it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// The server did not answer at all.
    Unreachable,
    /// The answer took longer than it should.
    Slow,
    /// The device is not signed in any more.
    SignIn,
    /// The person may not do this.
    Refused,
    /// What was asked for is not there.
    Missing,
    /// A service behind paapeOS did not answer it.
    Service,
    /// The answer was not one the client understands.
    Unreadable,
    /// paapeOS itself failed.
    Inside,
}

/// Something a person can do about a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Remedy {
    /// Ask again.
    Retry,
    /// Return to where the person was.
    Back,
    /// Sign in again.
    SignIn,
    /// Look at the state of the services.
    Status,
}

/// The application that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    /// The pages and the shell, in a browser.
    Web,
    /// The desktop application.
    Desktop,
    /// The application of a phone.
    Phone,
    /// The application of a television.
    Tv,
    /// The command line and the terminal interface.
    Terminal,
}

impl FailureKind {
    /// Every kind, in the order the reference lists them.
    pub const ALL: [FailureKind; 8] = [
        FailureKind::Unreachable,
        FailureKind::Slow,
        FailureKind::SignIn,
        FailureKind::Refused,
        FailureKind::Missing,
        FailureKind::Service,
        FailureKind::Unreadable,
        FailureKind::Inside,
    ];

    /// The kind of an HTTP status that is not the answer that was expected.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::failure::FailureKind;
    ///
    /// assert_eq!(FailureKind::from_status(502), FailureKind::Service);
    /// assert_eq!(FailureKind::from_status(404), FailureKind::Missing);
    /// ```
    #[must_use]
    pub fn from_status(status: u16) -> FailureKind {
        match status {
            401 => FailureKind::SignIn,
            403 => FailureKind::Refused,
            404 => FailureKind::Missing,
            408 | 504 => FailureKind::Slow,
            502 | 503 => FailureKind::Service,
            500.. => FailureKind::Inside,
            _ => FailureKind::Unreadable,
        }
    }

    /// What a person can do; the first is the one in front.
    #[must_use]
    pub fn remedies(self) -> &'static [Remedy] {
        match self {
            FailureKind::Unreachable | FailureKind::Slow | FailureKind::Inside => {
                &[Remedy::Retry, Remedy::Back]
            }
            FailureKind::SignIn => &[Remedy::SignIn, Remedy::Back],
            FailureKind::Refused | FailureKind::Missing => &[Remedy::Back],
            FailureKind::Service => &[Remedy::Status, Remedy::Retry, Remedy::Back],
            FailureKind::Unreadable => &[Remedy::Back, Remedy::Retry],
        }
    }

    /// Whether it may pass by itself, so a client asks again unasked.
    #[must_use]
    pub fn recovers(self) -> bool {
        matches!(
            self,
            FailureKind::Unreachable | FailureKind::Slow | FailureKind::Service
        )
    }

    /// The three letters of the kind in a [`code()`].
    #[must_use]
    pub fn letters(self) -> &'static str {
        match self {
            FailureKind::Unreachable => "NET",
            FailureKind::Slow => "SLO",
            FailureKind::SignIn => "SIG",
            FailureKind::Refused => "REF",
            FailureKind::Missing => "MIS",
            FailureKind::Service => "SVC",
            FailureKind::Unreadable => "ANS",
            FailureKind::Inside => "APP",
        }
    }

    /// The kind's name in JSON and in the keys of its sentences.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            FailureKind::Unreachable => "unreachable",
            FailureKind::Slow => "slow",
            FailureKind::SignIn => "sign_in",
            FailureKind::Refused => "refused",
            FailureKind::Missing => "missing",
            FailureKind::Service => "service",
            FailureKind::Unreadable => "unreadable",
            FailureKind::Inside => "inside",
        }
    }
}

impl Remedy {
    /// Every remedy.
    pub const ALL: [Remedy; 4] = [Remedy::Retry, Remedy::Back, Remedy::SignIn, Remedy::Status];

    /// The remedy's name in JSON and in the key of its label.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Remedy::Retry => "retry",
            Remedy::Back => "back",
            Remedy::SignIn => "sign_in",
            Remedy::Status => "status",
        }
    }
}

impl Client {
    /// Every client.
    pub const ALL: [Client; 5] = [
        Client::Web,
        Client::Desktop,
        Client::Phone,
        Client::Tv,
        Client::Terminal,
    ];

    /// The letter a [`code()`] begins with. The terminal is `C`, for command
    /// line: `T` is the television.
    #[must_use]
    pub fn letter(self) -> char {
        match self {
            Client::Web => 'W',
            Client::Desktop => 'D',
            Client::Phone => 'P',
            Client::Tv => 'T',
            Client::Terminal => 'C',
        }
    }
}

/// The short name of a failure, the same wherever it is seen: the client's
/// letter, the kind's letters and the HTTP status, `000` when nothing
/// answered.
///
/// # Examples
///
/// ```
/// use paapeos_core::failure::{code, Client, FailureKind};
///
/// assert_eq!(code(Client::Tv, FailureKind::Unreachable, None), "T-NET-000");
/// assert_eq!(code(Client::Web, FailureKind::Service, Some(502)), "W-SVC-502");
/// ```
#[must_use]
pub fn code(client: Client, kind: FailureKind, status: Option<u16>) -> String {
    format!(
        "{}-{}-{:03}",
        client.letter(),
        kind.letters(),
        status.unwrap_or(0)
    )
}

/// Whether `text` is something [`code()`] writes.
fn is_code(text: &str) -> bool {
    let mut parts = text.split('-');
    let (Some(client), Some(kind), Some(status), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    Client::ALL
        .iter()
        .any(|known| client == known.letter().to_string())
        && FailureKind::ALL.iter().any(|known| kind == known.letters())
        && status.len() == 3
        && status.bytes().all(|b| b.is_ascii_digit())
}

/// What a person may send to their own server about a failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// The application that failed.
    pub client: Client,
    /// The application's version, such as `0.14.0`.
    pub version: String,
    /// The system it runs on, such as `Tizen 8.0`.
    pub system: String,
    /// The place of the application that failed: a name the application
    /// gives its own places (`home`, `requests`), never what was in it.
    pub place: String,
    /// The failure's [`code()`].
    pub code: String,
    /// When, in RFC 3339.
    pub at: String,
    /// The places visited before, the oldest first.
    #[serde(default)]
    pub steps: Vec<String>,
    /// What the person wrote, when they did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Where in its source the application ended by itself, when that is
    /// what happened: `paapeos-desktop/src/app.rs:120`. Never what it said
    /// as it ended, which may hold anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
}

/// How many steps a report keeps: the last ones.
pub const STEPS_MAX: usize = 10;
/// How many characters of a note a report keeps.
pub const NOTE_MAX: usize = 500;
/// How many characters of the system's name a report keeps.
const SYSTEM_MAX: usize = 80;
/// How long the name of a place may be.
const PLACE_MAX: usize = 24;
/// How many bytes the place in the source where an application ended may have.
const SITE_MAX: usize = 120;
/// What stands where something was taken out.
const REMOVED: &str = "[removed]";

impl Report {
    /// The report without anything that could tell who sent it or what they
    /// were looking at. Fields with a form of their own (the version, the
    /// place, the code, the time, the steps) are kept only when they have
    /// it; the others go through [`scrub`]. Cleaning twice changes nothing.
    #[must_use]
    pub fn cleaned(self) -> Report {
        let skip = self.steps.len().saturating_sub(STEPS_MAX);
        Report {
            client: self.client,
            version: clean_version(&self.version),
            system: cut(&scrub(&self.system), SYSTEM_MAX),
            place: kept_if(self.place, is_place),
            code: kept_if(self.code, is_code),
            at: kept_if(self.at, is_time),
            steps: self
                .steps
                .into_iter()
                .skip(skip)
                .map(|step| kept_if(step, is_place))
                .collect(),
            note: self
                .note
                .map(|note| cut(&scrub(&note), NOTE_MAX))
                .filter(|note| !note.is_empty()),
            ended: self.ended.map(|site| kept_if(site, is_site)),
        }
    }

    /// What makes two reports the same failure: the code and the place.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}@{}", self.code, self.place)
    }
}

fn kept_if(text: String, valid: fn(&str) -> bool) -> String {
    if valid(&text) {
        text
    } else {
        REMOVED.to_string()
    }
}

/// The first `max` characters, never with half of a mark at the end.
fn cut(text: &str, max: usize) -> String {
    let Some((end, _)) = text.char_indices().nth(max) else {
        return text.to_string();
    };
    let short = &text[..end];
    let end = match short.rfind('[') {
        Some(open) if !short[open..].contains(']') => open,
        _ => short.len(),
    };
    short[..end].trim_end().to_string()
}

/// A place's name: one lowercase word, `_` inside. No digits (an id), no
/// capitals and no spaces (a title).
fn is_place(text: &str) -> bool {
    text.len() <= PLACE_MAX
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// A line of a source file: `app.rs:120`, or with the folders from its
/// crate's own on, `paapeos-desktop/src/app.rs:120`. The folders above it
/// would name the computer it was built on.
fn is_site(text: &str) -> bool {
    let Some((file, line)) = text.rsplit_once(':') else {
        return false;
    };
    let parts: Vec<&str> = file.split('/').collect();
    text.len() <= SITE_MAX
        && (1..=6).contains(&line.len())
        && line.bytes().all(|b| b.is_ascii_digit())
        && file.ends_with(".rs")
        && (parts.len() == 1 || parts.get(1) == Some(&"src"))
        && parts.iter().all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphanumeric())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        })
}

/// The version's three numbers, and its pre-release when it is a usual one.
fn clean_version(text: &str) -> String {
    if text.parse::<Version>().is_err() {
        return REMOVED.to_string();
    }
    let short = text.split('+').next().unwrap_or_default();
    match short.split_once('-') {
        Some((numbers, pre)) => {
            let letters = pre.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
            if matches!(letters, "alpha" | "beta" | "rc" | "dev") && pre.len() <= 10 {
                short.to_string()
            } else {
                numbers.to_string()
            }
        }
        None => short.to_string(),
    }
}

/// `2026-01-31T20:15:00Z`, with a fraction or an offset if there is one.
fn is_time(text: &str) -> bool {
    fn shaped(text: &str, shape: &str) -> bool {
        text.len() == shape.len()
            && text.bytes().zip(shape.bytes()).all(|(b, s)| {
                if s == b'0' {
                    b.is_ascii_digit()
                } else {
                    b == s
                }
            })
    }
    let Some((moment, rest)) = text.split_at_checked(19) else {
        return false;
    };
    let zone = match rest.strip_prefix('.') {
        Some(rest) => {
            let zone = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            if !(1..=9).contains(&(rest.len() - zone.len())) {
                return false;
            }
            zone
        }
        None => rest,
    };
    shaped(moment, "0000-00-00T00:00:00")
        && (zone == "Z" || shaped(zone, "+00:00") || shaped(zone, "-00:00"))
}

/// `text` with `[removed]` in the place of whatever could be an address, a
/// host name, a path, a secret or a quoted title.
///
/// It is conservative: when unsure it removes. What it cannot tell is a
/// title written without quotes, which is why a person sees a report before
/// it is sent.
///
/// # Examples
///
/// ```
/// use paapeos_core::failure::scrub;
///
/// assert_eq!(scrub("no answer from 192.0.2.7 at 10:30"), "no answer from [removed] at 10:30");
/// assert_eq!(scrub("it stopped in “A Film” twice"), "it stopped in [removed] twice");
/// ```
#[must_use]
pub fn scrub(text: &str) -> String {
    without_quoted(text)
        .lines()
        .map(scrub_line)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Takes out what is between quotes, up to the end when they never close.
/// An apostrophe inside a word is not a quote.
fn without_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut before: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let starts = before.is_none_or(|b| !b.is_alphanumeric());
        let closing: &[char] = match c {
            '"' | '“' | '”' | '„' | '«' | '»' | '`' | '＂' | '「' | '『' => {
                &['"', '“', '”', '«', '»', '`', '＂', '」', '』']
            }
            '\'' | '‘' | '’' | '‚' | '‹' if starts => &['\'', '‘', '’', '›'],
            _ => {
                out.push(c);
                before = Some(c);
                rest = after;
                continue;
            }
        };
        let single = matches!(c, '\'' | '‘' | '’' | '‚' | '‹');
        let end = after.char_indices().find_map(|(at, q)| {
            let next = at + q.len_utf8();
            let inside = single && after[next..].starts_with(char::is_alphanumeric);
            (closing.contains(&q) && !inside).then_some(next)
        });
        out.push(' ');
        out.push_str(REMOVED);
        out.push(' ');
        before = Some(' ');
        rest = end.map_or("", |end| &after[end..]);
    }
    out
}

fn scrub_line(line: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut secret_next = false;
    for word in line.split(|c: char| c.is_whitespace() || c.is_control()) {
        if word.is_empty() {
            continue;
        }
        let bare = trimmed(word);
        let to_the_end = is_path(word);
        let remove =
            word == REMOVED || to_the_end || identifies(word) || (secret_next && !bare.is_empty());
        if !remove {
            out.push(word);
        } else if out.last() != Some(&REMOVED) {
            out.push(REMOVED);
        }
        // A path may hold spaces, and nothing says where it ends.
        if to_the_end {
            break;
        }
        // What stands alone after "password" may be only a colon.
        if !bare.is_empty() {
            // "the password is ...": a short word between passes it on.
            secret_next = announces_secret(bare) || (secret_next && bare.chars().count() <= 3);
        }
    }
    out.join(" ")
}

fn trimmed(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// Whether the word after this one is likely a secret.
fn announces_secret(bare: &str) -> bool {
    matches!(
        bare.to_lowercase().as_str(),
        "bearer"
            | "basic"
            | "token"
            | "password"
            | "passwd"
            | "secret"
            | "senha"
            | "segredo"
            | "contraseña"
            | "secreto"
    )
}

/// Whether a path of a file system begins in this word: a backslash, or a
/// slash that does not follow a letter or a digit (`/srv`, `~/films`,
/// `C:/films`, `path=/srv`, `smb://nas`). An address of the web is not one.
fn is_path(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    word.contains('\\')
        || (!lower.contains("http://")
            && !lower.contains("https://")
            && word.char_indices().any(|(at, c)| {
                c == '/' && at + 1 < word.len() && !word[..at].ends_with(char::is_alphanumeric)
            }))
}

/// Whether one word is an address, a host name, a path or a secret.
fn identifies(word: &str) -> bool {
    if word.contains("::") || word.contains(['/', '@', '=', '%']) {
        return true;
    }
    let bare = trimmed(word);
    if bare.contains(':') && !is_clock(bare) {
        return true;
    }
    // Every other dotted word: a host name, a file's name, an IPv4 address.
    if bare.contains(['.', '。', '．']) && !is_number(bare) {
        return true;
    }
    let length = bare.chars().count();
    let digits = bare.chars().filter(|c| c.is_numeric()).count();
    let letters = bare.chars().filter(|c| c.is_alphabetic()).count();
    // A word of a language is long only when it is nothing but letters,
    // with no capital after the first.
    let plain = letters == length && !bare.chars().skip(1).any(char::is_uppercase);
    digits >= 7 || (digits > 0 && letters > 0 && digits + letters >= 8) || {
        length >= if plain { 20 } else { 16 }
    }
}

/// `10:30` or `10:30:05`.
fn is_clock(bare: &str) -> bool {
    let parts: Vec<&str> = bare.split(':').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|part| (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
}

/// A number or a version of up to three parts: `8.0`, `v0.14.0`.
fn is_number(bare: &str) -> bool {
    let parts: Vec<&str> = bare.trim_start_matches(['v', 'V']).split('.').collect();
    parts.len() <= 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::i18n::{I18n, Lang};

    fn report() -> Report {
        Report {
            client: Client::Tv,
            version: "0.14.0".to_string(),
            system: "Tizen 8.0".to_string(),
            place: "requests".to_string(),
            code: "T-NET-000".to_string(),
            at: "2026-01-31T20:15:00Z".to_string(),
            steps: vec!["home".to_string(), "requests".to_string()],
            note: Some("It stopped at 10:30, and I don't know why.".to_string()),
            ended: Some("paapeos-tv/src/web/mod.rs:120".to_string()),
        }
    }

    #[test]
    fn failure_every_status_maps_to_its_kind() {
        for status in 0..=999_u16 {
            let kind = match status {
                401 => FailureKind::SignIn,
                403 => FailureKind::Refused,
                404 => FailureKind::Missing,
                408 | 504 => FailureKind::Slow,
                502 | 503 => FailureKind::Service,
                0..=499 => FailureKind::Unreadable,
                _ => FailureKind::Inside,
            };
            assert_eq!(FailureKind::from_status(status), kind, "{status}");
        }
    }

    #[test]
    fn failure_codes_are_read_the_same_everywhere_and_tell_clients_apart() {
        assert_eq!(
            code(Client::Tv, FailureKind::Unreachable, None),
            "T-NET-000"
        );
        assert_eq!(
            code(Client::Web, FailureKind::Service, Some(502)),
            "W-SVC-502"
        );
        let mut seen = std::collections::HashSet::new();
        for client in Client::ALL {
            for kind in FailureKind::ALL {
                let code = code(client, kind, Some(404));
                assert!(is_code(&code), "{code}");
                assert_eq!(scrub(&code), code);
                assert!(seen.insert(code));
            }
        }
        for not in [
            "",
            "T-NET",
            "X-NET-000",
            "T-FOO-000",
            "T-NET-00",
            "T-NET-000-1",
        ] {
            assert!(!is_code(not), "{not}");
        }
    }

    #[test]
    fn failure_kinds_have_a_remedy_in_front_and_names_equal_to_their_json() {
        for kind in FailureKind::ALL {
            assert!(!kind.remedies().is_empty());
            assert!(kind.remedies().contains(&Remedy::Back));
            if kind.recovers() {
                assert!(kind.remedies().contains(&Remedy::Retry));
            }
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.slug());
        }
        for remedy in Remedy::ALL {
            assert_eq!(serde_json::to_value(remedy).unwrap(), remedy.slug());
        }
        assert_eq!(serde_json::to_value(Client::Tv).unwrap(), "tv");
    }

    #[test]
    fn failure_a_clean_report_stays_as_it_is() {
        assert_eq!(report().cleaned(), report());
        assert_eq!(report().key(), "T-NET-000@requests");
    }

    /// The test the issue asks for: a token, an address, a path and a title
    /// placed in every field are gone, whole.
    #[test]
    fn failure_no_secret_address_path_or_title_survives_in_a_report() {
        let private: &[(&str, &[&str])] = &[
            ("Zk9x7Qw2Lm4Vb8Nc1Rt6", &["Zk9x7Qw2"]),
            ("0123456789abcdef0123456789abcdef", &["0123456789"]),
            ("Authorization: Bearer hunter2", &["hunter2"]),
            ("password : swordfish", &["swordfish"]),
            ("a senha é swordfish", &["swordfish"]),
            ("token=swordfish", &["swordfish"]),
            (
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl",
                &["eyJ", "c2ln"],
            ),
            ("192.0.2.17", &["192", "2.17"]),
            ("(192.0.2.17:8096),", &["192", "8096"]),
            ("2001:db8::7", &["2001", "db8"]),
            ("[2001:db8:0:0:0:0:0:7]:443", &["2001", "db8"]),
            ("::1", &["::1"]),
            ("https://media.example.org/web?id=7", &["media", "example"]),
            ("media.example.org", &["media", "example"]),
            ("nas:8096", &["nas"]),
            ("ana@example.org", &["ana", "example"]),
            ("/srv/films/A Great Film.mkv", &["srv", "Great", "Film"]),
            (r"C:\Users\ana\My Films\Great", &["ana", "Films", "Great"]),
            (r"\\nas\films\Great", &["nas", "films", "Great"]),
            ("~/films/Great", &["films", "Great"]),
            (
                "path=/srv/films/A Great Film.mkv",
                &["srv", "Great", "Film"],
            ),
            ("C:/Users/ana/A Great Film.mkv", &["ana", "Great", "Film"]),
            (
                "smb://nas/films/A Great Film.mkv",
                &["nas", "Great", "Film"],
            ),
            ("\"A Great Film\"", &["Great", "Film"]),
            ("“A Great Film”", &["Great", "Film"]),
            ("«A Great Film»", &["Great", "Film"]),
            ("'Ana's Great Film'", &["Ana", "Great", "Film"]),
            ("‘A Great Film’", &["Great", "Film"]),
            ("\"A Great Film", &["Great", "Film"]),
        ];
        for (secret, traces) in private {
            for text in [
                (*secret).to_string(),
                format!("it said {secret}"),
                format!("it said\n{secret}\nthen"),
            ] {
                let fields: [fn(&mut Report, String); 9] = [
                    |r, t| r.version = t,
                    |r, t| r.system = t,
                    |r, t| r.place = t,
                    |r, t| r.code = t,
                    |r, t| r.at = t,
                    |r, t| r.steps.insert(1, t),
                    |r, t| r.note = Some(t),
                    |r, t| r.ended = Some(t),
                    |r, t| r.ended = Some(format!("{t}:120")),
                ];
                for (n, put) in fields.into_iter().enumerate() {
                    let mut dirty = report();
                    put(&mut dirty, text.clone());
                    let clean = dirty.cleaned();
                    let json = serde_json::to_string(&clean).unwrap();
                    for trace in *traces {
                        assert!(!json.contains(trace), "field {n}, {text:?}: {json}");
                    }
                    // The other fields are untouched.
                    if n != 2 {
                        assert_eq!(clean.place, "requests");
                    }
                    if n != 3 {
                        assert_eq!(clean.code, "T-NET-000");
                    }
                    assert_eq!(clean.steps.first().unwrap(), "home");
                    assert_eq!(clean.steps.last().unwrap(), "requests");
                    assert_eq!(clean.clone().cleaned(), clean, "cleaning twice");
                }
            }
        }
    }

    #[test]
    fn failure_a_title_or_an_id_is_no_place_even_without_quotes() {
        for wrong in [
            "A Great Film",
            "Great",
            "title-4821",
            "sign-in",
            "",
            "a.b",
            "título",
        ] {
            let mut dirty = report();
            dirty.place = wrong.to_string();
            assert_eq!(dirty.cleaned().place, REMOVED, "{wrong}");
        }
    }

    #[test]
    fn failure_only_a_line_of_a_source_file_is_where_an_application_ended() {
        for kept in [
            "app.rs:7",
            "paapeos-desktop/src/app.rs:120",
            "wry-0.58.0/src/webview2/mod.rs:1042",
        ] {
            let mut ended = report();
            ended.ended = Some(kept.to_string());
            assert_eq!(ended.cleaned().ended.as_deref(), Some(kept));
        }
        for wrong in [
            "/home/ana/paapeos/src/app.rs:120",
            "C:/Users/ana/src/app.rs:120",
            r"src\app.rs:120",
            "../src/app.rs:120",
            "films/ana/app.rs:120",
            "app.rs",
            "app.rs:",
            "app.rs:12:it said",
            "A Great Film.rs:1",
            "film.mkv:1",
        ] {
            let mut dirty = report();
            dirty.ended = Some(wrong.to_string());
            assert_eq!(dirty.cleaned().ended.as_deref(), Some(REMOVED), "{wrong}");
        }
    }

    #[test]
    fn failure_ordinary_words_are_kept() {
        for text in [
            "It stopped at 10:30, and I don't know why.",
            "Desafortunadamente no abre en Tizen 8.0 (v0.14.0).",
            "Não abriu depois de 3 tentativas; antes abria!",
            "Windows 11 26300",
        ] {
            assert_eq!(scrub(text), text);
        }
    }

    #[test]
    fn failure_a_report_is_bounded() {
        let mut long = report();
        long.steps = (0..30)
            .map(|n| if n < 20 { "home" } else { "requests" }.to_string())
            .collect();
        long.note = Some(format!("{} \"x\"", "word ".repeat(99)));
        long.version = "0.15.0-rc.1+build.7".to_string();
        let clean = long.cleaned();
        assert_eq!(clean.steps, vec!["requests"; STEPS_MAX]);
        let note = clean.note.unwrap();
        assert!(note.chars().count() <= NOTE_MAX);
        assert!(note.ends_with("word"), "no half of a mark: {note}");
        assert_eq!(clean.version, "0.15.0-rc.1");
        assert_eq!(clean_version("0.15.0-swordfish"), "0.15.0");
    }

    #[test]
    fn failure_every_kind_and_remedy_has_its_words_in_every_language() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            for kind in FailureKind::ALL {
                for part in ["title", "text"] {
                    let key = format!("failure.{}.{part}", kind.slug());
                    assert!(i18n.has(lang, &key), "{lang:?} {key}");
                }
            }
            for remedy in Remedy::ALL {
                let key = format!("failure.do.{}", remedy.slug());
                assert!(i18n.has(lang, &key), "{lang:?} {key}");
            }
        }
    }
}
