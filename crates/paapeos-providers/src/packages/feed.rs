//! A `NuGet` feed, which is what Chocolatey installs from (ADR 91), anywhere.
//!
//! [Version 3](https://learn.microsoft.com/en-us/nuget/api/overview) is JSON
//! under a service index, an address that ends in `.json`. Version 2 is `OData`
//! in XML, and the only one the public Chocolatey feed speaks. The first says
//! no size: the address of the file does.

use super::{lines, names, read_only, Whereabouts, AT_ONCE};
use crate::http::{answer, json, send, status_error};
use data_encoding::{BASE64, HEXLOWER};
use futures::{StreamExt, TryStreamExt};
use paapeos_core::config::ServiceEntry;
use paapeos_core::packages::{
    Contents, Held, Limits, Lists, Offer, PackageKind, PackageRef, PackageRepository, Page, Part,
    PartRole, Sum, Way,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::header::CONTENT_LENGTH;
use reqwest::{Client, RequestBuilder, Url};
use serde::Deserialize;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Things asked a page.
const PAGE_SIZE: usize = 100;
/// Most pages of one name's versions.
const PAGES_MAX: usize = 20;
/// The longest page read.
const ANSWER_MAX: usize = 8 * 1024 * 1024;
/// How long the service index is not asked again: every size needs it.
const INDEX_KEPT: Duration = Duration::from_secs(600);
const WHAT: &str = "package feed";

/// A `NuGet` feed.
pub struct Feed {
    client: Client,
    at: Whereabouts,
    username: Option<String>,
    token_file: Option<PathBuf>,
    /// The names of `options.names`, when they are given.
    names: Option<Vec<String>>,
    /// The service index of version 3, and when it was read.
    index: Mutex<Option<(Instant, Arc<Services>)>>,
}

/// The addresses of a service index this build uses.
struct Services {
    /// What searches the feed.
    search: Option<Url>,
    /// Under what each version is a file.
    files: Url,
}

#[derive(Deserialize)]
struct Index {
    resources: Vec<Resource>,
}

#[derive(Deserialize)]
struct Resource {
    #[serde(rename = "@id")]
    id: String,
    #[serde(rename = "@type")]
    kind: String,
}

#[derive(Deserialize)]
struct Found {
    #[serde(rename = "totalHits", default)]
    total: usize,
    data: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    #[serde(default)]
    versions: Vec<Version>,
    version: String,
}

#[derive(Deserialize)]
struct Version {
    version: String,
}

#[derive(Deserialize)]
struct Versions {
    versions: Vec<String>,
}

/// One entry of version 2.
#[derive(Debug, Default, PartialEq, Eq)]
struct Entry {
    id: String,
    version: String,
    size: Option<u64>,
    sum: Option<Sum>,
    published: Option<String>,
}

fn invalid(what: impl std::fmt::Display) -> ProviderError {
    ProviderError::Invalid(format!("{WHAT}: {what}"))
}

/// The entries of an answer of version 2, and whether another page follows.
fn entries(text: &str) -> ProviderResult<(Vec<Entry>, bool)> {
    let document = roxmltree::Document::parse(text).map_err(|_| invalid("not a feed"))?;
    let root = document.root_element();
    let is = |node: &roxmltree::Node<'_, '_>, name: &str| node.tag_name().name() == name;
    let more = root
        .children()
        .any(|node| is(&node, "link") && node.attribute("rel") == Some("next"));
    // Asked for one version, the answer is the entry itself.
    let read = root
        .descendants()
        .filter(|node| is(node, "entry"))
        .map(|entry| {
            let property = |name: &str| {
                entry
                    .descendants()
                    .find(|node| is(node, name))
                    .and_then(|node| node.text())
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_string)
            };
            let title = entry.children().find(|node| is(node, "title"));
            let title = title.and_then(|node| node.text()).map(str::to_string);
            let algorithm = property("PackageHashAlgorithm").unwrap_or_default();
            let sum = property("PackageHash")
                .and_then(|hash| BASE64.decode(hash.as_bytes()).ok())
                .and_then(|bytes| {
                    let kind = algorithm.to_ascii_lowercase();
                    format!("{kind}:{}", HEXLOWER.encode(&bytes)).parse().ok()
                });
            Entry {
                id: property("Id").or(title).unwrap_or_default(),
                version: property("Version").unwrap_or_default(),
                size: property("PackageSize").and_then(|size| size.parse().ok()),
                sum,
                published: property("Published").and_then(|text| moment(&text)),
            }
        })
        .filter(|entry| !entry.id.is_empty() && !entry.version.is_empty())
        .collect();
    Ok((read, more))
}

/// A moment of version 2 as RFC 3339. It has no zone, and is in UTC; the year
/// 1900 stands for "not listed", which is no moment.
fn moment(text: &str) -> Option<String> {
    if text.starts_with("1900-") {
        return None;
    }
    // A day alone is a day: what is no moment is not said to be one.
    if text.len() < 19 {
        return None;
    }
    let zoned = text.ends_with('Z') || text.get(19..).is_some_and(|rest| rest.contains(['+', '-']));
    Some(if zoned {
        text.to_string()
    } else {
        format!("{text}Z")
    })
}

/// A version as the address of its file has it: without what comes after a
/// `+`, in lower case.
fn in_address(version: &str) -> String {
    let bare = version.split_once('+').map_or(version, |(bare, _)| bare);
    bare.to_lowercase()
}

impl Feed {
    /// The feed `entry` describes.
    ///
    /// # Errors
    ///
    /// The setting that is wrong, in a sentence.
    pub fn new(client: Client, entry: &ServiceEntry) -> Result<Feed, String> {
        let at = Whereabouts::of(entry, entry.url.as_deref().unwrap_or_default())?;
        let username = entry.string("username").map_err(|e| e.to_string())?;
        if entry.token_file.is_some() && username.is_none() {
            return Err(
                "options.username, whose password or token is in token_file, is required".into(),
            );
        }
        Ok(Feed {
            client,
            at,
            username,
            token_file: entry.token_file.clone(),
            names: names(entry, "names", PackageKind::Nupkg)?,
            index: Mutex::default(),
        })
    }

    /// Whether it speaks version 3.
    fn is_v3(&self) -> bool {
        self.at.asked.path().ends_with(".json")
    }

    /// `request`, with the credential.
    async fn signed(&self, request: RequestBuilder) -> ProviderResult<RequestBuilder> {
        Ok(match (&self.username, &self.token_file) {
            (Some(user), Some(file)) => {
                let secret = crate::http::secret(file, "package feed").await?;
                request.basic_auth(user, Some(secret))
            }
            _ => request,
        })
    }

    /// The credential goes to the host of the feed and to no other, which its
    /// index may name.
    async fn at_home(&self, request: RequestBuilder, url: &Url) -> ProviderResult<RequestBuilder> {
        if crate::http::redirect_allowed(&self.at.asked, url) {
            self.signed(request).await
        } else {
            Ok(request)
        }
    }

    async fn services(&self) -> ProviderResult<Arc<Services>> {
        let kept = self
            .index
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((read, services)) = kept {
            if read.elapsed() < INDEX_KEPT {
                return Ok(services);
            }
        }
        let request = self.signed(self.client.get(self.at.asked.clone())).await?;
        let index: Index = serde_json::from_value(json(request, WHAT).await?)
            .map_err(|_| invalid("not a service index"))?;
        let of = |kind: &str| {
            index
                .resources
                .iter()
                .find(|one| one.kind == kind || one.kind.starts_with(&format!("{kind}/")))
                .and_then(|one| Url::parse(&format!("{}/", one.id.trim_end_matches('/'))).ok())
                .filter(|url| matches!(url.scheme(), "http" | "https"))
        };
        let files = of("PackageBaseAddress")
            .ok_or_else(|| invalid("its index names no address for the files"))?;
        let services = Arc::new(Services {
            search: of("SearchQueryService"),
            files,
        });
        *self.index.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((Instant::now(), services.clone()));
        Ok(services)
    }

    /// Every version of `name` in a feed of version 3.
    async fn versions(&self, services: &Services, name: &str) -> ProviderResult<Vec<Entry>> {
        let url = services
            .files
            .join(&format!("{}/index.json", name.to_lowercase()))
            .map_err(|_| invalid("a name that is no address"))?;
        let request = self.at_home(self.client.get(url.clone()), &url).await?;
        let body = json(request, WHAT).await.map_err(|error| match error {
            ProviderError::NotFound(_) => {
                ProviderError::NotFound(format!("{WHAT}: {name} is not there"))
            }
            error => error,
        })?;
        let read: Versions =
            serde_json::from_value(body).map_err(|_| invalid("not a list of versions"))?;
        let entry = |version| Entry {
            id: name.to_string(),
            version,
            ..Entry::default()
        };
        Ok(read.versions.into_iter().map(entry).collect())
    }

    /// A page of a feed of version 2: `path` under its address.
    async fn page(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> ProviderResult<(Vec<Entry>, bool)> {
        let base = crate::http::base(self.at.asked.as_str());
        let request = self.client.get(format!("{base}/{path}")).query(query);
        let response = send(self.signed(request).await?, WHAT).await?;
        let body = crate::http::capped_body(response, WHAT, ANSWER_MAX).await?;
        entries(std::str::from_utf8(&body).map_err(|_| invalid("not text"))?)
    }

    /// Every version of `name` in a feed of version 2.
    async fn versions_v2(&self, name: &str) -> ProviderResult<Vec<Entry>> {
        let mut all = Vec::new();
        for _ in 0..PAGES_MAX {
            let query = [
                ("id", format!("'{name}'")),
                ("$skip", all.len().to_string()),
                ("$top", PAGE_SIZE.to_string()),
            ];
            let (page, more) = self.page("FindPackagesById()", &query).await?;
            let last = page.is_empty() || (!more && page.len() < PAGE_SIZE);
            all.extend(page);
            if last {
                break;
            }
        }
        Ok(all)
    }

    /// Every version of each of `names`, in their order; of version 3 with its
    /// `services`.
    async fn of_names(
        &self,
        services: Option<&Services>,
        names: Vec<String>,
    ) -> ProviderResult<Vec<Entry>> {
        let each = names.into_iter().map(|name| async move {
            match services {
                Some(services) => self.versions(services, &name).await,
                None => self.versions_v2(&name).await,
            }
        });
        let each: Vec<Vec<Entry>> = futures::stream::iter(each)
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        Ok(each.into_iter().flatten().collect())
    }

    /// A page of everything the feed holds, from the `skip`th on, and from
    /// where the next one is.
    async fn everything(&self, skip: usize) -> ProviderResult<(Vec<Entry>, Option<usize>)> {
        if !self.is_v3() {
            let query = [("$skip", skip.to_string()), ("$top", PAGE_SIZE.to_string())];
            let (page, more) = self.page("Packages()", &query).await?;
            let next = skip + page.len();
            let on = !page.is_empty() && (more || page.len() >= PAGE_SIZE);
            // Some feeds list every version here, and some only the last of
            // each name: the versions are asked of each name.
            let mut names: Vec<String> = page.into_iter().map(|entry| entry.id).collect();
            names.sort_unstable();
            names.dedup();
            return Ok((self.of_names(None, names).await?, on.then_some(next)));
        }
        let services = self.services().await?;
        let search = services.search.clone().ok_or_else(|| {
            ProviderError::Unsupported(format!(
                "{WHAT}: it has no search, so options.names must name the packages"
            ))
        })?;
        // The slash that was put after it is no part of its address.
        let mut url = search;
        let path = url.path().trim_end_matches('/').to_string();
        url.set_path(&path);
        let request = self.client.get(url.clone()).query(&[
            ("q", String::new()),
            ("skip", skip.to_string()),
            ("take", PAGE_SIZE.to_string()),
            ("prerelease", "true".to_string()),
            ("semVerLevel", "2.0.0".to_string()),
        ]);
        let request = self.at_home(request, &url).await?;
        let found: Found = serde_json::from_value(json(request, WHAT).await?)
            .map_err(|_| invalid("not an answer of a search"))?;
        let next = skip + found.data.len();
        let on = !found.data.is_empty() && next < found.total;
        let page = found.data.into_iter().flat_map(|package| {
            let mut versions: Vec<String> = package
                .versions
                .into_iter()
                .map(|one| one.version)
                .collect();
            if versions.is_empty() {
                versions.push(package.version);
            }
            versions.into_iter().map(move |version| Entry {
                id: package.id.clone(),
                version,
                ..Entry::default()
            })
        });
        Ok((page.collect(), on.then_some(next)))
    }

    /// The size the address of a file of version 3 says, without the file.
    async fn size(&self, url: Url) -> ProviderResult<Option<u64>> {
        let request = self.at_home(self.client.head(url.clone()), &url).await?;
        let mut response = answer(request, WHAT).await?;
        // Some answer only who asks for the file: it says its size before its
        // bytes, which are left there.
        if response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            let request = self.at_home(self.client.get(url.clone()), &url).await?;
            response = answer(request, WHAT).await?;
        }
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(WHAT, status.as_u16()));
        }
        let length = response.headers().get(CONTENT_LENGTH);
        let length = length.and_then(|value| value.to_str().ok());
        Ok(length
            .and_then(|value| value.parse().ok())
            .filter(|size| *size > 0))
    }
}

#[paapeos_core::async_trait]
impl PackageRepository for Feed {
    fn address(&self) -> String {
        crate::http::base(self.at.public.as_str())
    }

    async fn resolved(&self) -> Vec<IpAddr> {
        self.at.resolved().await
    }

    fn limits(&self) -> Limits {
        self.at.limits
    }

    async fn offers(&self) -> ProviderResult<Vec<Offer>> {
        let lists = match self.names {
            Some(_) => Lists::Named,
            None => Lists::All,
        };
        Ok(vec![read_only(PackageKind::Nupkg, lists)])
    }

    async fn list(&self, kind: PackageKind, after: Option<&str>) -> ProviderResult<Page> {
        if kind != PackageKind::Nupkg {
            return Err(ProviderError::Unsupported(
                "a package feed keeps packages of NuGet".into(),
            ));
        }
        let (found, next) = if let Some(names) = &self.names {
            let services = if self.is_v3() {
                Some(self.services().await?)
            } else {
                None
            };
            let services = services.as_deref();
            (self.of_names(services, names.clone()).await?, None)
        } else {
            let skip = after.and_then(|skip| skip.parse().ok()).unwrap_or(0);
            self.everything(skip).await?
        };
        let count = found.len();
        let held: Vec<Held> = found
            .into_iter()
            .filter_map(|entry| {
                let package = PackageRef::new(kind, &self.at.id, entry.id, entry.version).ok()?;
                Some(Held {
                    package,
                    sent_at: entry.published,
                    sent_by: None,
                    url: None,
                })
            })
            .collect();
        Ok(Page {
            left_out: (count - held.len()) as u64,
            held,
            next: next.map(|skip| skip.to_string()),
        })
    }

    async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents> {
        let (name, version) = (package.name(), package.version());
        let (size, sum) = if self.is_v3() {
            let (name, version) = (name.to_lowercase(), in_address(version));
            let url = self
                .services()
                .await?
                .files
                .join(&format!("{name}/{version}/{name}.{version}.nupkg"))
                .map_err(|_| invalid("a name that is no address"))?;
            (self.size(url).await?, None)
        } else {
            let path = format!("Packages(Id='{name}',Version='{version}')");
            let (found, _) = self.page(&path, &[]).await?;
            let entry = found.into_iter().next().ok_or_else(|| {
                ProviderError::NotFound(format!("{WHAT}: {name} {version} is not there"))
            })?;
            (entry.size, entry.sum)
        };
        Ok(Contents {
            parts: vec![Part {
                role: PartRole::File,
                sum,
                size,
                media_type: None,
                file: Some(format!("{name}.{version}.nupkg")),
            }],
            platforms: Vec::new(),
        })
    }

    async fn ways(
        &self,
        _kind: PackageKind,
        package: Option<&PackageRef>,
    ) -> ProviderResult<Vec<Way>> {
        let feed = crate::http::base(self.at.public.as_str());
        // The .NET command reads version 3; version 2 only of old.
        let dotnet = self.is_v3().then_some(feed.as_str());
        Ok(lines::nuget(&self.at, &feed, dotnet, package))
    }
}

#[cfg(test)]
mod tests;
