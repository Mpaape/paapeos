//! Discover titles outside the library and request their acquisition.

use serde::{Deserialize, Serialize};

/// Kind of work in a request.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A single film.
    Movie,
    /// A television series.
    Tv,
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
