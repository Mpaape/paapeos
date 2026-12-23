//! Proving control of a name to a certificate authority with ACME's DNS-01
//! challenge (RFC 8555, section 8.4): a `TXT` record at
//! `_acme-challenge.<name>`.
//!
//! [`client`] orders the certificate and keeps it in files; the other
//! modules write the record and see it published.

pub mod acme_dns;
pub mod client;
pub mod cloudflare;
pub mod dns01;
pub mod rfc2136;
