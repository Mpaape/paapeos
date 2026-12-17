//! Adapters for the network services of the lab (ADR 28). Each speaks one
//! product's documented API and implements a port of
//! `paapeos_core::network`; the version of the documentation it was written
//! from is named at the top of its file.

pub mod adguard;
pub mod pihole;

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

#[cfg(test)]
mod tests;
