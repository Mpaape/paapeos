//! Who issues the house's certificates (ADR 33): a cluster's certificate
//! controller (cert-manager), or files on disk.
//!
//! Neither reads a private key. The cluster adapter reads `Certificate`,
//! `Issuer` and `ClusterIssuer` resources, never a `Secret`; the
//! authority's public certificate comes from a file the owner names, or a
//! `ConfigMap` they name (a trust bundle). The files adapter reads
//! certificate blocks only and refuses a file that holds a key.

use super::x509::{authority, authority_of, describe, holds_private_key};
use crate::http::text;
use crate::kubernetes::Kubernetes;
use paapeos_core::async_trait;
use paapeos_core::exposure::certs::{
    Acme, Authority, CertificateIssuer, Challenge, Issued, Issuer, IssuerKind, IssuerView,
};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The largest file read: a certificate is a few kilobytes.
const FILE_MAX: u64 = 256 * 1024;

/// Reads the file at `path` when it is no larger than certificates are.
///
/// # Errors
///
/// A message, with nothing of its content, when it cannot be read or is too
/// large.
pub(super) fn read_small_file(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if size > FILE_MAX {
        return Err(format!("{}: larger than a certificate", path.display()));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads a certificate file, refusing one that holds a private key. The
/// content of a refused file is dropped at once.
///
/// # Errors
///
/// A message when it cannot be read, is too large, or holds a key.
pub fn read_certificate_file(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = read_small_file(path)?;
    if holds_private_key(&bytes) {
        drop(bytes);
        return Err(format!(
            "{}: holds a private key; give paapeOS the certificate only",
            path.display()
        ));
    }
    Ok(bytes)
}

fn authority_from_file(path: &Path) -> Result<Authority, String> {
    authority(&read_certificate_file(path)?)
}

/// Where the cluster adapter finds the authority's public certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthoritySource {
    /// Not given: issuers are listed without their authority.
    None,
    /// A PEM file.
    File(PathBuf),
    /// A key of a `ConfigMap`: namespace, name, key.
    ConfigMap(String, String, String),
}

impl AuthoritySource {
    /// Reads `namespace/name/key`.
    #[must_use]
    pub fn config_map(text: &str) -> Option<AuthoritySource> {
        let mut parts = text.splitn(3, '/');
        let (namespace, name, key) = (parts.next()?, parts.next()?, parts.next()?);
        let plain = |part: &str| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        };
        (plain(namespace) && plain(name) && plain(key))
            .then(|| AuthoritySource::ConfigMap(namespace.into(), name.into(), key.into()))
    }
}

/// cert-manager in a Kubernetes cluster.
pub struct CertManager {
    cluster: std::sync::Arc<Kubernetes>,
    authority: AuthoritySource,
}

impl CertManager {
    /// The adapter over `cluster`, with the authority's certificate from
    /// `authority`.
    #[must_use]
    pub fn new(cluster: std::sync::Arc<Kubernetes>, authority: AuthoritySource) -> CertManager {
        CertManager { cluster, authority }
    }

    async fn authority(&self) -> Option<Result<Authority, String>> {
        match &self.authority {
            AuthoritySource::None => None,
            AuthoritySource::File(path) => Some(authority_from_file(path)),
            AuthoritySource::ConfigMap(namespace, name, key) => {
                let path = format!("/api/v1/namespaces/{namespace}/configmaps/{name}");
                Some(match self.cluster.get(&path, &[]).await {
                    Err(error) => Err(error.to_string()),
                    Ok(map) => match map.pointer(&format!("/data/{key}")).and_then(Value::as_str) {
                        Some(pem) => authority(pem.as_bytes()),
                        None => Err(format!("{namespace}/{name} has no key {key}")),
                    },
                })
            }
        }
    }
}

fn ready(item: &Value) -> Option<bool> {
    item.pointer("/status/conditions")
        .and_then(Value::as_array)?
        .iter()
        .find(|condition| text(condition, "/type").as_deref() == Some("Ready"))
        .and_then(|condition| text(condition, "/status"))
        .map(|status| status == "True")
}

/// The issuers of cert-manager's `Issuer` and `ClusterIssuer` lists.
#[must_use]
pub fn parse_issuers(items: &[Value]) -> Vec<Issuer> {
    let mut out: Vec<Issuer> = items
        .iter()
        .filter_map(|item| {
            let name = text(item, "/metadata/name")?;
            let name = match text(item, "/metadata/namespace") {
                Some(namespace) => format!("{namespace}/{name}"),
                None => name,
            };
            let spec = item.get("spec")?;
            let (kind, acme) = if let Some(acme) = spec.get("acme") {
                let server = text(acme, "/server").unwrap_or_default();
                let solvers = acme
                    .get("solvers")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let challenge = if solvers.iter().any(|s| s.get("dns01").is_some()) {
                    Challenge::Dns
                } else if solvers.iter().any(|s| s.get("http01").is_some()) {
                    Challenge::Http
                } else {
                    Challenge::Unknown
                };
                (
                    IssuerKind::Acme,
                    Some(Acme {
                        staging: server.contains("staging"),
                        server,
                        challenge,
                    }),
                )
            } else if spec.get("ca").is_some() || spec.get("selfSigned").is_some() {
                (IssuerKind::Internal, None)
            } else {
                (IssuerKind::Unknown, None)
            };
            Some(Issuer {
                name,
                kind,
                ready: ready(item),
                authority: None,
                authority_error: None,
                acme,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The certificates of cert-manager's `Certificate` list.
#[must_use]
pub fn parse_certificates(items: &[Value]) -> Vec<Issued> {
    let strings = |item: &Value, pointer: &str| -> Vec<String> {
        item.pointer(pointer)
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out: Vec<Issued> = items
        .iter()
        .filter_map(|item| {
            let mut hosts = strings(item, "/spec/dnsNames");
            hosts.extend(strings(item, "/spec/ipAddresses"));
            Some(Issued {
                name: text(item, "/metadata/name")?,
                scope: text(item, "/metadata/namespace"),
                hosts,
                issuer: text(item, "/spec/issuerRef/name").unwrap_or_default(),
                not_after: text(item, "/status/notAfter").and_then(|t| time::unix(&t)),
                renew_at: text(item, "/status/renewalTime").and_then(|t| time::unix(&t)),
                ready: ready(item),
            })
        })
        .collect();
    out.sort_by(|a, b| a.not_after.cmp(&b.not_after).then(a.name.cmp(&b.name)));
    out
}

#[async_trait]
impl CertificateIssuer for CertManager {
    async fn view(&self) -> ProviderResult<IssuerView> {
        let (cluster_issuers, issuers, certificates) = tokio::join!(
            self.cluster.list("/apis/cert-manager.io/v1/clusterissuers"),
            self.cluster.list("/apis/cert-manager.io/v1/issuers"),
            self.cluster.list("/apis/cert-manager.io/v1/certificates"),
        );
        let mut items = cluster_issuers?;
        // Namespaced issuers may be forbidden while cluster issuers are not.
        items.extend(issuers.unwrap_or_default());
        let mut list = parse_issuers(&items);
        if let Some(found) = self.authority().await {
            for issuer in list.iter_mut().filter(|i| i.kind == IssuerKind::Internal) {
                match &found {
                    Ok(authority) => issuer.authority = Some(authority.clone()),
                    Err(error) => issuer.authority_error = Some(error.clone()),
                }
            }
        }
        Ok(IssuerView {
            issuers: list,
            issued: parse_certificates(&certificates?),
        })
    }
}

/// An internal authority kept as files: its certificate, and a directory of
/// the certificates it issued (PEM, public parts only).
pub struct CertificateFiles {
    name: String,
    authority: PathBuf,
    issued: Option<PathBuf>,
}

impl CertificateFiles {
    /// The authority in `authority`, and what it issued in `issued`.
    #[must_use]
    pub fn new(name: &str, authority: PathBuf, issued: Option<PathBuf>) -> CertificateFiles {
        CertificateFiles {
            name: name.to_string(),
            authority,
            issued,
        }
    }
}

#[async_trait]
impl CertificateIssuer for CertificateFiles {
    async fn view(&self) -> ProviderResult<IssuerView> {
        let (authority, authority_error) = match authority_from_file(&self.authority) {
            Ok(found) => (Some(found), None),
            Err(error) => (None, Some(error)),
        };
        let mut issued = Vec::new();
        if let Some(dir) = &self.issued {
            let entries = std::fs::read_dir(dir)
                .map_err(|e| ProviderError::Unreachable(format!("{}: {e}", dir.display())))?;
            let mut paths: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    matches!(
                        path.extension().and_then(|e| e.to_str()),
                        Some("pem" | "crt" | "cer")
                    )
                })
                .collect();
            paths.sort();
            for path in paths.into_iter().take(500) {
                // A file with a key is skipped and its content dropped.
                let Ok(bytes) = read_certificate_file(&path) else {
                    continue;
                };
                let Some(der) = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(paapeos_core::exposure::certs::der_of)
                else {
                    continue;
                };
                let Ok(described) = describe(&der) else {
                    continue;
                };
                if authority_of(&der).is_ok_and(|a| {
                    authority
                        .as_ref()
                        .is_some_and(|own| own.fingerprint == a.fingerprint)
                }) {
                    continue;
                }
                issued.push(Issued {
                    name: path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_string(),
                    scope: None,
                    hosts: described.names,
                    issuer: self.name.clone(),
                    not_after: described.not_after,
                    renew_at: None,
                    ready: None,
                });
            }
        }
        Ok(IssuerView {
            issuers: vec![Issuer {
                name: self.name.clone(),
                kind: IssuerKind::Internal,
                ready: None,
                authority,
                authority_error,
                acme: None,
            }],
            issued,
        })
    }
}
