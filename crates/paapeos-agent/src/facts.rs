//! What the agent announces about its machine: what it is (a
//! [`Registration`]) and, with every heartbeat, how busy it is (a
//! [`Sample`]).

use crate::exec::tree;
use crate::power::{PowerSource, Sysfs};
use paapeos_core::pool::{
    limits, validate_name, validate_self_labels, Allocatable, Arch, AttemptKey, Gpu, Os,
    Registration, Runner, Sample, Usage, SELF_LABEL_PREFIX,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use sysinfo::{CpuRefreshKind, Disks, System};

/// What the agent announces besides what it measures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announce {
    /// The machine's name in the pool.
    pub name: String,
    /// Its physical identity.
    pub identity: String,
    /// Its labels, all under `self.`.
    pub labels: BTreeMap<String, String>,
    /// The most attempts at once, when not one per processor.
    pub max_tasks: Option<u32>,
    /// The group of machines whose scratch space is the same storage.
    pub storage_group: Option<String>,
    /// The GPUs the operator declared, for those the agent cannot detect.
    pub gpus: Vec<Gpu>,
    /// Whether the machine is a phone, as the operator said.
    pub phone: bool,
}

/// The registration of this machine: `announce`, what the system says
/// about its processors, memory and GPUs, the space of the disk that holds
/// `work_dir`, and `runners`.
#[must_use]
pub fn registration(announce: &Announce, runners: Vec<Runner>, work_dir: &Path) -> Registration {
    let mut system = System::new();
    system.refresh_memory();
    system.refresh_cpu_list(CpuRefreshKind::nothing());
    let cpu_cores = u32::try_from(system.cpus().len())
        .unwrap_or(limits::CPU_CORES_MAX)
        .clamp(1, limits::CPU_CORES_MAX);
    let memory_bytes = system.total_memory().max(1);
    let (disk_bytes, _) = disk_space(&Disks::new_with_refreshed_list(), work_dir);
    let allocatable = announce.max_tasks.map(|max_tasks| Allocatable {
        cpu_millis: u64::from(cpu_cores) * 1000,
        memory_bytes,
        disk_bytes,
        max_tasks: max_tasks.clamp(1, limits::TASKS_PER_MACHINE_MAX),
    });
    Registration {
        name: announce.name.clone(),
        identity: announce.identity.clone(),
        arch: Arch::current(),
        os: Os::current(),
        os_version: System::long_os_version().map(|text| clean_text(&text)),
        cpu_cores,
        memory_bytes,
        disk_bytes,
        gpus: crate::gpu::with_declared(crate::gpu::detect(), &announce.gpus),
        labels: announce.labels.clone(),
        runners,
        allocatable,
        storage_group: announce.storage_group.clone(),
        agent_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        phone: announce.phone,
        packages: crate::packages::report(
            Path::new("/"),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        ),
    }
}

/// `text` without control characters, cut to what the pool accepts.
fn clean_text(text: &str) -> String {
    let mut clean: String = text.chars().filter(|c| !c.is_control()).collect();
    while clean.len() > limits::DESCRIPTION_MAX {
        clean.pop();
    }
    clean
}

/// A name the pool accepts, from the machine's host name: letters, digits,
/// `-`, `_` and `.`, starting with a letter or digit; `machine` when there
/// is nothing to make one from.
#[must_use]
pub fn default_name() -> String {
    name_from(&sysinfo::System::host_name().unwrap_or_default())
}

fn name_from(host: &str) -> String {
    let short = host.split('.').next().unwrap_or_default();
    let mut name: String = short
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    name = name
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_string();
    name.truncate(limits::NAME_MAX);
    if validate_name("name", &name).is_ok() {
        name
    } else {
        "machine".into()
    }
}

/// Reads labels written `key=value`. A key not under `self.` is put there:
/// a machine only announces labels about itself, and only an operator gives
/// the labels policy trusts.
///
/// # Errors
///
/// What is wrong with a label, in words.
pub fn parse_labels(texts: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut labels = BTreeMap::new();
    for text in texts {
        let (key, value) = text
            .split_once('=')
            .ok_or_else(|| format!("label {text:?} is not written key=value"))?;
        let key = key.trim();
        let key = if key.starts_with(SELF_LABEL_PREFIX) {
            key.to_string()
        } else {
            format!("{SELF_LABEL_PREFIX}{key}")
        };
        labels.insert(key, value.trim().to_string());
    }
    validate_self_labels("labels", &labels).map_err(|error| error.to_string())?;
    Ok(labels)
}

/// The total and free space of the disk that holds `path`; zero when no
/// disk is known to hold it.
#[must_use]
pub fn disk_space(disks: &Disks, path: &Path) -> (u64, u64) {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Windows canonicalises local paths with a verbatim prefix, while
    // the disk list uses ordinary drive roots. Avoid opening every drive
    // on each heartbeat, especially when a network drive is unavailable.
    #[cfg(windows)]
    let path = path
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .unwrap_or(&path);
    disks
        .list()
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map_or((0, 0), |disk| (disk.total_space(), disk.available_space()))
}

/// Measures the machine for heartbeats. Each sample has a number one higher
/// than the last; the first is the time the sampler was made, in
/// milliseconds, so a later start of the agent never sends a lower one.
pub struct Sampler {
    networks: sysinfo::Networks,
    system: System,
    disks: Disks,
    work_dir: PathBuf,
    seq: u64,
    load: Load,
    power: Box<dyn PowerSource>,
}

/// What the agent announces as the machine's free processor time and
/// memory in its samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Load {
    /// Measured on the machine at each sample: what every other program
    /// leaves free, and its power. What `paapeos-agent` always does.
    #[default]
    Measured,
    /// Always the same: for machines that share one host and must not see
    /// each other's load as their own, such as the agents of the end-to-end
    /// tests, which run beside every other test on one computer. Scratch
    /// disk and what each attempt uses are still measured; no power is
    /// reported, so a test computer says nothing of its own battery.
    Fixed {
        /// Free processor time, in thousandths of a processor.
        cpu_free_millis: u64,
        /// Free memory, in bytes.
        memory_free_bytes: u64,
    },
}

impl std::fmt::Debug for Sampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sampler")
            .field("work_dir", &self.work_dir)
            .field("seq", &self.seq)
            .finish_non_exhaustive()
    }
}

impl Sampler {
    /// A sampler of the machine, whose scratch directories are in
    /// `work_dir`. Processor use is measured between two samples, so the
    /// first one is only meaningful a fraction of a second after this.
    #[must_use]
    pub fn new(work_dir: PathBuf) -> Sampler {
        let mut system = System::new();
        system.refresh_cpu_list(CpuRefreshKind::nothing().with_cpu_usage());
        system.refresh_memory();
        let seq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        Sampler {
            networks: sysinfo::Networks::new(),
            system,
            disks: Disks::new_with_refreshed_list(),
            work_dir,
            seq,
            load: Load::Measured,
            power: Box::new(Sysfs::default()),
        }
    }

    /// The same sampler, reading the machine's power from `source`.
    #[must_use]
    pub fn with_power(mut self, source: Box<dyn PowerSource>) -> Sampler {
        self.power = source;
        self
    }

    /// The same sampler, announcing `load`.
    #[must_use]
    pub fn with_load(mut self, load: Load) -> Sampler {
        self.load = load;
        self
    }

    /// A new sample: free processor time, memory and scratch space, and
    /// what each of `running` (an attempt and the process id of its
    /// program) uses.
    pub fn sample(&mut self, running: &[(AttemptKey, u32)]) -> Sample {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.disks.refresh(true);
        let cores = u64::try_from(self.system.cpus().len()).unwrap_or(1).max(1);
        let busy = f64::from(self.system.global_cpu_usage().clamp(0.0, 100.0));
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let cpu_free_millis = ((cores * 1000) as f64 * (100.0 - busy) / 100.0) as u64;
        let usage = if running.is_empty() {
            Vec::new()
        } else {
            let roots: Vec<u32> = running.iter().map(|&(_, pid)| pid).collect();
            tree::refresh_usage(&mut self.system, &roots);
            running
                .iter()
                .map(|&(attempt, pid)| {
                    let (cpu_millis, memory_bytes) = tree::usage(&self.system, pid);
                    Usage {
                        attempt,
                        cpu_millis,
                        memory_bytes,
                        disk_bytes: 0,
                    }
                })
                .collect()
        };
        self.seq += 1;
        use paapeos_core::pool::InterfaceAddress;
        self.networks.refresh(true);
        let mut interfaces: Vec<_> = self
            .networks
            .iter()
            .flat_map(|(name, network)| {
                network
                    .ip_networks()
                    .iter()
                    .map(move |ip| InterfaceAddress {
                        name: name.clone(),
                        address: ip.addr,
                        prefix: ip.prefix,
                    })
            })
            .filter(InterfaceAddress::valid)
            .collect();
        interfaces.sort_by(|a, b| (&a.name, a.address).cmp(&(&b.name, b.address)));
        interfaces.truncate(InterfaceAddress::LIMIT);
        let (cpu_free_millis, memory_free_bytes) = match self.load {
            Load::Measured => (cpu_free_millis, self.system.available_memory()),
            Load::Fixed {
                cpu_free_millis,
                memory_free_bytes,
            } => (cpu_free_millis, memory_free_bytes),
        };
        Sample {
            power: match self.load {
                Load::Measured => self.power.read(),
                Load::Fixed { .. } => None,
            },
            interfaces,
            seq: self.seq,
            received_unix: 0,
            cpu_free_millis,
            memory_free_bytes,
            disk_free_bytes: disk_space(&self.disks, &self.work_dir).1,
            usage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::pool::{RunnerKind, TaskId};

    #[test]
    fn a_name_is_made_from_the_host_name() {
        assert_eq!(name_from("Desk-01.lan.example.org"), "desk-01");
        assert_eq!(name_from("--my box"), "my-box");
        assert_eq!(name_from(""), "machine");
        assert_eq!(name_from("ü"), "machine");
        assert!(validate_name("name", &default_name()).is_ok());
    }

    #[test]
    fn labels_are_the_machine_s_own() {
        let labels = parse_labels(&["zone=attic".into(), "self.tool.cargo=1.100".into()]).unwrap();
        assert_eq!(labels["self.zone"], "attic");
        assert_eq!(labels["self.tool.cargo"], "1.100");
        assert!(parse_labels(&["zone".into()]).is_err());
        assert!(parse_labels(&["Zone=x".into()]).is_err());
        assert!(parse_labels(&["zone=a b".into()]).is_err());
    }

    #[test]
    fn the_registration_describes_this_machine_and_is_valid() {
        let announce = Announce {
            name: "desk".into(),
            identity: crate::identity::derive("test"),
            labels: BTreeMap::new(),
            max_tasks: Some(2),
            storage_group: Some("nas".into()),
            gpus: vec![crate::gpu::parse_declared("id=declared-0,vendor=amd").unwrap()],
            phone: true,
        };
        let runners = vec![Runner {
            kind: RunnerKind::Process,
            enforces: paapeos_core::pool::Enforcement::default(),
            platform: None,
        }];
        let registration = registration(&announce, runners, &std::env::temp_dir());
        registration.validate().unwrap();
        assert_eq!(registration.arch, Arch::current());
        assert_eq!(registration.allocatable().max_tasks, 2);
        assert!(registration.phone);
        assert!(registration.memory_bytes > 0);
    }

    #[cfg(windows)]
    #[test]
    fn temporary_directory_has_disk_capacity() {
        let disks = Disks::new_with_refreshed_list();
        let (total, free) = disk_space(&disks, &std::env::temp_dir());
        assert!(total > 0);
        assert!(free <= total);
    }

    #[test]
    fn samples_are_numbered_and_measure_running_attempts() {
        let mut sampler = Sampler::new(std::env::temp_dir());
        std::thread::sleep(std::time::Duration::from_millis(250));
        let key = AttemptKey {
            task: TaskId(1),
            generation: 1,
        };
        let first = sampler.sample(&[(key, std::process::id())]);
        let second = sampler.sample(&[]);
        assert_eq!(second.seq, first.seq + 1);
        assert!(first.memory_free_bytes > 0);
        assert_eq!(first.usage.len(), 1);
        assert!(first.usage[0].memory_bytes > 0, "this test's own process");
        assert!(second.usage.is_empty());
    }
}
