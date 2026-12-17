//! The network services of the lab (ADR 28): DNS filtering, remote access,
//! the firewall, DHCP leases and certificates.
//!
//! Each kind of service is a product-neutral port here; adapters in
//! `paapeos-providers` speak each product's own API, and several sources of
//! a kind sit side by side, each under the id of its `[[services]]` entry.
//!
//! What changes something is a [`NetworkAction`], always asked for by an
//! operator, confirmed, audited and throttled by the use case. Nothing here
//! opens a port or exposes a service by itself: what would make the lab
//! reachable from outside is refused unless the owner turned it on.
//!
//! Query logs show what people browse. They are not part of any read of
//! this module: per-client history is a separate port method, read only
//! through one route that is off by default
//! ([`crate::config::Network::query_log`]), never by the context for agents,
//! the logs or the audit log.

pub mod access;
pub mod action;
pub mod address;
pub mod filter;
pub mod firewall;

pub use access::{AccessKind, AccessPath, AccessView, Enrolment, Peer, Probe};
pub use action::{ActionAnswer, ActionRequest, NetworkAction};
pub use filter::{
    DnsFilter, FilterDetail, FilterStatus, FilterView, Lease, ListKind, LocalRecord, NameCount,
    NameRule, Protection, QueryEntry,
};
pub use firewall::{Firewall, FirewallView};

use std::sync::Arc;

/// One configured source of a kind of network service: the id and name of
/// its `[[services]]` entry, and the port its adapter implements.
pub struct Source<P: ?Sized> {
    /// The service's id, unique in the configuration: actions name a source
    /// by it.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// What talks to it.
    pub port: Arc<P>,
}

impl<P: ?Sized> Clone for Source<P> {
    fn clone(&self) -> Self {
        Source {
            id: self.id.clone(),
            name: self.name.clone(),
            port: self.port.clone(),
        }
    }
}

impl<P: ?Sized> Source<P> {
    /// A source called `name`, with the id `id`.
    pub fn new(id: impl Into<String>, name: impl Into<String>, port: Arc<P>) -> Source<P> {
        Source {
            id: id.into(),
            name: name.into(),
            port,
        }
    }
}

/// The source with the id `id` among `sources`.
#[must_use]
pub fn find<'a, P: ?Sized>(sources: &'a [Source<P>], id: &str) -> Option<&'a Source<P>> {
    sources.iter().find(|source| source.id == id)
}
