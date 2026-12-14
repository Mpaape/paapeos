//! Machines and filesystems from `node_exporter` metrics in Prometheus.

use crate::http::{base, bearer, json};
use async_trait::async_trait;
use paapeos_core::model::{Filesystem, Machine};
use paapeos_core::ports::{MachineProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

const NAMES: &str = "last_over_time(node_uname_info[1d])";
const UP: &str = "up";
const CPU: &str =
    r#"100 * (1 - avg by (instance) (rate(node_cpu_seconds_total{mode="idle"}[5m])))"#;
const MEMORY: &str = "100 * (1 - node_memory_MemAvailable_bytes / node_memory_MemTotal_bytes)";
const MEMORY_TOTAL: &str = "node_memory_MemTotal_bytes";
const ROOT_AVAIL: &str = r#"max by (instance) (node_filesystem_avail_bytes{mountpoint="/"})"#;
const ROOT_SIZE: &str = r#"max by (instance) (node_filesystem_size_bytes{mountpoint="/"})"#;
const FS_FILTER: &str = r#"{fstype!~"tmpfs|overlay|squashfs|ramfs|devtmpfs|nsfs|autofs|fuse.*|nfs.*|vfat|efivarfs",mountpoint!~"/var/lib/(kubelet|docker|containers|rancher)/.*|/run/.*|/boot.*"}"#;

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub labels: HashMap<String, String>,
    pub value: f64,
}

impl Sample {
    fn label(&self, name: &str) -> &str {
        self.labels.get(name).map(String::as_str).unwrap_or("")
    }
}

pub struct Prometheus {
    client: Client,
    url: String,
    token_file: Option<PathBuf>,
}

impl Prometheus {
    /// A Prometheus at `url`; `token_file`, when set, is sent as a bearer
    /// token (for a Prometheus behind an authenticating proxy).
    pub fn new(client: Client, url: &str, token_file: Option<PathBuf>) -> Prometheus {
        Prometheus {
            client,
            url: base(url),
            token_file,
        }
    }

    async fn query(&self, expression: &str) -> ProviderResult<Vec<Sample>> {
        let request = self
            .client
            .get(format!("{}/api/v1/query", self.url))
            .query(&[("query", expression)]);
        let request = bearer(request, self.token_file.as_deref(), "prometheus token").await?;
        parse_vector(&json(request, "prometheus").await?)
    }
}

#[async_trait]
impl MachineProvider for Prometheus {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        let (names, up, cpu, memory, memory_total, root_avail, root_size) = futures::try_join!(
            self.query(NAMES),
            self.query(UP),
            self.query(CPU),
            self.query(MEMORY),
            self.query(MEMORY_TOTAL),
            self.query(ROOT_AVAIL),
            self.query(ROOT_SIZE),
        )?;
        Ok(build_machines(&MachineSamples {
            names,
            up,
            cpu,
            memory,
            memory_total,
            root_avail,
            root_size,
        }))
    }

    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
        let size_query = format!("node_filesystem_size_bytes{FS_FILTER}");
        let avail_query = format!("node_filesystem_avail_bytes{FS_FILTER}");
        let (names, size, avail) = futures::try_join!(
            self.query(NAMES),
            self.query(&size_query),
            self.query(&avail_query),
        )?;
        Ok(build_filesystems(&names, &size, &avail))
    }
}

pub struct MachineSamples {
    pub names: Vec<Sample>,
    pub up: Vec<Sample>,
    pub cpu: Vec<Sample>,
    pub memory: Vec<Sample>,
    pub memory_total: Vec<Sample>,
    pub root_avail: Vec<Sample>,
    pub root_size: Vec<Sample>,
}

/// Reads an instant-vector response of the Prometheus HTTP API.
pub fn parse_vector(body: &Value) -> ProviderResult<Vec<Sample>> {
    if body.get("status").and_then(Value::as_str) != Some("success") {
        let reason = body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unexpected response");
        return Err(ProviderError::Invalid(format!("prometheus: {reason}")));
    }
    let result = body
        .pointer("/data/result")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::Invalid("prometheus: response has no result".to_string()))?;
    let mut samples = Vec::with_capacity(result.len());
    for item in result {
        let labels: HashMap<String, String> = item
            .get("metric")
            .and_then(Value::as_object)
            .map(|metric| {
                metric
                    .iter()
                    .filter_map(|(key, value)| value.as_str().map(|v| (key.clone(), v.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let value = item
            .pointer("/value/1")
            .and_then(Value::as_str)
            .and_then(|raw| raw.parse::<f64>().ok())
            .filter(|number| number.is_finite());
        if let Some(value) = value {
            samples.push(Sample { labels, value });
        }
    }
    Ok(samples)
}

/// The value of an instance; `NaN` and infinities (a division by zero in a
/// query) count as no value.
fn value_for(samples: &[Sample], instance: &str) -> Option<f64> {
    samples
        .iter()
        .find(|sample| sample.label("instance") == instance)
        .map(|sample| sample.value)
        .filter(|value| value.is_finite())
}

/// Prometheus reports sizes as floats; the model holds whole bytes.
fn whole_bytes(value: f64) -> Option<u64> {
    // Saturating cast of a finite, non-negative value.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (value.is_finite() && value >= 0.0).then(|| value.round() as u64)
}

pub fn build_machines(samples: &MachineSamples) -> Vec<Machine> {
    let mut machines: Vec<Machine> = samples
        .names
        .iter()
        .filter(|sample| !sample.label("instance").is_empty())
        .map(|sample| {
            let instance = sample.label("instance");
            let job = sample.label("job");
            let up = samples
                .up
                .iter()
                .find(|s| s.label("instance") == instance && s.label("job") == job)
                .map(|s| s.value >= 1.0)
                .unwrap_or(false);
            let name = match sample.label("nodename") {
                "" => instance,
                nodename => nodename,
            };
            Machine {
                name: name.to_string(),
                instance: instance.to_string(),
                up,
                cpu_percent: value_for(&samples.cpu, instance),
                memory_percent: value_for(&samples.memory, instance),
                memory_total_bytes: value_for(&samples.memory_total, instance)
                    .and_then(whole_bytes),
                root_avail_bytes: value_for(&samples.root_avail, instance).and_then(whole_bytes),
                root_size_bytes: value_for(&samples.root_size, instance).and_then(whole_bytes),
            }
        })
        .collect();
    machines.sort_by(|a, b| a.name.cmp(&b.name));
    machines.dedup_by(|a, b| a.instance == b.instance);
    machines
}

/// One row per filesystem. A ZFS pool reports every dataset separately, each
/// with the pool's free space and only its own data, so the datasets of a pool
/// are folded into one row: free space of the pool, used space summed over the
/// datasets (space held only by snapshots is not reported by `node_exporter`).
pub fn build_filesystems(names: &[Sample], size: &[Sample], avail: &[Sample]) -> Vec<Filesystem> {
    struct Pool {
        devices: Vec<String>,
        used: u64,
        avail: u64,
        root_mountpoint: Option<String>,
    }
    let machine_for = |instance: &str| -> String {
        names
            .iter()
            .find(|n| n.label("instance") == instance)
            .map(|n| n.label("nodename"))
            .filter(|nodename| !nodename.is_empty())
            .unwrap_or(instance)
            .to_string()
    };
    let mut filesystems: Vec<Filesystem> = Vec::new();
    let mut pools: BTreeMap<(String, String), Pool> = BTreeMap::new();
    for sample in size {
        let instance = sample.label("instance");
        let mountpoint = sample.label("mountpoint");
        let Some(avail_bytes) = avail
            .iter()
            .find(|a| a.label("instance") == instance && a.label("mountpoint") == mountpoint)
            .and_then(|a| whole_bytes(a.value))
        else {
            continue;
        };
        let Some(size_bytes) = whole_bytes(sample.value) else {
            continue;
        };
        if sample.label("fstype") != "zfs" {
            filesystems.push(Filesystem {
                machine: machine_for(instance),
                mountpoint: mountpoint.to_string(),
                fstype: sample.label("fstype").to_string(),
                size_bytes,
                avail_bytes,
            });
            continue;
        }
        let device = sample.label("device");
        let pool_name = device.split('/').next().unwrap_or(device);
        let pool = pools
            .entry((instance.to_string(), pool_name.to_string()))
            .or_insert(Pool {
                devices: Vec::new(),
                used: 0,
                avail: 0,
                root_mountpoint: None,
            });
        // The same dataset can be mounted twice; count its data once.
        if !pool.devices.iter().any(|seen| seen == device) {
            pool.devices.push(device.to_string());
            pool.used += size_bytes.saturating_sub(avail_bytes);
        }
        if device == pool_name {
            pool.root_mountpoint = Some(mountpoint.to_string());
            pool.avail = avail_bytes;
        } else if pool.root_mountpoint.is_none() {
            pool.avail = pool.avail.max(avail_bytes);
        }
    }
    for ((instance, pool_name), pool) in pools {
        filesystems.push(Filesystem {
            machine: machine_for(&instance),
            mountpoint: pool.root_mountpoint.unwrap_or(pool_name),
            fstype: "zfs".to_string(),
            size_bytes: pool.avail.saturating_add(pool.used),
            avail_bytes: pool.avail,
        });
    }
    filesystems.sort_by(|a, b| {
        a.machine
            .cmp(&b.machine)
            .then(a.mountpoint.cmp(&b.mountpoint))
    });
    filesystems.dedup_by(|a, b| a.machine == b.machine && a.mountpoint == b.mountpoint);
    filesystems
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(labels: &[(&str, &str)], value: f64) -> Sample {
        Sample {
            labels: labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            value,
        }
    }

    #[test]
    fn parses_an_instant_vector() {
        let body = json!({"status": "success", "data": {"resultType": "vector", "result": [
            {"metric": {"instance": "10.0.0.1:9100", "nodename": "alpha"}, "value": [1765652000.1, "1"]},
            {"metric": {"instance": "10.0.0.2:9100"}, "value": [1765652000.1, "NaN"]}
        ]}});
        let samples = parse_vector(&body).unwrap();
        assert_eq!(samples.len(), 1, "NaN samples are dropped");
        assert_eq!(samples[0].label("nodename"), "alpha");
        assert_eq!(samples[0].value, 1.0);
    }

    #[test]
    fn rejects_an_error_response() {
        let body = json!({"status": "error", "errorType": "bad_data", "error": "parse error"});
        let error = parse_vector(&body).unwrap_err();
        assert!(error.to_string().contains("parse error"));
    }

    #[test]
    fn builds_machines_and_marks_missing_targets_as_down() {
        let samples = MachineSamples {
            names: vec![
                sample(
                    &[
                        ("instance", "b:9100"),
                        ("job", "node"),
                        ("nodename", "beta"),
                    ],
                    1.0,
                ),
                sample(
                    &[
                        ("instance", "a:9100"),
                        ("job", "node"),
                        ("nodename", "alpha"),
                    ],
                    1.0,
                ),
            ],
            up: vec![
                sample(&[("instance", "a:9100"), ("job", "node")], 1.0),
                sample(&[("instance", "b:9100"), ("job", "node")], 0.0),
                sample(&[("instance", "a:9100"), ("job", "other")], 0.0),
            ],
            cpu: vec![sample(&[("instance", "a:9100")], 42.0)],
            memory: vec![sample(&[("instance", "a:9100")], 80.5)],
            memory_total: vec![],
            root_avail: vec![sample(&[("instance", "a:9100")], 10.0)],
            root_size: vec![sample(&[("instance", "a:9100")], 100.0)],
        };
        let machines = build_machines(&samples);
        assert_eq!(machines.len(), 2);
        assert_eq!(machines[0].name, "alpha");
        assert!(machines[0].up);
        assert_eq!(machines[0].cpu_percent, Some(42.0));
        assert_eq!(machines[1].name, "beta");
        assert!(!machines[1].up);
        assert_eq!(machines[1].cpu_percent, None, "no metric means no number");
    }

    #[test]
    fn zfs_datasets_fold_into_one_pool_row() {
        let names = vec![sample(&[("instance", "nas"), ("nodename", "nas-1")], 1.0)];
        let labels = |device: &'static str, mountpoint: &'static str, fstype: &'static str| {
            vec![
                ("instance", "nas"),
                ("device", device),
                ("mountpoint", mountpoint),
                ("fstype", fstype),
            ]
        };
        // Pool with 900 free; the root holds 0, media holds 100, and k8s (mounted twice) holds 50.
        let size = vec![
            sample(&labels("tank", "/tank", "zfs"), 900.0),
            sample(&labels("tank/media", "/tank/media", "zfs"), 1000.0),
            sample(&labels("tank/k8s", "/tank/k8s", "zfs"), 950.0),
            sample(&labels("tank/k8s", "/export/k8s", "zfs"), 950.0),
            sample(&labels("/dev/sda1", "/", "ext4"), 100.0),
        ];
        let avail = vec![
            sample(&labels("tank", "/tank", "zfs"), 900.0),
            sample(&labels("tank/media", "/tank/media", "zfs"), 900.0),
            sample(&labels("tank/k8s", "/tank/k8s", "zfs"), 900.0),
            sample(&labels("tank/k8s", "/export/k8s", "zfs"), 900.0),
            sample(&labels("/dev/sda1", "/", "ext4"), 40.0),
        ];
        let filesystems = build_filesystems(&names, &size, &avail);
        let mountpoints: Vec<&str> = filesystems.iter().map(|f| f.mountpoint.as_str()).collect();
        assert_eq!(mountpoints, vec!["/", "/tank"]);
        assert_eq!(filesystems[0].machine, "nas-1");
        assert_eq!(filesystems[1].avail_bytes, 900);
        assert_eq!(
            filesystems[1].size_bytes, 1050,
            "free space plus 100 + 50 of data"
        );
    }
}
