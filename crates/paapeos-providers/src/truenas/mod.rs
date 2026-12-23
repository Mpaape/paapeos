//! A `TrueNAS` as a machine, with its pools, disks and alerts, read over its
//! JSON-RPC 2.0 API on a WebSocket. `TrueNAS` removed the REST API in 26.

mod rpc;
#[cfg(test)]
mod tests;

use crate::http::{expect, text, HttpSettings};
use async_trait::async_trait;
use paapeos_core::model::{time, Alert, Disk, Filesystem, Machine, Pool};
use paapeos_core::ports::{AlertProvider, MachineProvider, ProviderError, ProviderResult};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A [`MachineProvider`] and [`AlertProvider`] that reads one `TrueNAS`
/// (25.04 or newer) with a user's API key.
///
/// # Examples
///
/// ```
/// use paapeos_providers::http::HttpSettings;
/// use paapeos_providers::truenas::Truenas;
///
/// let nas = Truenas::new(
///     "https://nas.homelab.example",
///     "paapeos".to_string(),
///     "/run/secrets/truenas-key".into(),
///     None,
///     &HttpSettings::default(),
/// )?;
/// # let _ = nas;
/// # Ok::<(), String>(())
/// ```
pub struct Truenas {
    endpoint: rpc::Endpoint,
}

impl Truenas {
    /// The NAS at `url`, signed in to as `username` with the API key in
    /// `token_file`; `ca_file` is trusted besides the web roots and
    /// `[http] extra_ca_files`.
    ///
    /// # Errors
    ///
    /// A `url` that is not `https://` (the server revokes a key sent
    /// without TLS), or a certificate file that cannot be read.
    pub fn new(
        url: &str,
        username: String,
        token_file: PathBuf,
        ca_file: Option<&Path>,
        http: &HttpSettings,
    ) -> Result<Truenas, String> {
        Ok(Truenas {
            endpoint: rpc::Endpoint::new(url, username, token_file, ca_file, http)?,
        })
    }

    /// The host name the NAS reports. `system.info` needs a wider role than
    /// the other readings: without it, the host of `url` names the machine.
    async fn name(&self, session: &mut rpc::Session) -> ProviderResult<String> {
        match session.call("system.info", json!([])).await {
            Ok(info) => hostname(&info),
            Err(ProviderError::Unauthorized(_)) => Ok(self.endpoint.host().to_string()),
            Err(error) => Err(error),
        }
    }
}

#[async_trait]
impl MachineProvider for Truenas {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        let mut session = self.endpoint.sign_in().await?;
        let info = session.call("system.info", json!([])).await?;
        session.close().await;
        Ok(vec![Machine {
            name: hostname(&info)?,
            instance: self.endpoint.instance(),
            up: true,
            // `system.info` gives load averages and the size of the memory,
            // not how much of either is in use.
            cpu_percent: None,
            memory_percent: None,
            memory_total_bytes: info.get("physmem").and_then(Value::as_u64),
            root_avail_bytes: None,
            root_size_bytes: None,
        }])
    }

    /// None: datasets are not read; the pools say how full the storage is.
    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
        Ok(Vec::new())
    }

    async fn pools(&self) -> ProviderResult<Vec<Pool>> {
        let mut session = self.endpoint.sign_in().await?;
        let machine = self.name(&mut session).await?;
        let answer = session.call("pool.query", json!([])).await?;
        session.close().await;
        let mut pools: Vec<Pool> = expect(Some(&answer), "truenas", "pool")?
            .iter()
            .filter_map(|pool| {
                Some(Pool {
                    machine: machine.clone(),
                    name: text(pool, "/name")?,
                    state: text(pool, "/status")?.to_lowercase(),
                    size_bytes: pool.get("size").and_then(Value::as_u64),
                    free_bytes: pool.get("free").and_then(Value::as_u64),
                })
            })
            .collect();
        pools.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(pools)
    }

    async fn disks(&self) -> ProviderResult<Vec<Disk>> {
        let mut session = self.endpoint.sign_in().await?;
        let machine = self.name(&mut session).await?;
        let answer = session.call("disk.query", json!([])).await?;
        // Every disk, without its thresholds. A user without the role reads
        // the disks without their temperatures.
        let temperatures = match session.call("disk.temperatures", json!([[], false])).await {
            Ok(temperatures) => temperatures,
            Err(ProviderError::Unauthorized(_)) => Value::Null,
            Err(error) => return Err(error),
        };
        session.close().await;
        let mut disks: Vec<Disk> = expect(Some(&answer), "truenas", "disk")?
            .iter()
            .filter_map(|disk| {
                let device = text(disk, "/name")?;
                Some(Disk {
                    machine: machine.clone(),
                    model: text(disk, "/model").filter(|model| !model.is_empty()),
                    capacity_bytes: disk.get("size").and_then(Value::as_u64),
                    // `disk.query` does not say what SMART found.
                    smart_passed: None,
                    temperature_celsius: temperatures.get(&device).and_then(Value::as_f64),
                    reallocated_sectors: None,
                    pending_sectors: None,
                    power_on_hours: None,
                    device,
                })
            })
            .collect();
        disks.sort_by(|a, b| a.device.cmp(&b.device));
        Ok(disks)
    }
}

#[async_trait]
impl AlertProvider for Truenas {
    async fn alerts(&self) -> ProviderResult<Vec<Alert>> {
        let mut session = self.endpoint.sign_in().await?;
        let answer = session.call("alert.list", json!([])).await?;
        session.close().await;
        parse_alerts(&answer)
    }
}

fn hostname(info: &Value) -> ProviderResult<String> {
    text(info, "/hostname")
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            ProviderError::Invalid("truenas: unexpected response, no host name".to_string())
        })
}

/// The alerts of `alert.list` that are not dismissed and are a warning or
/// worse, most severe first.
fn parse_alerts(answer: &Value) -> ProviderResult<Vec<Alert>> {
    let mut alerts: Vec<Alert> = expect(Some(answer), "truenas", "alert")?
        .iter()
        .filter(|item| item.get("dismissed").and_then(Value::as_bool) != Some(true))
        .filter_map(|item| {
            let level = text(item, "/level")?;
            let severity = match level.as_str() {
                "WARNING" => "warning",
                "ERROR" => "error",
                "CRITICAL" | "ALERT" | "EMERGENCY" => "critical",
                _ => return None,
            };
            let name = text(item, "/klass")?;
            // `text` is the sentence of the alert's class, with places for
            // `args`; `formatted` is HTML and is not used.
            let summary = plain(&fill(
                &text(item, "/text").unwrap_or_default(),
                item.get("args").unwrap_or(&Value::Null),
            ));
            let mut labels = BTreeMap::from([
                ("klass".to_string(), name.clone()),
                ("level".to_string(), level),
            ]);
            if let Some(uuid) = text(item, "/uuid") {
                labels.insert("uuid".to_string(), uuid);
            }
            Some(Alert {
                name,
                severity: severity.to_string(),
                summary,
                since: since(item.get("datetime")),
                labels,
            })
        })
        .collect();
    let rank = |severity: &str| match severity {
        "critical" => 0,
        "error" => 1,
        _ => 2,
    };
    alerts.sort_by(|a, b| {
        rank(&a.severity)
            .cmp(&rank(&b.severity))
            .then(a.since.cmp(&b.since))
    });
    Ok(alerts)
}

/// A date of this API, `{"$date": milliseconds}`, in RFC 3339.
fn since(date: Option<&Value>) -> String {
    date.and_then(|date| date.get("$date"))
        .and_then(Value::as_u64)
        .map(|millis| time::rfc3339(millis / 1000))
        .unwrap_or_default()
}

/// `template` with its Python places (`%(name)s`, `%s`, `%d`, `%%`) filled
/// from `args`. A place with no value stays as it is written.
fn fill(template: &str, args: &Value) -> String {
    let mut positional = match args {
        Value::Array(items) => items.iter().collect(),
        Value::Null | Value::Object(_) => Vec::new(),
        single => vec![single],
    }
    .into_iter();
    let mut filled = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('%') {
        filled.push_str(&rest[..at]);
        let place = &rest[at..];
        if let Some(after) = place.strip_prefix("%%") {
            filled.push('%');
            rest = after;
            continue;
        }
        let (name, spec) = match place[1..].strip_prefix('(').and_then(|p| p.split_once(')')) {
            Some((name, spec)) => (Some(name), spec),
            None => (None, &place[1..]),
        };
        let flags = spec.len()
            - spec
                .trim_start_matches(|c| "#0- +.123456789".contains(c))
                .len();
        let value = match spec[flags..].chars().next() {
            Some('s' | 'r' | 'd' | 'i' | 'f') => match name {
                Some(name) => args.get(name),
                None => positional.next(),
            },
            _ => None,
        };
        let Some(value) = value else {
            filled.push('%');
            rest = &place[1..];
            continue;
        };
        match value {
            Value::String(value) => filled.push_str(value),
            other => filled.push_str(&other.to_string()),
        }
        rest = &spec[flags + 1..];
    }
    filled.push_str(rest);
    filled
}

/// `html` without its tags, on one line: some arguments carry a list in HTML.
fn plain(html: &str) -> String {
    let mut bare = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        bare.push_str(&rest[..at]);
        let tag = &rest[at..];
        let opens = tag[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match tag.find('>').filter(|_| opens) {
            Some(end) => {
                bare.push(' ');
                rest = &tag[end + 1..];
            }
            None => {
                bare.push('<');
                rest = &tag[1..];
            }
        }
    }
    bare.push_str(rest);
    bare.split_whitespace().collect::<Vec<_>>().join(" ")
}
