//! Discover titles outside the library and request their acquisition.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Kind of work in a request.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A single film.
    Movie,
    /// A television series.
    Tv,
}

/// A title of a request manager, as its picture is asked for: `movie-603`.
///
/// # Examples
///
/// ```
/// use paapeos_core::media_requests::{Kind, Wanted};
///
/// let wanted = Wanted { kind: Kind::Tv, id: 1399 };
/// assert_eq!("tv-1399".parse(), Ok(wanted));
/// assert_eq!(
///     wanted.address("asks"),
///     "/api/v1/media/requests/asks/picture/tv-1399?kind=poster&width=320"
/// );
/// for other in ["1399", "person-7", "tv-", "tv-0", "tv-+7", "tv-007", "tv-7/../8"] {
///     assert!(other.parse::<Wanted>().is_err(), "{other}");
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Wanted {
    /// Film or series.
    pub kind: Kind,
    /// The request manager's identifier for this kind of work.
    pub id: u64,
}

impl Wanted {
    /// Where paapeOS serves its poster, at the width of a tile. `source` is a
    /// service's identifier, a slug.
    #[must_use]
    pub fn address(self, source: &str) -> String {
        format!("/api/v1/media/requests/{source}/picture/{self}?kind=poster&width=320")
    }
}

impl fmt::Display for Wanted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            Kind::Movie => "movie",
            Kind::Tv => "tv",
        };
        write!(f, "{kind}-{}", self.id)
    }
}

/// The text names no title of a request manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a title is movie-<id> or tv-<id>")]
pub struct NotWanted;

impl FromStr for Wanted {
    type Err = NotWanted;

    fn from_str(text: &str) -> Result<Wanted, NotWanted> {
        let (kind, id) = text.split_once('-').ok_or(NotWanted)?;
        let kind = match kind {
            "movie" => Kind::Movie,
            "tv" => Kind::Tv,
            _ => return Err(NotWanted),
        };
        let id = id.parse().ok().filter(|id| *id > 0).ok_or(NotWanted)?;
        let wanted = Wanted { kind, id };
        // One title has one name, so it is kept and compared once.
        (wanted.to_string() == text)
            .then_some(wanted)
            .ok_or(NotWanted)
    }
}

/// Current availability, checked again at submission.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    /// May be requested.
    Missing,
    /// Already requested, pending or processing.
    Requested,
    /// Only some of the work is available.
    Partial,
    /// Already in the library.
    Available,
}

/// What a request manager answered to a submission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Where the title is now.
    pub state: Availability,
    /// The manager's identifier of the request this submission made, as
    /// [`Tracked::id`] says it. `None` when none was made, because the title
    /// was there or somebody had asked before, or the manager does not say.
    pub request: Option<String>,
}

/// A title as a request manager knows it.
#[derive(Debug, Serialize)]
pub struct Match {
    /// The provider's identifier for this kind of work.
    pub id: u64,
    /// Film or series.
    pub kind: Kind,
    /// Name to show.
    pub title: String,
    /// Release year if known.
    pub year: String,
    /// Short synopsis.
    pub summary: String,
    /// Whether to offer a request.
    pub state: Availability,
    /// Identifier on TMDB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmdb: Option<u64>,
    /// Identifier on TVDB, when the manager knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tvdb: Option<u64>,
    /// What opens it, once some of it is available and a catalogue has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<Open>,
    /// Whether the manager has a poster of it, as its adapter says.
    #[serde(skip)]
    pub poster: bool,
    /// Where paapeOS serves that poster ([`Wanted::address`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// A selection the caller has confirmed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    /// Provider work identifier.
    pub id: u64,
    /// Film or series.
    pub kind: Kind,
    /// Explicit confirmation of the request.
    #[serde(default)]
    pub confirm: bool,
    /// Required specifically when requesting every season of a series.
    #[serde(default)]
    pub all_seasons: bool,
}

/// Search results from a single source.
#[derive(Debug, Serialize)]
pub struct Source {
    /// Service identifier.
    pub id: String,
    /// Configured name.
    pub name: String,
    /// Link for people who prefer using the original service.
    pub url: Option<String>,
    /// Matches in relevance order.
    pub items: Vec<Match>,
    /// A failure limited to this source.
    pub error: Option<String>,
}

/// Search results with the caller's permissions.
#[derive(Debug, Serialize)]
pub struct Search {
    /// Configured request managers.
    pub sources: Vec<Source>,
    /// The caller may submit to these services.
    pub can_request: bool,
}

/// What one catalogue source of the house holds of a search.
#[derive(Debug, Serialize)]
pub struct Held {
    /// Service identifier.
    pub source: String,
    /// Configured name.
    pub name: String,
    /// Films and series, in the source's order.
    pub items: Vec<crate::media_catalog::Title>,
    /// A failure limited to this source.
    pub error: Option<String>,
}

/// One search over what the house has and what can be asked for.
#[derive(Debug, Serialize)]
pub struct Everywhere {
    /// The catalogue sources that search.
    pub house: Vec<Held>,
    /// The request managers, without the titles the house already lists.
    pub ask: Search,
}

/// How far a request has got.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    /// Waiting for approval.
    Asked,
    /// Approved, with nothing more known about it.
    Approved,
    /// Approved and not in any download queue yet.
    Searching,
    /// In a download queue and moving.
    Downloading,
    /// In a download queue with something wrong.
    Stuck,
    /// Part of the work is in the library.
    Partial,
    /// In the library.
    Available,
    /// Refused by whoever approves.
    Declined,
    /// The request manager could not send it on.
    Failed,
}

impl Progress {
    /// The state as one word, as it is written in JSON.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Progress::Asked => "asked",
            Progress::Approved => "approved",
            Progress::Searching => "searching",
            Progress::Downloading => "downloading",
            Progress::Stuck => "stuck",
            Progress::Partial => "partial",
            Progress::Available => "available",
            Progress::Declined => "declined",
            Progress::Failed => "failed",
        }
    }
}

/// What a request manager says of one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracked {
    /// The manager's identifier of the request.
    pub id: String,
    /// Film or series.
    pub kind: Kind,
    /// Name to show.
    pub title: String,
    /// Release year, empty if unknown.
    pub year: String,
    /// Identifier on TMDB.
    pub tmdb: Option<u64>,
    /// Identifier on TVDB.
    pub tvdb: Option<u64>,
    /// Only asked, approved, partial, available, declined or failed: a
    /// request manager does not say more.
    pub state: Progress,
    /// Who asked.
    pub asked_by: Option<String>,
    /// When, in RFC 3339.
    pub asked_at: Option<String>,
    /// Whether the manager has a poster of it.
    pub poster: bool,
}

/// What a media manager's queue says of one title.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetching {
    /// The film's identifier on TMDB.
    pub tmdb: Option<u64>,
    /// The series' identifier on TVDB.
    pub tvdb: Option<u64>,
    /// How much is here, when the size is known.
    pub percent: Option<u8>,
    /// Time left, in seconds.
    pub eta_secs: Option<u64>,
    /// The manager's own sentence when something is wrong.
    pub stuck: Option<String>,
}

/// Why a request is not moving.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The download has no one to fetch from.
    Stalled,
    /// Downloaded, and not taken into the library.
    ImportBlocked,
    /// The download client reports a problem.
    ClientError,
    /// Nothing to download was found.
    NoRelease,
    /// Refused by whoever approves.
    Declined,
    /// A download queue could not be read, so how far it is stays unknown.
    ManagerUnreachable,
}

impl Reason {
    /// The reason as one word, as it is written in JSON.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Reason::Stalled => "stalled",
            Reason::ImportBlocked => "import_blocked",
            Reason::ClientError => "client_error",
            Reason::NoRelease => "no_release",
            Reason::Declined => "declined",
            Reason::ManagerUnreachable => "manager_unreachable",
        }
    }
}

/// The catalogue item that opens a title.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Open {
    /// The catalogue source.
    pub source: String,
    /// The item in it.
    pub item: String,
}

/// One request, followed to where it is now.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Followed {
    /// `<source>/<request id>`.
    pub id: String,
    /// The request manager.
    pub source: String,
    /// Film or series.
    pub kind: Kind,
    /// Name to show.
    pub title: String,
    /// Release year, empty if unknown.
    pub year: String,
    /// Where it is.
    pub state: Progress,
    /// How much of the download is here, when known.
    pub percent: Option<u8>,
    /// Time left of the download, in seconds.
    pub eta_secs: Option<u64>,
    /// Why it is not moving.
    pub reason: Option<Reason>,
    /// The manager's sentence, without addresses or paths.
    pub detail: Option<String>,
    /// Who asked.
    pub asked_by: Option<String>,
    /// When, in RFC 3339.
    pub asked_at: Option<String>,
    /// Identifier on TMDB.
    pub tmdb: Option<u64>,
    /// Identifier on TVDB.
    pub tvdb: Option<u64>,
    /// What opens it, once some of it is available and a catalogue has it.
    pub open: Option<Open>,
    /// Where paapeOS serves its poster ([`Wanted::address`]), when the
    /// manager has one.
    pub picture: Option<String>,
}

/// A source that could not be read.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Unanswered {
    /// Service identifier.
    pub source: String,
    /// What could not be read.
    pub error: String,
}

/// The requests followed, with the caller's permissions.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Following {
    /// The caller may submit requests.
    pub can_request: bool,
    /// The newest requests, newest first.
    pub items: Vec<Followed>,
    /// Sources that did not answer; the others' requests are still listed.
    pub errors: Vec<Unanswered>,
}
