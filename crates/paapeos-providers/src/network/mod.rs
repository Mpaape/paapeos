//! Adapters for the network services of the lab (ADR 28). Each speaks one
//! product's documented API and implements a port of
//! `paapeos_core::network`; the version of the documentation it was written
//! from is named at the top of its file.

pub mod adguard;
pub mod headscale;
pub mod opnsense;
pub mod pihole;
pub mod tailscale;
pub mod wg_easy;

use crate::http::status_error;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::RequestBuilder;

/// Sends a request whose answer has no body worth reading.
pub(crate) async fn send(request: RequestBuilder, provider: &str) -> ProviderResult<()> {
    let response = request.send().await.map_err(|error| {
        let message = if error.is_timeout() {
            format!("{provider}: timed out")
        } else {
            format!("{provider}: connection failed")
        };
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })?;
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else if status.as_u16() == 400 {
        Err(ProviderError::Invalid(format!(
            "{provider}: the request was refused (HTTP 400)"
        )))
    } else {
        Err(status_error(provider, status.as_u16()))
    }
}

/// The host and port of `address`: a URL (`https://vpn.example.org`) or
/// `host[:port]` (`vpn.example.org:51820`, `[2001:db8::1]:51820`), with
/// `default_port` when it names none.
#[must_use]
pub fn host_and_port(address: &str, default_port: u16) -> Option<(String, u16)> {
    if address.contains("://") {
        let url = url::Url::parse(address).ok()?;
        let host = url.host_str()?.trim_matches(['[', ']']).to_string();
        return Some((host, url.port_or_known_default().unwrap_or(default_port)));
    }
    if let Ok(socket) = address.parse::<std::net::SocketAddr>() {
        return Some((socket.ip().to_string(), socket.port()));
    }
    if let Ok(ip) = address.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        return Some((ip.to_string(), default_port));
    }
    match address.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None if !address.is_empty() => Some((address.to_string(), default_port)),
        None => None,
    }
}

/// `address` resolved by the system's resolver, as devices outside would
/// find it (best effort: a split-horizon DNS answers differently outside).
pub(crate) async fn resolve(
    address: &str,
    default_port: u16,
) -> Option<paapeos_core::network::access::Endpoint> {
    let (host, port) = host_and_port(address, default_port)?;
    let mut addresses: Vec<std::net::IpAddr> = match host.parse::<std::net::IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => tokio::time::timeout(
            std::time::Duration::from_secs(3),
            tokio::net::lookup_host((host.as_str(), port)),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .map(|found| found.map(|socket| socket.ip()).collect())
        .unwrap_or_default(),
    };
    addresses.sort_unstable();
    addresses.dedup();
    Some(paapeos_core::network::access::Endpoint { host, addresses })
}

#[cfg(test)]
mod tests;
