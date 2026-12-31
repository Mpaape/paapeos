//! The packages of one owner on a Forgejo or Gitea server (ADR 91): images,
//! Debian and RPM packages, and those of `NuGet`.
//!
//! Its own API lists them and says the size of every file. What an image is
//! made of is asked of its registry, which is at the root of the same host.

use super::{images, lines, read_only, Whereabouts};
use crate::http::{json, secret, text, HttpSettings};
use crate::oci::{Host, OciRegistry};
use paapeos_core::config::ServiceEntry;
use paapeos_core::packages::{
    plain, Contents, Held, Limits, Lists, Offer, PackageKind, PackageRef, PackageRepository, Page,
    Part, PartRole, Way,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::net::IpAddr;
use std::path::PathBuf;

/// Versions asked a page.
const PAGE_SIZE: usize = 50;

/// The options that are of the packages, and say nothing without an owner.
const OF_PACKAGES: [&str; 6] = [
    "distribution",
    "component",
    "rpm_group",
    "public_url",
    "limit_gb",
    "warn_percent",
];

const WHAT: &str = "packages of the code host";

/// The packages of one owner on a Forgejo or Gitea server.
pub struct ForgejoPackages {
    client: Client,
    at: Whereabouts,
    owner: String,
    token_file: Option<PathBuf>,
    /// The host its registry answers at.
    host: String,
    registry: OciRegistry,
    distribution: String,
    component: String,
    rpm_group: Option<String>,
}

/// The name of `kind` in the server's API.
fn type_of(kind: PackageKind) -> Option<&'static str> {
    match kind {
        PackageKind::Image => Some("container"),
        PackageKind::Deb => Some("debian"),
        PackageKind::Rpm => Some("rpm"),
        PackageKind::Nupkg => Some("nuget"),
        _ => None,
    }
}

impl ForgejoPackages {
    /// The packages of `options.packages`; `None` when the service names no
    /// owner, and then it has none.
    ///
    /// # Errors
    ///
    /// The setting that is wrong, in a sentence.
    pub fn new(
        client: Client,
        entry: &ServiceEntry,
        http: &HttpSettings,
    ) -> Result<Option<ForgejoPackages>, String> {
        let text = |key: &str| entry.string(key).map_err(|e| e.to_string());
        let Some(owner) = text("packages")? else {
            let alone = OF_PACKAGES
                .into_iter()
                .find(|key| entry.options.contains_key(*key));
            return match alone {
                Some(key) => Err(format!(
                    "options.{key} needs options.packages, the owner of the packages"
                )),
                None => Ok(None),
            };
        };
        if !PackageKind::Deb.is_name(&owner) {
            return Err("options.packages is the name of a user or an organization".into());
        }
        // One word of a path and of a source of APT.
        let word = |key: &str, default: &str| -> Result<String, String> {
            let value = text(key)?.unwrap_or_else(|| default.to_string());
            if plain(&value) && !value.contains("..") {
                Ok(value)
            } else {
                Err(format!("options.{key} has a character no source takes"))
            }
        };
        let distribution = word("distribution", "stable")?;
        let component = word("component", "main")?;
        let rpm_group = match text("rpm_group")? {
            Some(_) => Some(word("rpm_group", "")?),
            None => None,
        };
        let at = Whereabouts::of(entry, entry.url.as_deref().unwrap_or_default())?;
        let host = super::host_of(&at.asked);
        let access = Host {
            // The server tells the user of a token by the token itself.
            user: entry.token_file.is_some().then(|| "paapeos".to_string()),
            token_file: entry.token_file.clone(),
            allow_http: at.asked.scheme() == "http",
        };
        let registry = OciRegistry::one(&host, access, http).map_err(|e| e.to_string())?;
        Ok(Some(ForgejoPackages {
            client,
            at,
            owner,
            token_file: entry.token_file.clone(),
            host,
            registry,
            distribution,
            component,
            rpm_group,
        }))
    }

    async fn get(&self, path: &str) -> ProviderResult<RequestBuilder> {
        let base = crate::http::base(self.at.asked.as_str());
        let request = self
            .client
            .get(format!("{base}/api/v1/packages/{}{path}", self.owner));
        Ok(match &self.token_file {
            Some(file) => {
                let token = secret(file, "code host token").await?;
                request.header("Authorization", format!("token {token}"))
            }
            None => request,
        })
    }

    /// The name of the thing the API calls `name`: an image has its owner in
    /// it, always in lower case.
    fn named(&self, kind: PackageKind, name: &str) -> String {
        if kind == PackageKind::Image {
            format!("{}/{name}", self.owner.to_lowercase())
        } else {
            name.to_string()
        }
    }

    /// One row of the list; `None` when its name or version is none of a
    /// [`PackageRef`].
    fn held(&self, kind: PackageKind, row: &Value) -> Option<Held> {
        let name = text(row, "/name")?;
        let version = text(row, "/version")?;
        let package = PackageRef::new(kind, &self.at.id, self.named(kind, &name), version).ok()?;
        Some(Held {
            package,
            sent_at: text(row, "/created_at"),
            sent_by: text(row, "/creator/login"),
            url: text(row, "/html_url"),
        })
    }

    /// The address the devices take the packages of a `kind` from.
    fn served(&self, kind: &str) -> String {
        let base = crate::http::base(self.at.public.as_str());
        format!("{base}/api/packages/{}/{kind}", self.owner)
    }
}

/// The files of a version, as `GET .../files` answers.
fn files(kind: PackageKind, body: &Value) -> ProviderResult<Contents> {
    let list = body.as_array().ok_or_else(|| {
        ProviderError::Invalid(format!("{WHAT}: unexpected response, no file list"))
    })?;
    let mut contents = Contents::default();
    for file in list {
        let name = text(file, "/name").unwrap_or_default();
        let extension = format!(".{}", kind.slug());
        // Beside a package of NuGet is its description, a file of its own.
        let Some(stem) = name.strip_suffix(&extension) else {
            continue;
        };
        // It says `Size`, with a capital; nothing keeps it from being mended.
        let size = file.get("Size").or_else(|| file.get("size"));
        let sum = text(file, "/sha256").and_then(|digits| format!("sha256:{digits}").parse().ok());
        // `tool_1.0_amd64.deb`, `tool-1.0-1.x86_64.rpm`.
        let platform = match kind {
            PackageKind::Deb => stem.rsplit_once('_'),
            PackageKind::Rpm => stem.rsplit_once('.'),
            _ => None,
        };
        let platform = platform.map(|(_, architecture)| architecture.to_string());
        contents
            .platforms
            .extend(platform.filter(|one| !contents.platforms.contains(one)));
        let part = Part {
            role: PartRole::File,
            sum,
            size: size.and_then(Value::as_u64),
            media_type: None,
            file: Some(name),
        };
        // The same file in two distributions is there once.
        if !contents.parts.contains(&part) {
            contents.parts.push(part);
        }
    }
    Ok(contents)
}

#[paapeos_core::async_trait]
impl PackageRepository for ForgejoPackages {
    fn address(&self) -> String {
        crate::http::base(self.at.public.as_str())
    }

    fn image_host(&self) -> Option<String> {
        Some(self.at.public_host())
    }

    async fn resolved(&self) -> Vec<IpAddr> {
        self.at.resolved().await
    }

    fn limits(&self) -> Limits {
        self.at.limits
    }

    async fn offers(&self) -> ProviderResult<Vec<Offer>> {
        let offer = |kind| read_only(kind, Lists::All);
        Ok(PackageKind::ALL.into_iter().map(offer).collect())
    }

    async fn list(&self, kind: PackageKind, after: Option<&str>) -> ProviderResult<Page> {
        let kept = type_of(kind)
            .ok_or_else(|| ProviderError::Unsupported("a kind it does not keep".into()))?;
        let page: usize = after.and_then(|page| page.parse().ok()).unwrap_or(1);
        let request = self.get("").await?.query(&[
            ("type", kept.to_string()),
            ("limit", PAGE_SIZE.to_string()),
            ("page", page.to_string()),
        ]);
        let body = json(request, WHAT).await?;
        let rows = crate::http::expect(Some(&body), WHAT, "package")?;
        let held: Vec<Held> = rows.iter().filter_map(|row| self.held(kind, row)).collect();
        Ok(Page {
            left_out: (rows.len() - held.len()) as u64,
            held,
            next: (rows.len() >= PAGE_SIZE).then(|| (page + 1).to_string()),
        })
    }

    async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents> {
        let kind = package.kind();
        let kept = type_of(kind)
            .ok_or_else(|| ProviderError::Unsupported("a kind it does not keep".into()))?;
        if kind == PackageKind::Image {
            return images::contents(&self.registry, &self.host, package).await;
        }
        let part = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
        let (name, version) = (part(package.name()), part(package.version()));
        let request = self.get(&format!("/{kept}/{name}/{version}/files")).await?;
        files(kind, &json(request, WHAT).await?)
    }

    async fn ways(
        &self,
        kind: PackageKind,
        package: Option<&PackageRef>,
    ) -> ProviderResult<Vec<Way>> {
        Ok(match kind {
            PackageKind::Image => lines::images(&self.at, package),
            PackageKind::Deb => {
                let suite = lines::Suite {
                    distribution: &self.distribution,
                    component: &self.component,
                };
                lines::debian(&self.at, &self.served("debian"), &suite, package)
            }
            PackageKind::Rpm => {
                let served = self.served("rpm");
                let repo = match &self.rpm_group {
                    Some(group) => format!("{served}/{group}.repo"),
                    None => format!("{served}.repo"),
                };
                lines::rpm(&self.at, &repo, package)
            }
            PackageKind::Nupkg => {
                let feed = self.served("nuget");
                let dotnet = format!("{feed}/index.json");
                lines::nuget(&self.at, &feed, Some(&dotnet), package)
            }
            _ => Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests;
