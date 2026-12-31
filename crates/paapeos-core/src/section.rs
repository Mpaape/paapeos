//! [`Section`]: the three states of every piece of data paapeOS shows.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The state of one piece of data on a screen.
///
/// paapeOS never invents data: a section is either not configured, ready
/// with what the provider returned, or failed with the provider's error.
/// There is no fourth state and no default value, so a client cannot show a
/// number that no provider supplied.
///
/// In JSON a section is `{"state": "ready", "data": ...}`,
/// `{"state": "not_configured"}` or
/// `{"state": "failed", "data": "reason", "kind": "timeout"}`. `data` of a
/// failed section is the sentence for people; `kind` is a [`FailureKind`], so
/// a client can react to it (retry, ask for a token) without parsing text. A
/// failed section without `kind`, as servers before 0.9 sent it, reads as
/// [`FailureKind::Other`].
///
/// # Examples
///
/// ```
/// use paapeos_core::section::{Failure, FailureKind};
/// use paapeos_core::Section;
///
/// let disks: Section<Vec<u64>> = Section::Ready(vec![512, 1024]);
/// assert_eq!(disks.ready().map(Vec::len), Some(2));
/// assert!(disks.is_configured());
///
/// let failed: Section<Vec<u64>> =
///     Section::Failed(Failure::new(FailureKind::Unreachable, "prometheus: HTTP 502"));
/// assert_eq!(failed.error(), Some("prometheus: HTTP 502"));
/// assert_eq!(failed.failure().map(|f| f.kind), Some(FailureKind::Unreachable));
/// assert!(failed.ready().is_none());
///
/// assert!(!Section::<u8>::NotConfigured.is_configured());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub enum Section<T> {
    /// No provider was configured for this data.
    NotConfigured,
    /// What the provider returned.
    Ready(T),
    /// The provider's error: its kind and a sentence for people.
    Failed(Failure),
}

/// Not configured, whatever `T` is.
impl<T> Default for Section<T> {
    fn default() -> Section<T> {
        Section::NotConfigured
    }
}

/// Why a section failed: what kind of failure, and the provider's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Failure {
    /// What kind of failure it is.
    pub kind: FailureKind,
    /// The provider's error, as a sentence for people.
    pub message: String,
    /// Since when the source has not answered, RFC 3339, when the history
    /// kept says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The machine or store whose failure explains this one, when it is not
    /// itself the cause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
}

impl Failure {
    /// A failure of `kind` with `message`.
    #[must_use]
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Failure {
        Failure {
            kind,
            message: message.into(),
            since: None,
            cause: None,
        }
    }

    /// The failure with `since`, RFC 3339, when it began.
    #[must_use]
    pub fn since(mut self, since: impl Into<String>) -> Failure {
        self.since = Some(since.into());
        self
    }

    /// The failure with `cause`, the machine or store that explains it.
    #[must_use]
    pub fn caused_by(mut self, cause: impl Into<String>) -> Failure {
        self.cause = Some(cause.into());
        self
    }

    /// The source named before the colon of the message, such as
    /// `prometheus` in `prometheus: connection failed`.
    #[must_use]
    pub fn source(&self) -> Option<&str> {
        let (source, _) = self.message.split_once(": ")?;
        let source = source.trim();
        (!source.is_empty() && source.len() <= 40 && !source.contains(['/', '\\']))
            .then_some(source)
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// A failure of no particular kind ([`FailureKind::Other`]).
impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure::new(FailureKind::Other, message)
    }
}

/// A failure of no particular kind ([`FailureKind::Other`]).
impl From<&str> for Failure {
    fn from(message: &str) -> Failure {
        Failure::new(FailureKind::Other, message)
    }
}

impl From<&crate::ports::ProviderError> for Failure {
    fn from(error: &crate::ports::ProviderError) -> Failure {
        use crate::ports::ProviderError;
        let kind = match error {
            ProviderError::Timeout(_) => FailureKind::Timeout,
            ProviderError::Unauthorized(_) => FailureKind::Unauthorized,
            ProviderError::NotFound(_) => FailureKind::NotFound,
            ProviderError::Unreachable(_) => FailureKind::Unreachable,
            ProviderError::Invalid(_) => FailureKind::Invalid,
            ProviderError::Unsupported(_) => FailureKind::Unsupported,
        };
        Failure::new(kind, error.to_string())
    }
}

/// The kind of a [`Failure`]: the variants of
/// [`ProviderError`](crate::ports::ProviderError), in the same `snake_case`
/// words as [`ProviderError::kind`](crate::ports::ProviderError::kind).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FailureKind {
    /// The provider did not answer within the time limit.
    Timeout,
    /// The provider refused the credentials paapeOS sent, or sent none.
    Unauthorized,
    /// The provider does not have what was asked for.
    NotFound,
    /// The provider could not be reached, or failed to answer.
    Unreachable,
    /// The provider answered with something paapeOS cannot read, or paapeOS
    /// is configured in a way that cannot work.
    Invalid,
    /// The provider does not offer this operation.
    Unsupported,
    /// No particular kind, a server that did not say, or a kind this build
    /// does not know.
    #[default]
    #[serde(other)]
    Other,
}

impl FailureKind {
    /// Whether asking again later may succeed without any change.
    #[must_use]
    pub fn is_transient(self) -> bool {
        matches!(self, FailureKind::Timeout | FailureKind::Unreachable)
    }
}

/// How a section is written: `state` next to its content.
#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum WireOut<'a, T> {
    NotConfigured,
    Ready { data: &'a T },
    Failed { data: &'a str, kind: FailureKind },
}

/// How a section is read; `kind` may be missing.
#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum WireIn<T> {
    NotConfigured,
    Ready {
        data: T,
    },
    Failed {
        data: String,
        #[serde(default)]
        kind: FailureKind,
    },
}

impl<T: Serialize> Serialize for Section<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Section::NotConfigured => WireOut::<T>::NotConfigured,
            Section::Ready(data) => WireOut::Ready { data },
            Section::Failed(failure) => WireOut::Failed {
                data: &failure.message,
                kind: failure.kind,
            },
        }
        .serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Section<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match WireIn::deserialize(deserializer)? {
            WireIn::NotConfigured => Section::NotConfigured,
            WireIn::Ready { data } => Section::Ready(data),
            WireIn::Failed { data, kind } => Section::Failed(Failure::new(kind, data)),
        })
    }
}

impl<T> Section<T> {
    /// The data, when the section is ready.
    #[must_use]
    pub fn ready(&self) -> Option<&T> {
        match self {
            Section::Ready(value) => Some(value),
            _ => None,
        }
    }

    /// The error's sentence, when the section failed.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.failure().map(|failure| failure.message.as_str())
    }

    /// The failure, with its kind, when the section failed.
    #[must_use]
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Section::Failed(failure) => Some(failure),
            _ => None,
        }
    }

    /// Whether a provider was configured for it, whatever it returned.
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !matches!(self, Section::NotConfigured)
    }
}

/// How one source answered for one part of a module, when several
/// services feed the same part (ADR 24): `Ready` with how many items it
/// gave, or `Failed` with its own error, while the others still show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceOutcome {
    /// The `[[services]]` id of the source.
    pub source: String,
    /// The part of the module, such as `workloads` or `alerts`.
    pub part: String,
    /// What it gave: how many items, or why it failed.
    pub section: Section<usize>,
}

/// What can be put together from several sources.
pub trait Joinable {
    /// How many items it holds.
    fn count(&self) -> usize;
    /// Adds another source's items to these.
    fn absorb(&mut self, other: Self);
}

impl<T> Joinable for Vec<T> {
    fn count(&self) -> usize {
        self.len()
    }

    fn absorb(&mut self, other: Self) {
        self.extend(other);
    }
}

/// Joins what several sources gave for one `part` into one section, and
/// says how each answered.
///
/// The section is ready with every ready source's items, in source order,
/// when at least one source is ready; failed when every configured source
/// failed (with the first failure, named by its source when there are
/// several); not configured when no source is. A source that is not
/// configured for this part (its adapter does not provide it) is left out.
///
/// # Examples
///
/// ```
/// use paapeos_core::section::{join, Failure};
/// use paapeos_core::Section;
///
/// let (joined, outcomes) = join("alerts", vec![
///     ("a".to_string(), Section::Ready(vec![1, 2])),
///     ("b".to_string(), Section::Failed(Failure::from("b: HTTP 500"))),
/// ]);
/// assert_eq!(joined, Section::Ready(vec![1, 2]));
/// assert_eq!(outcomes[0].section, Section::Ready(2));
/// assert_eq!(outcomes[1].section.error(), Some("b: HTTP 500"));
///
/// let (none, outcomes) = join::<Vec<u8>>("alerts", Vec::new());
/// assert_eq!(none, Section::NotConfigured);
/// assert!(outcomes.is_empty());
/// ```
pub fn join<T: Joinable>(
    part: &str,
    results: Vec<(String, Section<T>)>,
) -> (Section<T>, Vec<SourceOutcome>) {
    let configured = results
        .iter()
        .filter(|(_, section)| section.is_configured())
        .count();
    let mut joined: Option<T> = None;
    let mut first_failure: Option<Failure> = None;
    let mut outcomes = Vec::new();
    for (source, section) in results {
        let outcome = match section {
            Section::NotConfigured => continue,
            Section::Ready(items) => {
                let count = items.count();
                match &mut joined {
                    Some(all) => all.absorb(items),
                    None => joined = Some(items),
                }
                Section::Ready(count)
            }
            Section::Failed(failure) => {
                if first_failure.is_none() {
                    let mut named = failure.clone();
                    if configured > 1 {
                        named.message = format!("{source}: {}", failure.message);
                    }
                    first_failure = Some(named);
                }
                Section::Failed(failure)
            }
        };
        outcomes.push(SourceOutcome {
            source,
            part: part.to_string(),
            section: outcome,
        });
    }
    let section = match (joined, first_failure) {
        (Some(all), _) => Section::Ready(all),
        (None, Some(failure)) => Section::Failed(failure),
        (None, None) => Section::NotConfigured,
    };
    (section, outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_survives_a_json_round_trip() {
        for section in [
            Section::NotConfigured,
            Section::Ready(vec![1_u64, 2]),
            Section::Failed(Failure::new(FailureKind::Unreachable, "gatus: HTTP 500")),
            Section::Failed("odd".into()),
        ] {
            let json = serde_json::to_string(&section).unwrap();
            let back: Section<Vec<u64>> = serde_json::from_str(&json).unwrap();
            assert_eq!(back, section);
        }
        let json = serde_json::to_value(Section::Ready(1_u64)).unwrap();
        assert_eq!(json, serde_json::json!({"state": "ready", "data": 1}));
    }

    #[test]
    fn a_failure_carries_its_kind_and_reads_without_one() {
        let failed: Section<u8> =
            Section::Failed(Failure::new(FailureKind::Unauthorized, "plex: HTTP 401"));
        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            serde_json::json!({"state": "failed", "data": "plex: HTTP 401", "kind": "unauthorized"})
        );
        // As servers before 0.9 wrote it, and with a kind from a newer server.
        for json in [
            serde_json::json!({"state": "failed", "data": "x"}),
            serde_json::json!({"state": "failed", "data": "x", "kind": "quota"}),
        ] {
            let back: Section<u8> = serde_json::from_value(json).unwrap();
            assert_eq!(back.failure().map(|f| f.kind), Some(FailureKind::Other));
            assert_eq!(back.error(), Some("x"));
        }
        let timeout = crate::ports::ProviderError::Timeout("gatus: timed out".into());
        let failure = Failure::from(&timeout);
        assert_eq!(failure.kind, FailureKind::Timeout);
        assert!(failure.kind.is_transient());
        assert_eq!(
            serde_json::to_value(failure.kind).unwrap(),
            serde_json::Value::String(timeout.kind().to_string())
        );
    }
}
