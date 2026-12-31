//! Repositories of packages and images (ADR 91), read only: [`forgejo`] keeps
//! the four kinds, [`registry`] is any registry of the OCI distribution API,
//! and [`feed`] is any `NuGet` feed, which is what Chocolatey installs from.
//!
//! None of them takes, copies or deletes anything here yet, and each says so
//! in its [`Offer`]s.

pub mod feed;
pub mod forgejo;
pub(crate) mod images;
pub mod lines;
pub mod registry;

use paapeos_core::config::ServiceEntry;
use paapeos_core::packages::{plain, Deletion, Limits, Lists, Offer, PackageKind, WARN_PERCENT};
use reqwest::Url;
use std::net::IpAddr;

/// How many requests go to one repository at the same time.
const AT_ONCE: usize = 4;

/// Where a repository is: for this server, and for the devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Whereabouts {
    /// The id of its service, which its lines name it by.
    pub(crate) id: String,
    /// The address this server asks.
    pub(crate) asked: Url,
    /// The address the devices ask: `options.public_url`, or the same.
    pub(crate) public: Url,
    /// Whether this server signs in to it, so a device has to as well.
    pub(crate) signs_in: bool,
    /// What the settings say of its room.
    pub(crate) limits: Limits,
}

/// `text` as an address a repository may have: `http` or `https`, with a
/// host, without a credential, a query or a fragment, and made of nothing a
/// shell would read as more than text.
fn address(text: &str, what: &str) -> Result<Url, String> {
    let url = Url::parse(text).map_err(|_| format!("{what} is not an address"))?;
    let web = matches!(url.scheme(), "http" | "https") && url.has_host();
    let bare = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    if !(web && bare && plain(url.as_str())) {
        return Err(format!(
            "{what} must be an http or https address, without a user, a query or anything a terminal would not take as it is"
        ));
    }
    Ok(url)
}

impl Whereabouts {
    /// What `entry` says, `asked` being the address when it is not written.
    ///
    /// # Errors
    ///
    /// The setting that is wrong, in a sentence.
    pub(crate) fn of(entry: &ServiceEntry, asked: &str) -> Result<Whereabouts, String> {
        let asked = address(asked, "url")?;
        let public = entry.string("public_url").map_err(|e| e.to_string())?;
        let public = match public {
            Some(public) => address(&public, "options.public_url")?,
            None => asked.clone(),
        };
        let limit = entry.whole("limit_gb").map_err(|e| e.to_string())?;
        let warn = entry.whole("warn_percent").map_err(|e| e.to_string())?;
        let warn_percent = match warn {
            None => WARN_PERCENT,
            Some(percent) => u8::try_from(percent)
                .ok()
                .filter(|percent| (1..=100).contains(percent))
                .ok_or("options.warn_percent goes from 1 to 100")?,
        };
        Ok(Whereabouts {
            id: entry.id.clone(),
            asked,
            public,
            signs_in: entry.token_file.is_some(),
            limits: Limits {
                limit_bytes: limit.map(|gb| gb.saturating_mul(1 << 30)),
                warn_percent,
            },
        })
    }

    /// The host and port of the address devices ask, as an image reference
    /// begins with.
    pub(crate) fn public_host(&self) -> String {
        host_of(&self.public)
    }

    /// Every address its name has, as this server sees it.
    pub(crate) async fn resolved(&self) -> Vec<IpAddr> {
        crate::network::resolve(&host_of(&self.asked), 443)
            .await
            .map(|found| found.addresses)
            .unwrap_or_default()
    }
}

/// `registry.example.org` or `registry.example.org:5000`.
fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// What a repository that is only read offers for `kind`.
pub(crate) fn read_only(kind: PackageKind, lists: Lists) -> Offer {
    Offer {
        kind,
        lists,
        takes: false,
        resumes: false,
        deletion: Deletion::None,
    }
}

/// The option `key` as names of `kind`, none twice; `None` when it is not
/// set.
pub(crate) fn names(
    entry: &ServiceEntry,
    key: &str,
    kind: PackageKind,
) -> Result<Option<Vec<String>>, String> {
    let Some(mut names) = entry.strings(key).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    if names.is_empty() {
        return Err(format!("options.{key} names nothing"));
    }
    if let Some(wrong) = names.iter().find(|name| !kind.is_name(name)) {
        return Err(format!("options.{key}: \"{wrong}\" is not a name"));
    }
    names.sort_unstable();
    names.dedup();
    Ok(Some(names))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(options: &str) -> ServiceEntry {
        let raw = format!(
            "[[services]]\nid = \"images\"\nadapter = \"oci\"\nurl = \"http://h\"\n[services.options]\n{options}"
        );
        let config = paapeos_core::config::Config::from_toml(&raw).expect("a valid file");
        config.services[0].clone()
    }

    #[test]
    fn the_devices_are_told_the_address_that_is_theirs() {
        let inside = "http://registry.apps.svc:5000";
        let one = Whereabouts::of(&entry(""), inside).unwrap();
        assert_eq!(one.public_host(), "registry.apps.svc:5000");
        assert_eq!(one.limits, Limits::default());
        let options =
            "public_url = \"https://images.example.org\"\nlimit_gb = 2\nwarn_percent = 70";
        let one = Whereabouts::of(&entry(options), inside).unwrap();
        assert_eq!(one.public_host(), "images.example.org");
        assert_eq!(host_of(&one.asked), "registry.apps.svc:5000");
        assert_eq!(one.limits.limit_bytes, Some(2 * 1024 * 1024 * 1024));
        assert_eq!(one.limits.warn_percent, 70);
    }

    #[test]
    fn an_address_that_cannot_stand_in_a_line_is_refused() {
        for wrong in [
            "images.example.org",
            "ftp://images.example.org",
            "https://ana:secret@images.example.org",
            "https://images.example.org/?q=1",
            "https://images.example.org/$(id)",
        ] {
            assert!(Whereabouts::of(&entry(""), wrong).is_err(), "{wrong}");
        }
        for wrong in ["warn_percent = 0", "warn_percent = 101", "limit_gb = -1"] {
            assert!(
                Whereabouts::of(&entry(wrong), "http://h").is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn only_names_are_named() {
        let of = |options: &str| names(&entry(options), "images", PackageKind::Image);
        assert_eq!(of(""), Ok(None));
        let two = of("images = [\"lab/site\", \"lab/api\", \"lab/site\"]").unwrap();
        assert_eq!(two.unwrap(), ["lab/api", "lab/site"]);
        assert!(of("images = []").is_err());
        assert!(of("images = [\"../x\"]").is_err());
    }
}
