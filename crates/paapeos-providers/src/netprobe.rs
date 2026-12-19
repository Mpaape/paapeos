//! The active network probes paapeOS runs itself: TCP connect for declared
//! ports and host checks, and an HTTP GET for declared URLs. Unprivileged,
//! bounded in time, and never failing: an unreachable target is an outcome.

use async_trait::async_trait;
use paapeos_core::model::ProbeOutcome;
use paapeos_core::ports::NetworkProber;
use reqwest::Client;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

/// How long a TCP connection may take.
const TCP_TIMEOUT: Duration = Duration::from_secs(3);
/// How long an HTTP probe may take.
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);

/// The built-in prober, sharing the HTTP client's TLS and redirect rules.
pub struct NetProber {
    client: Client,
}

impl NetProber {
    /// A prober that sends its HTTP checks through `client`.
    pub fn new(client: Client) -> NetProber {
        NetProber { client }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    // A probe that took hours still fits in u64; saturate instead of wrap.
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[async_trait]
impl NetworkProber for NetProber {
    async fn tcp(&self, host: &str, port: u16) -> ProbeOutcome {
        let started = Instant::now();
        match tokio::time::timeout(TCP_TIMEOUT, TcpStream::connect((host, port))).await {
            Ok(Ok(_stream)) => ProbeOutcome {
                up: true,
                latency_ms: Some(elapsed_ms(started)),
                detail: None,
            },
            Ok(Err(error)) => {
                use std::io::ErrorKind;
                let detail = match error.kind() {
                    ErrorKind::ConnectionRefused => "connection refused",
                    ErrorKind::TimedOut => "timed out",
                    _ => "connection failed",
                };
                ProbeOutcome {
                    up: false,
                    latency_ms: None,
                    detail: Some(detail.to_string()),
                }
            }
            Err(_) => ProbeOutcome {
                up: false,
                latency_ms: None,
                detail: Some("timed out".to_string()),
            },
        }
    }

    async fn http(&self, url: &str) -> ProbeOutcome {
        let started = Instant::now();
        match tokio::time::timeout(HTTP_TIMEOUT, self.client.get(url).send()).await {
            Ok(Ok(response)) => {
                let status = response.status().as_u16();
                ProbeOutcome {
                    up: status < 500,
                    latency_ms: Some(elapsed_ms(started)),
                    detail: Some(format!("HTTP {status}")),
                }
            }
            Ok(Err(error)) => {
                let detail = if error.is_timeout() {
                    "timed out"
                } else if error.is_connect() {
                    "connection failed"
                } else {
                    "request failed"
                };
                ProbeOutcome {
                    up: false,
                    latency_ms: None,
                    detail: Some(detail.to_string()),
                }
            }
            Err(_) => ProbeOutcome {
                up: false,
                latency_ms: None,
                detail: Some("timed out".to_string()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{client, HttpSettings};
    use axum::{routing::get, Router};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn networking_probes_only_the_declared_endpoint_and_report_its_answer() {
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target.local_addr().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let location = format!("http://{target_addr}/private");
        let app = Router::new()
            .route("/healthy", get(|| async { "ok" }))
            .route(
                "/failed",
                get(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE }),
            )
            .route(
                "/redirect",
                get(move || async move { axum::response::Redirect::temporary(&location) }),
            );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let prober = NetProber::new(client(&HttpSettings::default(), None).unwrap());
        assert!(prober.tcp("127.0.0.1", addr.port()).await.up);
        let healthy = prober.http(&format!("http://{addr}/healthy")).await;
        assert!(healthy.up);
        assert_eq!(healthy.detail.as_deref(), Some("HTTP 200"));
        let failed = prober.http(&format!("http://{addr}/failed")).await;
        assert!(!failed.up);
        assert_eq!(failed.detail.as_deref(), Some("HTTP 503"));
        let redirect = prober.http(&format!("http://{addr}/redirect")).await;
        assert_eq!(redirect.detail.as_deref(), Some("HTTP 307"));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), target.accept())
                .await
                .is_err()
        );
        server.abort();
    }
}
