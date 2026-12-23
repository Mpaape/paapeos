//! The Prometheus text format, for the adapters that read a `/metrics` page
//! themselves (`uptime-kuma`, `node-list`).

use crate::http::{capped_body, describe, status_error};
use paapeos_core::ports::{ProviderError, ProviderResult};
use prometheus_parse::{Scrape, Value};
use reqwest::RequestBuilder;

/// No page of metrics paapeOS reads is longer than this.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// One line of a page of metrics with a finite value.
pub(crate) struct Line {
    pub(crate) metric: String,
    pub(crate) labels: std::collections::HashMap<String, String>,
    pub(crate) value: f64,
}

impl Line {
    pub(crate) fn label(&self, name: &str) -> &str {
        self.labels.get(name).map_or("", String::as_str)
    }
}

/// The samples of a page. Lines that are not samples, and `NaN` and infinite
/// values, are left out.
pub(crate) fn parse(text: &str) -> Vec<Line> {
    let lines = text.lines().map(|line| Ok(line.to_string()));
    // It only fails when reading a line fails, which text in memory cannot.
    let samples = Scrape::parse(lines).map_or_else(|_| Vec::new(), |scrape| scrape.samples);
    samples
        .into_iter()
        .filter_map(|sample| {
            let (Value::Counter(value) | Value::Gauge(value) | Value::Untyped(value)) =
                sample.value
            else {
                return None;
            };
            value.is_finite().then(|| Line {
                metric: sample.metric,
                labels: (*sample.labels).clone(),
                value,
            })
        })
        .collect()
}

/// Sends a request and reads the text of the page it answers.
pub(crate) async fn page(request: RequestBuilder, provider: &str) -> ProviderResult<String> {
    let response = request.send().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(provider, status.as_u16()));
    }
    let body = capped_body(response, provider, MAX_BYTES).await?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_keep_escaped_quotes_backslashes_commas_and_braces() {
        let lines = parse(
            "# TYPE up gauge\n\
             up{name=\"a \\\"b\\\", c} {d\\\\e\",other=\"x\"} 1\n\
             up{name=\"nan\"} NaN\n\
             up{name=\"inf\"} +Inf\n",
        );
        assert_eq!(lines.len(), 1, "NaN and infinities are no value");
        assert_eq!(lines[0].label("name"), "a \"b\", c} {d\\e");
        assert_eq!(lines[0].label("other"), "x");
    }
}
