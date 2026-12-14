//! Checks that an app answers at its URL.

use async_trait::async_trait;
use paapeos_core::model::Health;
use paapeos_core::ports::AppProber;
use reqwest::Client;

/// An [`AppProber`] that asks for an app's address over HTTP.
///
/// The status is read by [`health_for_status`]; no answer at all is down.
pub struct HttpProber {
    client: Client,
}

impl HttpProber {
    /// A prober that uses `client` (and its time limit).
    pub fn new(client: Client) -> HttpProber {
        HttpProber { client }
    }
}

#[async_trait]
impl AppProber for HttpProber {
    async fn probe(&self, url: &str) -> Health {
        match self.client.get(url).send().await {
            Ok(response) => health_for_status(response.status().as_u16()),
            Err(_) => Health::Down,
        }
    }
}

/// What an answer says about an app.
///
/// An app that answers is up, even when it asks for a login (401, 403) or
/// redirects (a redirect to another host is not followed, see
/// [`crate::http::client`]). "Not found" (404, 410) and "misdirected" (421)
/// mean something answers but not the app: a wrong path or a proxy without
/// that backend, so the app is degraded. A server error is down.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Health;
/// use paapeos_providers::probe::health_for_status;
///
/// assert_eq!(health_for_status(401), Health::Up);
/// assert_eq!(health_for_status(404), Health::Degraded);
/// assert_eq!(health_for_status(502), Health::Down);
/// ```
pub fn health_for_status(status: u16) -> Health {
    match status {
        404 | 410 | 421 => Health::Degraded,
        500.. => Health::Down,
        _ => Health::Up,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_pages_count_as_up_and_server_errors_as_down() {
        assert_eq!(health_for_status(200), Health::Up);
        assert_eq!(health_for_status(302), Health::Up);
        assert_eq!(health_for_status(401), Health::Up);
        assert_eq!(health_for_status(503), Health::Down);
    }

    #[test]
    fn a_page_that_is_not_there_is_not_up() {
        assert_eq!(health_for_status(404), Health::Degraded);
        assert_eq!(health_for_status(410), Health::Degraded);
        assert_eq!(health_for_status(421), Health::Degraded);
        assert_eq!(health_for_status(429), Health::Up);
    }
}
