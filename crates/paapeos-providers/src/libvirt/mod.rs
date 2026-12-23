//! The virtual machines of a host that runs libvirt, and the host itself,
//! read over libvirt's remote protocol with a small client of our own
//! (ADR 57). Read-only: the connection is opened for reading, and no
//! procedure that changes anything is known here.

mod rpc;
#[cfg(test)]
mod tests;

use crate::http::HttpSettings;
use async_trait::async_trait;
use paapeos_core::model::{
    App, ClusterNode, Filesystem, Machine, Workload, WorkloadKind, WorkloadRef,
};
use paapeos_core::ports::{ClusterProvider, MachineProvider, ProviderError, ProviderResult};
use rpc::{
    Domain, Endpoint, ListAnswer, ListArgs, NodeInfo, Procedure, Session, StateAnswer, StateArgs,
    TlsEndpoint,
};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

/// Where libvirt's read-only socket is on most distributions.
pub const SOCKET: &str = "/run/libvirt/libvirt-sock-ro";
/// The connection opened when none is named: the machine's own QEMU and KVM.
pub const URI: &str = "qemu:///system";
/// The scope of every virtual machine: libvirt has no groups of them.
pub const SCOPE: &str = "_";
/// How long the goodbye may take, on top of the time limit of a reading.
const GOODBYE: Duration = Duration::from_millis(500);

/// A [`ClusterProvider`] (one node and its virtual machines) and
/// [`MachineProvider`] that reads one libvirt daemon.
///
/// # Examples
///
/// ```
/// use paapeos_providers::http::HttpSettings;
/// use paapeos_providers::libvirt::{Libvirt, URI};
///
/// let host = Libvirt::over_tls(
///     "tls://vmhost.homelab.example:16514",
///     URI,
///     Some("/etc/paapeos/libvirt/ca.pem".into()),
///     "/etc/paapeos/libvirt/client.pem".into(),
///     "/etc/paapeos/libvirt/client.key".into(),
///     &HttpSettings::default(),
/// )?;
/// # let _ = host;
/// assert!(Libvirt::on_socket("/run/s".into(), "qemu+ssh://vmhost/system", &HttpSettings::default()).is_err());
/// # Ok::<(), String>(())
/// ```
pub struct Libvirt {
    endpoint: Endpoint,
    uri: String,
    timeout: Duration,
}

impl Libvirt {
    /// The daemon of this machine, through its read-only `socket`.
    ///
    /// # Errors
    ///
    /// A `uri` that is not a connection of that machine, or a system that is
    /// not Unix.
    pub fn on_socket(socket: PathBuf, uri: &str, http: &HttpSettings) -> Result<Libvirt, String> {
        #[cfg(unix)]
        return Libvirt::new(Endpoint::Socket(socket), uri, http);
        #[cfg(not(unix))]
        {
            let _ = (socket, http);
            local_uri(uri)?;
            Err(
                "this system has no libvirt socket; read another machine with url = \"tls://host:16514\""
                    .to_string(),
            )
        }
    }

    /// The daemon at `url` (`tls://host[:port]`), which knows paapeOS by the
    /// certificate in `cert_file` and its key in `key_file`; `ca_file` is
    /// trusted besides the web roots and `[http] extra_ca_files`. The files
    /// are read at each connection.
    ///
    /// # Errors
    ///
    /// A `url` or a `uri` that is not valid.
    pub fn over_tls(
        url: &str,
        uri: &str,
        ca_file: Option<PathBuf>,
        cert_file: PathBuf,
        key_file: PathBuf,
        http: &HttpSettings,
    ) -> Result<Libvirt, String> {
        let endpoint = TlsEndpoint::new(url, ca_file, cert_file, key_file, http)?;
        Libvirt::new(Endpoint::Tls(endpoint), uri, http)
    }

    fn new(endpoint: Endpoint, uri: &str, http: &HttpSettings) -> Result<Libvirt, String> {
        local_uri(uri)?;
        Ok(Libvirt {
            endpoint,
            uri: uri.to_string(),
            // The use cases give a second more, so the adapter gives up first.
            timeout: Duration::from_secs(http.timeout_seconds.max(1)),
        })
    }

    /// One reading: a connection, what `ask` asks over it, and its end. The
    /// time limit covers all but the goodbye.
    async fn read<T, F>(&self, ask: impl FnOnce(Session) -> F + Send) -> ProviderResult<T>
    where
        F: Future<Output = ProviderResult<(Session, T)>> + Send,
    {
        let (session, answer) = tokio::time::timeout(self.timeout, async {
            ask(Session::open(&self.endpoint, &self.uri).await?).await
        })
        .await
        .map_err(|_| ProviderError::Timeout("libvirt: timed out".into()))??;
        let _ = tokio::time::timeout(GOODBYE, session.close()).await;
        Ok(answer)
    }
}

/// Refuses a `uri` that is not a connection of the machine asked: another
/// host or a transport in it would send the daemon somewhere else.
fn local_uri(uri: &str) -> Result<(), String> {
    let local = uri.split_once(":///").is_some_and(|(driver, path)| {
        !driver.is_empty()
            && driver.chars().all(|c| c.is_ascii_alphanumeric())
            && !path.is_empty()
            && path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
    });
    if local {
        Ok(())
    } else {
        Err(format!(
            "options.uri names a connection of that machine, such as \"{URI}\""
        ))
    }
}

/// `VIR_VERSION_NUMBER` read back: a million for each major version, a
/// thousand for each minor one.
fn version(number: u64) -> String {
    format!(
        "{}.{}.{}",
        number / 1_000_000,
        number / 1_000 % 1_000,
        number % 1_000
    )
}

/// How many instances are ready and wanted, by `virDomainState`. One that
/// is off, going off or suspended by its own system is wanted by no one.
fn replicas(state: i32) -> (u64, u64) {
    match state {
        // Running, and blocked on a resource.
        1 | 2 => (1, 1),
        // Shutting down, off, suspended.
        4 | 5 | 7 => (0, 0),
        // Paused, crashed, and a state that says nothing.
        _ => (0, 1),
    }
}

/// The virtual machines with their states as workloads, sorted by name. One
/// whose name cannot be part of a reference, or is not alone in having it, is
/// named by its UUID.
fn workloads(domains: &[(Domain, i32)]) -> Vec<Workload> {
    let mut times: HashMap<&str, usize> = HashMap::new();
    for (domain, _) in domains {
        *times.entry(&domain.name).or_default() += 1;
    }
    let mut workloads: Vec<Workload> = domains
        .iter()
        .map(|(domain, state)| {
            let (ready, desired) = replicas(*state);
            let plain = WorkloadRef::is_part(&domain.name) && times[domain.name.as_str()] == 1;
            Workload {
                source: String::new(),
                scope: SCOPE.to_string(),
                name: if plain {
                    domain.name.clone()
                } else {
                    domain.uuid.to_string()
                },
                kind: WorkloadKind::VirtualMachine,
                ready,
                desired,
                verbs: Vec::new(),
                rollout: None,
            }
        })
        .collect();
    workloads.sort_by(|a, b| a.name.cmp(&b.name));
    workloads
}

#[async_trait]
impl ClusterProvider for Libvirt {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        self.read(|mut session| async move {
            let name = session.call(Procedure::ConnectGetHostname, &()).await?;
            let number = session.call(Procedure::ConnectGetLibVersion, &()).await?;
            let node = ClusterNode {
                name,
                ready: true,
                roles: Vec::new(),
                version: version(number),
            };
            Ok((session, vec![node]))
        })
        .await
    }

    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        self.read(|mut session| async move {
            let every = ListArgs {
                need_results: 1,
                flags: 0,
            };
            let list: ListAnswer = session
                .call(Procedure::ConnectListAllDomains, &every)
                .await?;
            let mut domains = Vec::with_capacity(list.domains.len());
            for domain in list.domains {
                let asked = StateArgs { domain, flags: 0 };
                match session
                    .call::<StateAnswer>(Procedure::DomainGetState, &asked)
                    .await
                {
                    Ok(answer) => domains.push((asked.domain, answer.state)),
                    // Removed since it was listed.
                    Err(ProviderError::NotFound(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok((session, workloads(&domains)))
        })
        .await
    }

    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl MachineProvider for Libvirt {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        let instance = self.endpoint.address();
        self.read(|mut session| async move {
            let name = session.call(Procedure::ConnectGetHostname, &()).await?;
            let info: NodeInfo = session.call(Procedure::NodeGetInfo, &()).await?;
            let machine = Machine {
                name,
                instance,
                up: true,
                // `NODE_GET_INFO` says what the machine has, not its use.
                cpu_percent: None,
                memory_percent: None,
                memory_total_bytes: info.memory.checked_mul(1024),
                root_avail_bytes: None,
                root_size_bytes: None,
            };
            Ok((session, vec![machine]))
        })
        .await
    }

    /// None: libvirt does not list the host's file systems.
    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
        Ok(Vec::new())
    }
}
