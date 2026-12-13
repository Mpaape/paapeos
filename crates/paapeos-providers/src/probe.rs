//! Checks that an app answers at its URL.

use async_trait::async_trait;
use paapeos_core::model::Health;
use paapeos_core::ports::AppProber;
use reqwest::Client;

pub struct HttpProber {
    client: Client,
}

impl HttpProber {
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

/// An app that answers is up, even when it asks for a login (401, 403).
pub fn health_for_status(status: u16) -> Health {
    if status < 500 {
        Health::Up
    } else {
        Health::Down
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
}
