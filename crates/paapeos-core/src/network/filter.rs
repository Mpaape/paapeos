//! DNS filtering: a resolver that blocks names (ad blocking), with its local
//! records and its allow and block lists.

use crate::ports::{ProviderError, ProviderResult};
use crate::Section;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::Duration;

/// Whether a filter is blocking now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Protection {
    /// Blocking.
    On,
    /// Not blocking for a while; it comes back by itself.
    Paused,
    /// Not blocking until someone turns it on.
    Off,
    /// The product says it cannot block (a failed list load), or a state
    /// this build does not know.
    #[serde(other)]
    Unknown,
}

/// How a filter is doing, in numbers anyone may see: no names, no clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterStatus {
    /// Whether it blocks now.
    pub protection: Protection,
    /// Seconds until a pause ends, when it is paused and the product says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumes_in_seconds: Option<u64>,
    /// Queries answered over the product's own period (usually a day).
    pub queries: u64,
    /// Of those, how many were blocked.
    pub blocked: u64,
}

impl FilterStatus {
    /// The share of queries that were blocked, from 0 to 100; 0 with no
    /// queries.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::network::{FilterStatus, Protection};
    ///
    /// let status = FilterStatus { protection: Protection::On, resumes_in_seconds: None, queries: 200, blocked: 50 };
    /// assert_eq!(status.blocked_percent(), 25.0);
    /// ```
    #[must_use]
    pub fn blocked_percent(&self) -> f64 {
        if self.queries == 0 {
            return 0.0;
        }
        #[allow(clippy::cast_precision_loss)]
        let share = self.blocked.min(self.queries) as f64 / self.queries as f64;
        share * 100.0
    }
}

/// A name and how many times it was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameCount {
    /// The name.
    pub name: String,
    /// How many queries.
    pub count: u64,
}

/// A name the filter answers itself, with an address of the lab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalRecord {
    /// The name, such as `nas.home.example.org`.
    pub name: String,
    /// The address it answers, IPv4 or IPv6.
    pub answer: String,
}

impl LocalRecord {
    /// The record with its name made normal, or why it cannot be one.
    ///
    /// # Errors
    ///
    /// A sentence when the name is not a plain DNS name or the answer is
    /// not an IP address.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::network::LocalRecord;
    ///
    /// let record = LocalRecord { name: "NAS.example.org".into(), answer: "192.0.2.10".into() };
    /// assert_eq!(record.checked().unwrap().name, "nas.example.org");
    /// let bad = LocalRecord { name: "nas".into(), answer: "elsewhere".into() };
    /// assert!(bad.checked().is_err());
    /// ```
    pub fn checked(&self) -> Result<LocalRecord, String> {
        let name = super::address::normal_name(&self.name);
        if !super::address::valid_name(&name) {
            return Err(format!(
                "\"{}\" is not a plain DNS name",
                self.name.escape_default()
            ));
        }
        let answer = self.answer.trim();
        let Ok(address) = answer.parse::<IpAddr>() else {
            return Err(format!(
                "the answer \"{}\" is not an IP address",
                self.answer.escape_default()
            ));
        };
        Ok(LocalRecord {
            name,
            answer: address.to_string(),
        })
    }
}

/// Which list a name is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ListKind {
    /// Never blocked, whatever the block lists say.
    Allow,
    /// Always blocked.
    Block,
    /// A list this build does not know, read from a newer server. Refused
    /// as an action.
    #[serde(other)]
    Unknown,
}

impl ListKind {
    /// `allow` or `block`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ListKind::Allow => "allow",
            ListKind::Block => "block",
            ListKind::Unknown => "unknown",
        }
    }
}

/// A name the owner put on a list by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameRule {
    /// The name.
    pub name: String,
    /// The list.
    pub list: ListKind,
}

/// An address a DHCP server lent a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    /// The address lent.
    pub address: String,
    /// The device's hardware address, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<String>,
    /// The name the device gave, when it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// When the lease ends (Unix seconds); `None` for a fixed lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
}

/// One query of a filter's log: what a device asked for. Read only through
/// the opt-in query route, never by the context for agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryEntry {
    /// When (Unix seconds), when the product says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    /// The device that asked: its address or name.
    pub client: String,
    /// The name asked for.
    pub name: String,
    /// Whether it was blocked.
    pub blocked: bool,
}

/// A DNS filter: a resolver that blocks names for the whole lab. An
/// **outbound** port; adapters translate each product's API.
///
/// Reads are cheap and safe for every viewer. Writes are only ever called
/// by the use case, for an operator who confirmed, after the request was
/// audited. A write that the product does not offer answers
/// [`ProviderError::Unsupported`].
#[async_trait]
pub trait DnsFilter: Send + Sync {
    /// Whether it blocks now, and its counts.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product cannot be asked.
    async fn status(&self) -> ProviderResult<FilterStatus>;

    /// The names blocked most often, at most `count`.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product cannot be asked.
    async fn top_blocked(&self, count: usize) -> ProviderResult<Vec<NameCount>>;

    /// The names it answers itself.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product cannot be asked.
    async fn records(&self) -> ProviderResult<Vec<LocalRecord>>;

    /// The names the owner allowed or blocked by hand.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product cannot be asked.
    async fn rules(&self) -> ProviderResult<Vec<NameRule>>;

    /// Stops blocking for `duration`; it comes back by itself.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product refused or cannot be asked.
    async fn pause(&self, duration: Duration) -> ProviderResult<()>;

    /// Blocks again now.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product refused or cannot be asked.
    async fn resume(&self) -> ProviderResult<()>;

    /// Answers `record.name` with `record.answer` from now on. The record
    /// was checked with [`LocalRecord::checked`].
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product refused or cannot be asked.
    async fn add_record(&self, record: &LocalRecord) -> ProviderResult<()>;

    /// Stops answering `record`.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when there is no such record.
    async fn remove_record(&self, record: &LocalRecord) -> ProviderResult<()>;

    /// Puts `name` on `list`, or takes it off every list with `None`. The
    /// name was checked with [`super::address::valid_name`].
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the product refused or cannot be asked.
    async fn set_rule(&self, name: &str, list: Option<ListKind>) -> ProviderResult<()>;

    /// The addresses its DHCP server lent, when it is one.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Unsupported`] when it serves no DHCP.
    async fn leases(&self) -> ProviderResult<Vec<Lease>> {
        Err(ProviderError::Unsupported(
            "this filter serves no DHCP".to_string(),
        ))
    }

    /// The newest `limit` queries, with the device that asked. Called only
    /// by the opt-in query route.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Unsupported`] when the product keeps no log.
    async fn queries(&self, limit: usize) -> ProviderResult<Vec<QueryEntry>> {
        let _ = limit;
        Err(ProviderError::Unsupported(
            "this filter keeps no query log".to_string(),
        ))
    }
}

/// One filter as the network module lists it: whether it blocks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterView {
    /// The source's id.
    pub id: String,
    /// The source's name.
    pub name: String,
    /// Its state and counts.
    pub status: Section<FilterStatus>,
}

/// One filter in detail, on demand.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterDetail {
    /// The source's id.
    pub id: String,
    /// The source's name.
    pub name: String,
    /// Its state and counts.
    pub status: Section<FilterStatus>,
    /// The names blocked most often.
    pub top_blocked: Section<Vec<NameCount>>,
    /// The names it answers itself.
    pub records: Section<Vec<LocalRecord>>,
    /// The names allowed or blocked by hand.
    pub rules: Section<Vec<NameRule>>,
    /// DHCP leases; not configured when it serves no DHCP.
    pub leases: Section<Vec<Lease>>,
}
