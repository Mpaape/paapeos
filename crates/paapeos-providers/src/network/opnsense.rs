//! A firewall served by OPNsense, read through its API. Read only.
//!
//! Written from docs.opnsense.org/development/api (core, generated from
//! the 26.7 series; checked against the controllers of 26.7.11):
//!
//! - every call sends HTTP Basic with an API key as the user and its
//!   secret as the password (System → Access → Users → API keys);
//! - `GET /api/firewall/filter/get_interface_list` for the zones;
//! - `GET /api/firewall/filter/search_rule` for the rules (`uuid`,
//!   `enabled`, `action`, `interface`, `direction`, `protocol`,
//!   `source_net`, `source_not`, `destination_net`, `destination_not`,
//!   `destination_port`, `description`; flags are `"0"` and `"1"`);
//! - `GET /api/firewall/d_nat/search_rule` for the port forwards
//!   (`disabled`, `interface`, `protocol`, `source.network`,
//!   `destination.port`, `target`, `local-port`, `descr`), which exists
//!   since 26.1;
//! - `GET /api/kea/leases4/search` for DHCP leases (Kea);
//! - `GET /api/trust/cert/search` for certificates (`descr`, `commonname`,
//!   `valid_to` in Unix seconds, `in_use`).
//!
//! It changes nothing. OPNsense 26.7 removed the filter's savepoint and
//! automatic rollback (`savepoint`, `apply/{revision}`,
//! `cancel_rollback`), so a change made through the API stays even when it
//! cuts its author off; ADR 28 allows firewall changes only with such a
//! rollback.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use paapeos_core::network::firewall::{
    Certificate, Direction, FirewallRule, PortForward, RuleAction, Zone,
};
use paapeos_core::network::{Firewall, Lease};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

const PROVIDER: &str = "opnsense";

/// An OPNsense firewall.
pub struct OpnSense {
    client: Client,
    url: String,
    key_file: PathBuf,
    outside: Vec<String>,
}

impl OpnSense {
    /// A firewall at `url`, asked with the API key and secret in
    /// `key_file`; `outside` are the ids of the zones that face the
    /// internet.
    pub fn new(client: Client, url: &str, key_file: PathBuf, outside: Vec<String>) -> OpnSense {
        OpnSense {
            client,
            url: base(url),
            key_file,
            outside,
        }
    }

    async fn get(&self, path: &str) -> ProviderResult<Value> {
        let (key, secret) = credentials(&secret(&self.key_file, "OPNsense API key").await?)?;
        json(
            self.client
                .get(format!("{}{path}", self.url))
                .basic_auth(key, Some(secret)),
            PROVIDER,
        )
        .await
    }
}

/// The key and the secret of a key file: the `key=...` and `secret=...`
/// lines of the file OPNsense offers to download, or `key:secret`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the file holds neither form.
pub fn credentials(file: &str) -> ProviderResult<(String, String)> {
    let mut key = None;
    let mut secret = None;
    for line in file.lines() {
        if let Some(value) = line.trim().strip_prefix("key=") {
            key = Some(value.trim().to_string());
        } else if let Some(value) = line.trim().strip_prefix("secret=") {
            secret = Some(value.trim().to_string());
        }
    }
    if let (Some(key), Some(secret)) = (key, secret) {
        return Ok((key, secret));
    }
    match file.trim().split_once(':') {
        Some((key, secret)) if !key.is_empty() && !secret.is_empty() => {
            Ok((key.to_string(), secret.to_string()))
        }
        _ => Err(ProviderError::Invalid(format!(
            "{PROVIDER}: the key file holds neither key= and secret= lines nor key:secret"
        ))),
    }
}

fn flag(item: &Value, pointer: &str) -> bool {
    match item.pointer(pointer) {
        Some(Value::String(text)) => text == "1",
        Some(Value::Bool(yes)) => *yes,
        Some(Value::Number(number)) => number.as_u64() == Some(1),
        _ => false,
    }
}

/// The text at `key` of a row, whose keys may hold dots (`source.network`).
fn field(item: &Value, key: &str) -> String {
    item.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn negated(item: &Value, value: &str, not: &str) -> String {
    let value = if value.is_empty() { "any" } else { value };
    if flag(item, not) {
        format!("not {value}")
    } else {
        value.to_string()
    }
}

/// Reads `GET /api/firewall/filter/get_interface_list`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when there is no list of interfaces.
pub fn parse_zones(body: &Value, outside: &[String]) -> ProviderResult<Vec<Zone>> {
    let mut zones = Vec::new();
    for group in ["interfaces", "groups"] {
        let Some(items) = body.pointer(&format!("/{group}/items")) else {
            continue;
        };
        for item in expect(Some(items), PROVIDER, "interface")? {
            let Some(id) = text(item, "/value") else {
                continue;
            };
            zones.push(Zone {
                name: text(item, "/label").unwrap_or_else(|| id.clone()),
                outside: outside.iter().any(|zone| zone.eq_ignore_ascii_case(&id)),
                id,
            });
        }
    }
    if zones.is_empty() {
        return Err(ProviderError::Invalid(format!(
            "{PROVIDER}: unexpected response, no interfaces"
        )));
    }
    Ok(zones)
}

/// Reads `GET /api/firewall/filter/search_rule`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `rows` is missing.
pub fn parse_rules(body: &Value) -> ProviderResult<Vec<FirewallRule>> {
    Ok(expect(body.get("rows"), PROVIDER, "rows")?
        .iter()
        .map(|row| FirewallRule {
            id: field(row, "uuid"),
            enabled: flag(row, "/enabled"),
            action: match field(row, "action").to_ascii_lowercase().as_str() {
                "pass" => RuleAction::Pass,
                "block" => RuleAction::Block,
                "reject" => RuleAction::Reject,
                _ => RuleAction::Unknown,
            },
            zones: field(row, "interface")
                .split(',')
                .map(str::trim)
                .filter(|zone| !zone.is_empty())
                .map(str::to_string)
                .collect(),
            direction: match field(row, "direction").as_str() {
                "in" | "" => Direction::In,
                "out" => Direction::Out,
                "any" => Direction::Any,
                _ => Direction::Unknown,
            },
            protocol: match field(row, "protocol") {
                protocol if protocol.is_empty() => "any".to_string(),
                protocol => protocol,
            },
            source: negated(row, &field(row, "source_net"), "/source_not"),
            destination: negated(row, &field(row, "destination_net"), "/destination_not"),
            port: field(row, "destination_port"),
            description: field(row, "description"),
        })
        .collect())
}

/// Reads `GET /api/firewall/d_nat/search_rule`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `rows` is missing.
pub fn parse_forwards(body: &Value) -> ProviderResult<Vec<PortForward>> {
    Ok(expect(body.get("rows"), PROVIDER, "rows")?
        .iter()
        .map(|row| PortForward {
            id: field(row, "uuid"),
            enabled: !flag(row, "/disabled"),
            zone: field(row, "interface"),
            protocol: field(row, "protocol"),
            source: match field(row, "source.network") {
                source if source.is_empty() => "any".to_string(),
                source => source,
            },
            port: field(row, "destination.port"),
            target: field(row, "target"),
            target_port: field(row, "local-port"),
            description: field(row, "descr"),
        })
        .collect())
}

fn number(item: &Value, key: &str) -> Option<u64> {
    match item.get(key)? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Reads `GET /api/kea/leases4/search`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `rows` is missing.
pub fn parse_leases(body: &Value) -> ProviderResult<Vec<Lease>> {
    Ok(expect(body.get("rows"), PROVIDER, "rows")?
        .iter()
        .filter_map(|row| {
            Some(Lease {
                address: text(row, "/address")?,
                hardware: text(row, "/hwaddr").filter(|mac| !mac.is_empty()),
                host: text(row, "/hostname").filter(|host| !host.is_empty()),
                expires: number(row, "expire").filter(|at| *at > 0),
            })
        })
        .collect())
}

/// Reads `GET /api/trust/cert/search`; a certificate without a validity
/// is left out.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `rows` is missing.
pub fn parse_certificates(body: &Value) -> ProviderResult<Vec<Certificate>> {
    Ok(expect(body.get("rows"), PROVIDER, "rows")?
        .iter()
        .filter_map(|row| {
            Some(Certificate {
                name: field(row, "descr"),
                subject: field(row, "commonname"),
                expires: number(row, "valid_to")?,
                in_use: row.get("in_use").map(|_| flag(row, "/in_use")),
            })
        })
        .collect())
}

/// A call this OPNsense does not answer (an older release): not offered.
fn older(error: ProviderError, what: &str) -> ProviderError {
    match error {
        ProviderError::NotFound(_) => {
            ProviderError::Unsupported(format!("{PROVIDER}: {what} need a newer OPNsense"))
        }
        other => other,
    }
}

#[async_trait]
impl Firewall for OpnSense {
    async fn zones(&self) -> ProviderResult<Vec<Zone>> {
        parse_zones(
            &self.get("/api/firewall/filter/get_interface_list").await?,
            &self.outside,
        )
    }

    async fn rules(&self) -> ProviderResult<Vec<FirewallRule>> {
        parse_rules(&self.get("/api/firewall/filter/search_rule").await?)
    }

    async fn forwards(&self) -> ProviderResult<Vec<PortForward>> {
        let body = self
            .get("/api/firewall/d_nat/search_rule")
            .await
            .map_err(|error| older(error, "port forwards (26.1)"))?;
        parse_forwards(&body)
    }

    async fn leases(&self) -> ProviderResult<Vec<Lease>> {
        let body = self
            .get("/api/kea/leases4/search")
            .await
            .map_err(|error| older(error, "Kea DHCP leases"))?;
        parse_leases(&body)
    }

    async fn certificates(&self) -> ProviderResult<Vec<Certificate>> {
        parse_certificates(&self.get("/api/trust/cert/search").await?)
    }
}
