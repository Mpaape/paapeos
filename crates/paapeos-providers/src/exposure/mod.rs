//! Adapters of ADR 33: who issues the house's certificates, what each
//! address serves, what reverse proxies and tunnels publish, and applying a
//! reach to a cluster.
//!
//! None of them reads, keeps or returns a private key.

pub mod cluster;
pub mod issuers;
pub mod probe;
pub mod served;
pub mod x509;

#[cfg(test)]
mod tests;
