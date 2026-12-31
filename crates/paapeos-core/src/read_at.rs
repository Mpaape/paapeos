//! When something was read, and how long a reading stands for now.

use crate::model::time;
use serde::{Deserialize, Serialize};

/// When data was read. A reading older than its own period is never told as
/// of now: whoever shows it says how old it is.
///
/// # Examples
///
/// ```
/// use paapeos_core::read_at::ReadAt;
///
/// let read = ReadAt::new(1_798_761_600, 30);
/// assert_eq!(read.at, "2027-01-01T00:00:00Z");
/// assert_eq!(read.old(1_798_761_630), None);
/// assert_eq!(read.old(1_798_761_720), Some(120));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReadAt {
    /// When it was read, RFC 3339.
    pub at: String,
    /// Its period in seconds: how often it is read while somebody asks.
    pub every_seconds: u64,
}

impl ReadAt {
    /// Read at `at`, in seconds since 1970, and again every `every_seconds`.
    #[must_use]
    pub fn new(at: u64, every_seconds: u64) -> ReadAt {
        ReadAt {
            at: time::rfc3339(at),
            every_seconds,
        }
    }

    /// How old it is at `now`, in seconds, once it is older than its period;
    /// `None` while it stands for now.
    #[must_use]
    pub fn old(&self, now: u64) -> Option<u64> {
        let age = now.saturating_sub(time::unix(&self.at)?);
        (age > self.every_seconds).then_some(age)
    }
}
