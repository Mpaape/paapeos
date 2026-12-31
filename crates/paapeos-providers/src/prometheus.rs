//! Machines and filesystems from `node_exporter` metrics in Prometheus, and,
//! when those metrics are there, storage pools and the SMART report of disks.
//!
//! Pools come from `node_zfs_zpool_state` (`node_exporter`) or
//! `zfs_pool_health` (`zfs_exporter`); disks from `smartctl_exporter`
//! (`smartctl_device_*`) or the `smartmon` text-file collector
//! (`smartmon_*`). Without any of them the lists are empty.

use crate::http::{base, bearer, json};
use async_trait::async_trait;
use paapeos_core::model::{
    time, Bandwidth, BandwidthInterface, Disk, Filesystem, Jobs, Machine, Pool, ScheduledJob,
};
use paapeos_core::ports::{BandwidthProvider, MachineProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

mod topology;

const NAMES: &str = "last_over_time(node_uname_info[1d])";
const UP: &str = "up";
const CPU: &str =
    r#"100 * (1 - avg by (instance) (rate(node_cpu_seconds_total{mode="idle"}[5m])))"#;
const MEMORY: &str = "100 * (1 - node_memory_MemAvailable_bytes / node_memory_MemTotal_bytes)";
const MEMORY_TOTAL: &str = "node_memory_MemTotal_bytes";
const ROOT_AVAIL: &str = r#"max by (instance) (node_filesystem_avail_bytes{mountpoint="/"})"#;
const ROOT_SIZE: &str = r#"max by (instance) (node_filesystem_size_bytes{mountpoint="/"})"#;
/// Pool state and size, from `node_exporter` or `zfs_exporter`.
const POOLS: &str =
    r#"{__name__=~"node_zfs_zpool_state|zfs_pool_health|zfs_pool_size_bytes|zfs_pool_free_bytes"}"#;
/// SMART metrics from `smartctl_exporter` or the `smartmon` text-file collector.
const DISKS: &str = r#"{__name__=~"smartctl_device|smartctl_device_smart_status|smartctl_device_temperature|smartctl_device_capacity_bytes|smartctl_device_power_on_seconds|smartmon_device_info|smartmon_device_smart_healthy|smartmon_temperature_celsius_raw_value|smartmon_reallocated_sector_ct_raw_value|smartmon_current_pending_sector_raw_value|smartmon_power_on_hours_raw_value"} or smartctl_device_attribute{attribute_value_type="raw",attribute_name=~"Reallocated_Sector_Ct|Current_Pending_Sector"} or node_textfile_mtime_seconds{file=~".*smart.*"}"#;
const FS_FILTER: &str = r#"{fstype!~"tmpfs|overlay|squashfs|ramfs|devtmpfs|nsfs|autofs|fuse.*|nfs.*|vfat|efivarfs",mountpoint!~"/var/lib/(kubelet|docker|containers|rancher)/.*|/run/.*|/boot.*"}"#;
const BANDWIDTH_RECEIVE: &str = r#"rate(node_network_receive_bytes_total{device!="lo"}[5m])"#;
const BANDWIDTH_TRANSMIT: &str = r#"rate(node_network_transmit_bytes_total{device!="lo"}[5m])"#;
const BANDWIDTH_UP: &str = r#"node_network_up{device!="lo"}"#;
/// When each Kubernetes `CronJob` last finished a run well, in seconds since
/// 1970, from `kube-state-metrics`.
const CRONJOB_SUCCESS: &str = "kube_cronjob_status_last_successful_time";

/// What `FS_FILTER` asks Prometheus for, for the adapter that reads a
/// `node_exporter` itself.
pub(crate) fn is_real_filesystem(fstype: &str, mountpoint: &str) -> bool {
    let kernel = [
        "tmpfs", "overlay", "squashfs", "ramfs", "devtmpfs", "nsfs", "autofs", "vfat", "efivarfs",
    ];
    let inside = ["kubelet", "docker", "containers", "rancher"];
    !(kernel.contains(&fstype)
        || fstype.starts_with("fuse")
        || fstype.starts_with("nfs")
        || mountpoint.starts_with("/run/")
        || mountpoint.starts_with("/boot")
        || mountpoint
            .strip_prefix("/var/lib/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(owner, _)| inside.contains(&owner)))
}

/// One series of an instant vector: its labels and its current value.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    /// The series' labels, such as `instance` and `job`.
    pub labels: HashMap<String, String>,
    /// The sample's value, always finite.
    pub value: f64,
}

impl Sample {
    fn label(&self, name: &str) -> &str {
        self.labels.get(name).map(String::as_str).unwrap_or("")
    }
}

/// A [`MachineProvider`] that reads machines, file systems, ZFS pools and
/// SMART disks from the `node_exporter`, `zfs_exporter` and
/// `smartctl_exporter` series of a Prometheus server, with instant queries.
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
    async fn relations(&self) -> ProviderResult<Vec<paapeos_core::topology::Relation>> {
        Ok(topology::build(&self.query(topology::QUERY).await?))
    }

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

    async fn pools(&self) -> ProviderResult<Vec<Pool>> {
        let (names, samples) = futures::try_join!(self.query(NAMES), self.query(POOLS))?;
        Ok(build_pools(&names, &samples))
    }

    async fn disks(&self) -> ProviderResult<Vec<Disk>> {
        let (names, samples) = futures::try_join!(self.query(NAMES), self.query(DISKS))?;
        Ok(build_disks(&names, &samples))
    }

    async fn jobs(&self) -> ProviderResult<Jobs> {
        Ok(build_jobs(&self.query(CRONJOB_SUCCESS).await?))
    }
}

#[async_trait]
impl BandwidthProvider for Prometheus {
    fn name(&self) -> String {
        "Prometheus".to_string()
    }

    async fn bandwidth(&self) -> ProviderResult<Bandwidth> {
        let (names, receive, transmit, up) = futures::try_join!(
            self.query(NAMES),
            self.query(BANDWIDTH_RECEIVE),
            self.query(BANDWIDTH_TRANSMIT),
            self.query(BANDWIDTH_UP),
        )?;
        Ok(build_bandwidth(&names, &receive, &transmit, &up))
    }
}

fn bytes_per_second(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(value.round() as u64)
}

/// Current throughput per machine and interface from the rate queries, the
/// interface state and the names of the machines.
pub fn build_bandwidth(
    names: &[Sample],
    receive: &[Sample],
    transmit: &[Sample],
    up: &[Sample],
) -> Bandwidth {
    let key = |sample: &Sample| -> Option<(String, String)> {
        let instance = sample.label("instance");
        let device = sample.label("device");
        (!instance.is_empty() && !device.is_empty() && device != "lo")
            .then(|| (instance.to_string(), device.to_string()))
    };
    let mut interfaces: BTreeMap<(String, String), BandwidthInterface> = BTreeMap::new();
    let blank = |instance: &str, device: String| BandwidthInterface {
        machine: machine_name(names, instance),
        interface: device,
        receive_bytes_per_second: None,
        transmit_bytes_per_second: None,
        up: None,
    };
    for (list, apply) in [(receive, 0_u8), (transmit, 1_u8), (up, 2_u8)] {
        for sample in list {
            let Some((instance, device)) = key(sample) else {
                continue;
            };
            let existing = interfaces
                .entry((instance.clone(), device.clone()))
                .or_insert_with(|| blank(&instance, device));
            match apply {
                0 => existing.receive_bytes_per_second = bytes_per_second(sample.value),
                1 => existing.transmit_bytes_per_second = bytes_per_second(sample.value),
                _ => existing.up = Some(sample.value > 0.0),
            }
        }
    }
    let interfaces: Vec<BandwidthInterface> = interfaces.into_values().collect();
    let sum = |pick: fn(&BandwidthInterface) -> Option<u64>| -> Option<u64> {
        if interfaces.is_empty() {
            return None;
        }
        interfaces
            .iter()
            .try_fold(0_u64, |total, item| total.checked_add(pick(item)?))
    };
    Bandwidth {
        receive_bytes_per_second: sum(|item| item.receive_bytes_per_second),
        transmit_bytes_per_second: sum(|item| item.transmit_bytes_per_second),
        interfaces,
    }
}

/// The name of the machine behind a metrics address: its `nodename`, or the
/// address itself.
fn machine_name(names: &[Sample], instance: &str) -> String {
    names
        .iter()
        .find(|n| n.label("instance") == instance)
        .map(|n| n.label("nodename"))
        .filter(|nodename| !nodename.is_empty())
        .unwrap_or(instance)
        .to_string()
}

/// The states of `zfs_exporter`'s `zfs_pool_health`, by value.
const ZFS_EXPORTER_STATES: [&str; 7] = [
    "online",
    "degraded",
    "faulted",
    "offline",
    "unavail",
    "removed",
    "suspended",
];

/// One pool per machine and pool name, with the state whose sample is 1
/// (`node_exporter`) or whose number `zfs_pool_health` gives
/// (`zfs_exporter`). Pools without a state are left out.
pub fn build_pools(names: &[Sample], samples: &[Sample]) -> Vec<Pool> {
    let mut pools: BTreeMap<(String, String), Pool> = BTreeMap::new();
    for sample in samples {
        let instance = sample.label("instance");
        let name = match sample.label("zpool") {
            "" => sample.label("pool"),
            zpool => zpool,
        };
        if instance.is_empty() || name.is_empty() {
            continue;
        }
        let pool = pools
            .entry((instance.to_string(), name.to_string()))
            .or_insert_with(|| Pool {
                machine: machine_name(names, instance),
                name: name.to_string(),
                state: String::new(),
                size_bytes: None,
                free_bytes: None,
            });
        match sample.label("__name__") {
            "node_zfs_zpool_state" if sample.value >= 1.0 => {
                pool.state = sample.label("state").to_ascii_lowercase();
            }
            "zfs_pool_health" => {
                // A small non-negative whole number.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let index = sample.value.round().max(0.0) as usize;
                pool.state = ZFS_EXPORTER_STATES
                    .get(index)
                    .map_or_else(|| "unknown".to_string(), |state| (*state).to_string());
            }
            "zfs_pool_size_bytes" => pool.size_bytes = whole_bytes(sample.value),
            "zfs_pool_free_bytes" => pool.free_bytes = whole_bytes(sample.value),
            _ => {}
        }
    }
    let mut pools: Vec<Pool> = pools
        .into_values()
        .filter(|pool| !pool.state.is_empty())
        .collect();
    pools.sort_by(|a, b| a.machine.cmp(&b.machine).then(a.name.cmp(&b.name)));
    pools
}

/// One disk per machine and device, from either SMART exporter.
///
/// The `smartmon` collector writes a file that `node_exporter` serves for as
/// long as it is there: a disk of it says when that file was written.
pub fn build_disks(names: &[Sample], samples: &[Sample]) -> Vec<Disk> {
    let mut disks: BTreeMap<(String, String), Disk> = BTreeMap::new();
    let written: HashMap<&str, u64> = samples
        .iter()
        .filter(|sample| sample.label("__name__") == "node_textfile_mtime_seconds")
        .filter_map(|sample| Some((sample.label("instance"), whole_bytes(sample.value)?)))
        .collect();
    for sample in samples {
        let instance = sample.label("instance");
        let device = match sample.label("device") {
            "" => sample.label("disk"),
            device => device,
        };
        let device = device.strip_prefix("/dev/").unwrap_or(device);
        if instance.is_empty() || device.is_empty() {
            continue;
        }
        let disk = disks
            .entry((instance.to_string(), device.to_string()))
            .or_insert_with(|| Disk {
                machine: machine_name(names, instance),
                device: device.to_string(),
                model: None,
                capacity_bytes: None,
                smart_passed: None,
                temperature_celsius: None,
                reallocated_sectors: None,
                pending_sectors: None,
                power_on_hours: None,
                ..Disk::default()
            });
        if sample.label("__name__").starts_with("smartmon_") {
            disk.read_at = written.get(instance).map(|at| time::rfc3339(*at));
        }
        let model = |label: &str| {
            Some(sample.label(label).to_string()).filter(|m| !m.is_empty() && m != "unknown")
        };
        match sample.label("__name__") {
            "smartctl_device" => disk.model = model("model_name").or(disk.model.take()),
            "smartmon_device_info" => disk.model = model("device_model").or(disk.model.take()),
            "smartctl_device_smart_status" | "smartmon_device_smart_healthy" => {
                disk.smart_passed = Some(sample.value >= 1.0);
            }
            "smartctl_device_temperature" => {
                if matches!(sample.label("temperature_type"), "" | "current") {
                    disk.temperature_celsius = Some(sample.value);
                }
            }
            "smartmon_temperature_celsius_raw_value" => {
                disk.temperature_celsius = Some(sample.value);
            }
            "smartctl_device_capacity_bytes" => disk.capacity_bytes = whole_bytes(sample.value),
            "smartctl_device_power_on_seconds" => {
                disk.power_on_hours = whole_bytes(sample.value / 3600.0);
            }
            "smartmon_power_on_hours_raw_value" => disk.power_on_hours = whole_bytes(sample.value),
            "smartmon_reallocated_sector_ct_raw_value" => {
                disk.reallocated_sectors = whole_bytes(sample.value);
            }
            "smartmon_current_pending_sector_raw_value" => {
                disk.pending_sectors = whole_bytes(sample.value);
            }
            "smartctl_device_attribute" => match sample.label("attribute_name") {
                "Reallocated_Sector_Ct" => disk.reallocated_sectors = whole_bytes(sample.value),
                "Current_Pending_Sector" => disk.pending_sectors = whole_bytes(sample.value),
                _ => {}
            },
            _ => {}
        }
    }
    let mut disks: Vec<Disk> = disks.into_values().collect();
    disks.sort_by(|a, b| a.machine.cmp(&b.machine).then(a.device.cmp(&b.device)));
    disks
}

/// The answers of the queries that [`build_machines`] joins by `instance`.
pub struct MachineSamples {
    /// `node_uname_info` over the last day: one series per machine, with its
    /// `nodename`.
    pub names: Vec<Sample>,
    /// `up`: whether the last scrape succeeded.
    pub up: Vec<Sample>,
    /// Processor use, in percent.
    pub cpu: Vec<Sample>,
    /// Memory use, in percent.
    pub memory: Vec<Sample>,
    /// Total memory, in bytes.
    pub memory_total: Vec<Sample>,
    /// Free bytes on the root file system.
    pub root_avail: Vec<Sample>,
    /// Size of the root file system, in bytes.
    pub root_size: Vec<Sample>,
}

/// Reads an instant-vector response of the Prometheus HTTP API.
///
/// Samples whose value is not a finite number are left out.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the status is not `success` (with the
/// server's own error text) or the answer has no `data.result` list.
///
/// # Examples
///
/// ```
/// use paapeos_providers::prometheus::parse_vector;
///
/// let body = serde_json::json!({
///     "status": "success",
///     "data": {"resultType": "vector", "result": [
///         {"metric": {"instance": "10.0.0.10:9100"}, "value": [0, "12.5"]},
///         {"metric": {"instance": "10.0.0.11:9100"}, "value": [0, "NaN"]}
///     ]}
/// });
/// let samples = parse_vector(&body)?;
/// assert_eq!(samples.len(), 1);
/// assert_eq!(samples[0].value, 12.5);
/// # Ok::<(), paapeos_core::ports::ProviderError>(())
/// ```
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

/// The scheduled jobs from the last successful time each `CronJob` reports.
pub fn build_jobs(samples: &[Sample]) -> Jobs {
    let mut scheduled: Vec<ScheduledJob> = samples
        .iter()
        .filter_map(|sample| {
            let name = sample.label("cronjob");
            if name.is_empty() {
                return None;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let at = sample.value.is_finite().then(|| {
                if sample.value < 0.0 {
                    0
                } else {
                    sample.value.round() as u64
                }
            })?;
            let labels = sample
                .labels
                .iter()
                .filter(|(key, _)| key.as_str() != "__name__")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            Some(ScheduledJob {
                namespace: sample.label("namespace").to_string(),
                name: name.to_string(),
                schedule: String::new(),
                suspended: false,
                active: 0,
                last_schedule: None,
                last_success: Some(time::rfc3339(at)),
                last_failure: None,
                labels,
            })
        })
        .collect();
    scheduled.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    scheduled.dedup_by(|a, b| a.namespace == b.namespace && a.name == b.name);
    Jobs {
        scheduled,
        failed: Vec::new(),
    }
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

/// Prometheus reports sizes and counts as floats; the model holds whole numbers.
fn whole_bytes(value: f64) -> Option<u64> {
    // Saturating cast of a finite, non-negative value.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (value.is_finite() && value >= 0.0).then(|| value.round() as u64)
}

/// Joins the answers of the machine queries into one [`Machine`] per
/// instance, sorted by name. An instance without a successful `up` is down.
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
    let machine_for = |instance: &str| machine_name(names, instance);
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
    use paapeos_core::model::Health;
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

    fn fixture(name: &str) -> Vec<Sample> {
        let path = format!(
            "{}/tests/fixtures/prometheus/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let body: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        parse_vector(&body).unwrap()
    }

    #[test]
    fn pools_come_from_either_zfs_exporter() {
        let pools = build_pools(&fixture("names"), &fixture("pools"));
        let found: Vec<(&str, &str, &str)> = pools
            .iter()
            .map(|p| (p.machine.as_str(), p.name.as_str(), p.state.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                ("backup-1", "cold", "degraded"),
                ("nas-1", "tank", "online"),
            ]
        );
        assert_eq!(pools[0].size_bytes, Some(4_000_000_000_000));
        assert_eq!(pools[0].free_bytes, Some(1_000_000_000_000));
        assert_eq!(pools[0].health(), Health::Degraded);
        assert_eq!(pools[1].size_bytes, None);
    }

    #[test]
    fn disks_come_from_either_smart_exporter() {
        let disks = build_disks(&fixture("names"), &fixture("disks"));
        let devices: Vec<(&str, &str)> = disks
            .iter()
            .map(|d| (d.machine.as_str(), d.device.as_str()))
            .collect();
        assert_eq!(
            devices,
            vec![("backup-1", "sdb"), ("nas-1", "sda"), ("nas-1", "sdb")]
        );
        let old = &disks[0];
        assert_eq!(old.model.as_deref(), Some("Old Disk 4TB"));
        assert_eq!(old.smart_passed, Some(false));
        assert_eq!(old.temperature_celsius, Some(51.0));
        assert_eq!(old.power_on_hours, Some(40_000));
        assert_eq!(old.health(), Health::Down);
        let sda = &disks[1];
        assert_eq!(sda.model.as_deref(), Some("SSD 120GB"));
        assert_eq!(sda.capacity_bytes, Some(120_034_123_776));
        assert_eq!(sda.temperature_celsius, Some(40.0), "the current one");
        assert_eq!(sda.power_on_hours, Some(1000));
        assert_eq!(sda.health(), Health::Up);
        let sdb = &disks[2];
        assert_eq!(sdb.reallocated_sectors, Some(8));
        assert_eq!(sdb.pending_sectors, Some(0));
        assert_eq!(sdb.health(), Health::Degraded);
    }

    /// A file that nobody writes any more is served all the same.
    #[test]
    fn a_disk_read_from_a_file_says_when_the_file_was_written() {
        let of = |name: &str, more: &[(&str, &str)], value: f64| {
            let labels = [&[("__name__", name), ("instance", "nas")][..], more].concat();
            sample(&labels, value)
        };
        let samples = [
            of(
                "smartmon_device_smart_healthy",
                &[("disk", "/dev/sda")],
                1.0,
            ),
            of(
                "smartmon_current_pending_sector_raw_value",
                &[("disk", "/dev/sda")],
                16.0,
            ),
            of("smartctl_device_smart_status", &[("device", "sdb")], 1.0),
            of(
                "node_textfile_mtime_seconds",
                &[("file", "/textfile/smartmon.prom")],
                1_798_761_600.0,
            ),
        ];
        let disks = build_disks(&[], &samples);
        assert_eq!(disks.len(), 2, "the file is no disk");
        assert_eq!(disks[0].read_at.as_deref(), Some("2027-01-01T00:00:00Z"));
        assert_eq!(disks[0].pending_sectors, Some(16));
        assert_eq!(disks[1].read_at, None);
        assert_eq!(disks[0].old(1_798_761_600 + 86_400), Some(86_400));
    }

    #[test]
    fn no_storage_metrics_means_no_pools_and_no_disks() {
        let empty: Vec<Sample> = Vec::new();
        assert!(build_pools(&fixture("names"), &empty).is_empty());
        assert!(build_disks(&fixture("names"), &empty).is_empty());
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

    #[test]
    fn cronjob_successes_give_the_last_success_time() {
        let samples = vec![
            sample(
                &[
                    ("__name__", CRONJOB_SUCCESS),
                    ("namespace", "db"),
                    ("cronjob", "db-backup"),
                    ("app", "backup"),
                ],
                1_798_761_600.0,
            ),
            sample(
                &[("namespace", "web"), ("cronjob", "cleanup")],
                1_798_761_660.0,
            ),
        ];
        let jobs = build_jobs(&samples);
        assert_eq!(jobs.scheduled.len(), 2);
        assert_eq!(jobs.scheduled[0].name, "db-backup");
        assert_eq!(
            jobs.scheduled[0].last_success.as_deref(),
            Some("2027-01-01T00:00:00Z")
        );
        assert_eq!(
            jobs.scheduled[0].labels.get("app").map(String::as_str),
            Some("backup")
        );
    }

    #[test]
    fn bandwidth_is_summed_per_interface_and_named_after_the_machine() {
        let names = vec![
            sample(
                &[("instance", "192.0.2.10:9100"), ("nodename", "node-00")],
                1.0,
            ),
            sample(&[("instance", "192.0.2.20:9100"), ("nodename", "nas")], 1.0),
        ];
        let labels = |instance: &'static str, device: &'static str| {
            vec![("instance", instance), ("device", device)]
        };
        let receive = vec![
            sample(&labels("192.0.2.10:9100", "eth0"), 1_500.4),
            sample(&labels("192.0.2.20:9100", "eth0"), 250.0),
            sample(&labels("192.0.2.20:9100", "lo"), 999.0),
        ];
        let transmit = vec![
            sample(&labels("192.0.2.10:9100", "eth0"), 300.0),
            sample(&labels("192.0.2.20:9100", "eth0"), 100.2),
        ];
        let up = vec![sample(&labels("192.0.2.10:9100", "eth0"), 1.0)];
        let bandwidth = build_bandwidth(&names, &receive, &transmit, &up);
        assert_eq!(
            bandwidth.interfaces.len(),
            2,
            "loopback and unknown devices left out"
        );
        assert_eq!(bandwidth.interfaces[0].machine, "node-00");
        assert_eq!(bandwidth.interfaces[0].interface, "eth0");
        assert_eq!(bandwidth.interfaces[0].receive_bytes_per_second, Some(1500));
        assert_eq!(bandwidth.interfaces[0].transmit_bytes_per_second, Some(300));
        assert_eq!(bandwidth.interfaces[0].up, Some(true));
        assert_eq!(bandwidth.interfaces[1].machine, "nas");
        assert_eq!(bandwidth.interfaces[1].receive_bytes_per_second, Some(250));
        assert_eq!(bandwidth.interfaces[1].up, None);
        assert_eq!(bandwidth.receive_bytes_per_second, Some(1750));
        assert_eq!(bandwidth.transmit_bytes_per_second, Some(400));
        let incomplete = build_bandwidth(&names, &receive, &[], &up);
        assert_eq!(incomplete.receive_bytes_per_second, Some(1750));
        assert_eq!(incomplete.transmit_bytes_per_second, None);
        let empty = build_bandwidth(&[], &[], &[], &[]);
        assert_eq!(empty.receive_bytes_per_second, None);
        assert_eq!(empty.transmit_bytes_per_second, None);
    }
}
