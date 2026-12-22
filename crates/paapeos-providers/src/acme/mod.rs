//! Proving control of a name to a certificate authority with ACME's DNS-01
//! challenge (RFC 8555, section 8.4): a `TXT` record at
//! `_acme-challenge.<name>`.
//!
//! This is the half of the ACME adapter that writes the record and sees it
//! published; ordering the certificate is the other half.

pub mod acme_dns;
pub mod cloudflare;
pub mod dns01;
pub mod rfc2136;
