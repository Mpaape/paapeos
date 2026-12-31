#![doc = include_str!("../README.md")]

mod echo;
#[cfg(any(target_os = "linux", windows))]
mod names;
#[cfg(any(target_os = "linux", windows))]
mod seat;
mod table;
mod turn;

pub use turn::measure;

use paapeos_core::detect::report::{Look, Seat, Turn, TurnResult};
use paapeos_core::detect::Eye;
use std::net::IpAddr;

/// Where this machine stands and whom it has met. `server` is where it reaches
/// the server; none on the server itself. It sends nothing, and waits for the
/// system's tables.
#[must_use]
pub fn look(server: Option<&[IpAddr]>) -> Look {
    #[cfg(any(target_os = "linux", windows))]
    {
        seat::look(server)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = server;
        Look::default()
    }
}

/// This machine's own place on the network.
#[derive(Debug, Clone, Default)]
pub struct Here {
    /// Where the server answers; none on the server itself.
    server: Option<(String, u16)>,
}

impl Here {
    /// The place of a machine that reaches its server at `host` and `port`.
    #[must_use]
    pub fn beside(host: &str, port: u16) -> Here {
        Here {
            server: Some((host.trim_matches(['[', ']']).to_string(), port)),
        }
    }
}

#[paapeos_core::async_trait]
impl Eye for Here {
    async fn look(&self) -> Look {
        let server: Option<Vec<IpAddr>> = match &self.server {
            Some((host, port)) => {
                let found = tokio::net::lookup_host((host.as_str(), *port)).await;
                Some(found.into_iter().flatten().map(|one| one.ip()).collect())
            }
            None => None,
        };
        tokio::task::spawn_blocking(move || look(server.as_deref()))
            .await
            .unwrap_or_default()
    }

    async fn measure(&self, seat: &Seat, turn: &Turn) -> TurnResult {
        let (seat, asked) = (seat.clone(), turn.clone());
        let done = tokio::task::spawn_blocking(move || measure(&seat, &asked)).await;
        done.unwrap_or_else(|_| TurnResult {
            id: turn.id,
            failed: Some("the measurement stopped".to_string()),
            ..TurnResult::default()
        })
    }
}
