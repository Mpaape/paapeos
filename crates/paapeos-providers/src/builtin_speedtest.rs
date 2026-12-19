//! The built-in speed test of paapeOS: downloads a bounded body from the
//! configured URL and uploads a bounded body to the configured URL, both
//! over the shared HTTP client rules (TLS, extra CAs, same-host redirects)
//! with the configured time limit.

use crate::http::{client, HttpSettings};
use async_trait::async_trait;
use paapeos_core::config::SpeedTestSettings;
use paapeos_core::model::time;
use paapeos_core::model::SpeedTestResult;
use paapeos_core::ports::{ProviderResult, SpeedTestExecutor};
use reqwest::Client;
use std::time::Instant;

/// A built-in speed test bound to the URLs, sizes and time limit of
/// `[networking.speedtest]`.
pub struct BuiltinSpeedTest {
    client: Client,
    settings: SpeedTestSettings,
}

impl BuiltinSpeedTest {
    /// Builds the executor from the `[http]` settings (TLS, extra CAs) and
    /// the speed test's own time limit.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`](paapeos_core::ports::ProviderError::Invalid)
    /// when the HTTP client cannot be built.
    pub fn new(
        http: &HttpSettings,
        settings: &SpeedTestSettings,
    ) -> ProviderResult<BuiltinSpeedTest> {
        let adjusted = HttpSettings {
            timeout_seconds: settings.timeout_seconds.max(1),
            extra_ca_files: http.extra_ca_files.clone(),
        };
        let client = client(&adjusted, None)?;
        Ok(BuiltinSpeedTest {
            client,
            settings: settings.clone(),
        })
    }

    async fn measure_download(&self) -> Result<(u64, u64, f64), String> {
        let url = self
            .settings
            .download_url
            .as_deref()
            .ok_or_else(|| "download_url is not configured".to_string())?;
        let started = Instant::now();
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(self.settings.timeout_seconds.max(1));
        let range = format!("bytes=0-{}", self.settings.download_bytes.saturating_sub(1));
        let response = tokio::time::timeout_at(
            deadline,
            self.client
                .get(url)
                .header(reqwest::header::RANGE, range)
                .send(),
        )
        .await
        .map_err(|_| "download timed out".to_string())?
        .map_err(|error| describe(&error, "download"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("download returned HTTP {}", status.as_u16()));
        }
        let ping_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut response = response;
        let mut total = 0_u64;
        while total < self.settings.download_bytes {
            match tokio::time::timeout_at(deadline, response.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    total = total
                        .saturating_add(chunk.len() as u64)
                        .min(self.settings.download_bytes);
                }
                Ok(Ok(None)) => break,
                Ok(Err(error)) => return Err(describe(&error, "download")),
                Err(_) => return Err("download timed out".to_string()),
            }
        }
        if total == 0 {
            return Err("download returned no data".to_string());
        }
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let bits_per_second = ((total as f64 * 8.0) / elapsed).round() as u64;
        let ping = (ping_ms * 10.0).round() / 10.0;
        Ok((bits_per_second, total, ping))
    }

    async fn measure_upload(&self) -> Result<(u64, u64), String> {
        let url = self
            .settings
            .upload_url
            .as_deref()
            .ok_or_else(|| "upload_url is not configured".to_string())?;
        let size = usize::try_from(self.settings.upload_bytes).unwrap_or(usize::MAX);
        let body = vec![0_u8; size];
        let started = Instant::now();
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(self.settings.timeout_seconds.max(1));
        let response = tokio::time::timeout_at(deadline, self.client.post(url).body(body).send())
            .await
            .map_err(|_| "upload timed out".to_string())?
            .map_err(|error| describe(&error, "upload"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("upload returned HTTP {}", status.as_u16()));
        }
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        let bits_per_second = ((self.settings.upload_bytes as f64 * 8.0) / elapsed).round() as u64;
        Ok((bits_per_second, self.settings.upload_bytes))
    }
}

fn describe(error: &reqwest::Error, phase: &str) -> String {
    if error.is_timeout() {
        format!("{phase} timed out")
    } else if error.is_connect() {
        format!("{phase} connection failed")
    } else {
        format!("{phase} request failed")
    }
}

#[async_trait]
impl SpeedTestExecutor for BuiltinSpeedTest {
    async fn run(&self) -> SpeedTestResult {
        let at = Some(time::rfc3339(time::now_unix()));
        let (download_bits, bytes_downloaded, ping) = match self.measure_download().await {
            Ok(values) => values,
            Err(error) => {
                return SpeedTestResult {
                    at,
                    download_bits_per_second: None,
                    upload_bits_per_second: None,
                    ping_ms: None,
                    jitter_ms: None,
                    server: None,
                    isp: None,
                    status: Some("failed".to_string()),
                    bytes_downloaded: None,
                    bytes_uploaded: None,
                    error: Some(error),
                };
            }
        };
        match self.measure_upload().await {
            Ok((upload_bits, bytes_uploaded)) => SpeedTestResult {
                at,
                download_bits_per_second: Some(download_bits),
                upload_bits_per_second: Some(upload_bits),
                ping_ms: Some(ping),
                jitter_ms: None,
                server: None,
                isp: None,
                status: Some("completed".to_string()),
                bytes_downloaded: Some(bytes_downloaded),
                bytes_uploaded: Some(bytes_uploaded),
                error: None,
            },
            Err(error) => SpeedTestResult {
                at,
                download_bits_per_second: Some(download_bits),
                upload_bits_per_second: None,
                ping_ms: Some(ping),
                jitter_ms: None,
                server: None,
                isp: None,
                status: Some("failed".to_string()),
                bytes_downloaded: Some(bytes_downloaded),
                bytes_uploaded: None,
                error: Some(error),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::routing::{get, post};
    use axum::Router;
    use tokio::net::TcpListener;

    async fn server() -> (String, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route("/down", get(|| async { vec![7_u8; 256 * 1024] }))
            .route("/up", post(|_body: Bytes| async { "ok" }))
            .route(
                "/broken",
                get(|| async { (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "no") }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), handle)
    }

    fn settings(base: &str) -> SpeedTestSettings {
        SpeedTestSettings {
            enabled: true,
            download_url: Some(format!("{base}/down")),
            upload_url: Some(format!("{base}/up")),
            download_bytes: 1_000_000,
            upload_bytes: 64 * 1024,
            timeout_seconds: 5,
            retention: 5,
            ..SpeedTestSettings::default()
        }
    }

    #[tokio::test]
    async fn a_run_measures_download_upload_and_ping() {
        let (base, server) = server().await;
        let test = BuiltinSpeedTest::new(&HttpSettings::default(), &settings(&base)).unwrap();
        let result = test.run().await;
        assert_eq!(result.status.as_deref(), Some("completed"), "{result:?}");
        assert!(result.error.is_none());
        assert!(result.at.is_some());
        assert!(result.download_bits_per_second.unwrap() > 0);
        assert!(result.upload_bits_per_second.unwrap() > 0);
        assert_eq!(result.bytes_downloaded, Some(256 * 1024));
        assert_eq!(result.bytes_uploaded, Some(64 * 1024));
        assert!(result.ping_ms.unwrap() > 0.0);
        server.abort();
    }

    #[tokio::test]
    async fn an_http_error_is_a_failed_result_not_a_panic() {
        let (base, server) = server().await;
        let mut config = settings(&base);
        config.download_url = Some(format!("{base}/broken"));
        let test = BuiltinSpeedTest::new(&HttpSettings::default(), &config).unwrap();
        let result = test.run().await;
        assert_eq!(result.status.as_deref(), Some("failed"));
        assert!(result.error.as_deref().unwrap_or("").contains("HTTP 500"));
        assert!(result.download_bits_per_second.is_none());
        server.abort();
    }

    #[tokio::test]
    async fn download_uses_no_more_than_its_configured_payload_even_without_range_support() {
        let (base, server) = server().await;
        let mut config = settings(&base);
        config.download_bytes = 10_000;
        let test = BuiltinSpeedTest::new(&HttpSettings::default(), &config).unwrap();
        let result = test.run().await;
        assert_eq!(result.status.as_deref(), Some("completed"));
        assert_eq!(result.bytes_downloaded, Some(10_000));
        server.abort();
    }
}
