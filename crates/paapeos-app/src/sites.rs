//! The sites of the installed apps (ADR 92). An app whose own site a reverse
//! proxy serves behind this server's sign-in (`[forward_auth.apps]` names it
//! with `app`, ADR 85) and a link or a service declared at that same host are
//! one program. When the operator gave the link or the service a `place`,
//! that is where the program stands, and its icon opens the site.
//!
//! Only the configuration is read: whether the site answers, and how its
//! sign-in stands, changes nothing of where it is.

use crate::Service;
use paapeos_core::access::{Level, Resource};
use paapeos_core::exposure::reach::own_address;
use paapeos_core::forward_auth::Entry;
use paapeos_core::shell::launcher::Shelf;

/// The site of an installed app.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AppSite {
    /// The app's id.
    pub app: String,
    /// The host that its entry in `[forward_auth.apps]` names.
    pub host: String,
    /// Where it opens: always `https` at that host.
    pub url: String,
    /// Where its operator put it.
    pub place: Shelf,
}

impl AppSite {
    /// The site of `app` at `host`, with the page and the place of the link or
    /// the service declared as `url`; `None` when that is another address.
    ///
    /// ```
    /// use paapeos_app::sites::AppSite;
    /// use paapeos_core::shell::launcher::Shelf;
    ///
    /// let host = "shop.example.org";
    /// let site = |url| AppSite::new("shop", host, url, Shelf::Everyday);
    /// assert_eq!(site("http://shop.example.org/today").unwrap().url, "https://shop.example.org/today");
    /// for other in ["https://shop.example.org:8443/", "https://shop.example.org.evil.example/", ""] {
    ///     assert_eq!(site(other), None, "{other}");
    /// }
    /// ```
    #[must_use]
    pub fn new(app: &str, host: &str, url: &str, place: Shelf) -> Option<AppSite> {
        let at = page_at(host, url)?;
        Some(AppSite {
            app: app.to_string(),
            host: host.to_string(),
            url: format!("https://{host}{at}"),
            place,
        })
    }

    /// Whether `url` is an address of it.
    #[must_use]
    pub fn is_at(&self, url: &str) -> bool {
        page_at(&self.host, url).is_some()
    }
}

/// What follows the host in `url`, when that is `host` as a reverse proxy
/// serves it. Nothing of what comes before the host is kept.
fn page_at<'a>(host: &str, url: &'a str) -> Option<&'a str> {
    let (_, rest) = url.split_once("://")?;
    if own_address(host, url).is_some() {
        return None;
    }
    let page = rest.find(['/', '?', '#']);
    Some(page.map_or("", |at| &rest[at..]))
}

/// The installed app that `entry` names.
fn app_of(entry: &Entry) -> Option<&str> {
    match entry.resource()? {
        Resource::App(id, _) => Some(id),
        _ => None,
    }
}

impl Service {
    /// The site of each installed app that has one and that this caller may
    /// open. Whether the app is installed is not asked.
    #[must_use]
    pub fn app_sites(&self) -> Vec<AppSite> {
        let whole = self.whole();
        let links = whole.declared_apps.iter();
        let links = links.filter_map(|link| Some((link.url.as_str(), link.place?)));
        let services = whole.services.iter();
        let services = services.filter_map(|one| Some((one.url.as_deref()?, one.place?)));
        let declared: Vec<(&str, Shelf)> = links.chain(services).collect();
        let entries = whole.sign_in.apps.values();
        entries
            .filter_map(|entry| Some((app_of(entry)?, entry.host.as_str())))
            .filter(|(app, _)| self.grants_app(app, Level::Open))
            .filter_map(|(app, host)| {
                let site = |(url, place): &(&str, Shelf)| AppSite::new(app, host, url, *place);
                declared.iter().find_map(site)
            })
            .collect()
    }

    /// The installed app whose site a link with a `place` at `url` is.
    pub(crate) fn app_at(&self, url: &str) -> Option<&str> {
        let entries = self.whole().sign_in.apps.values();
        entries
            .filter(|entry| page_at(&entry.host, url).is_some())
            .find_map(app_of)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_core::config::{AppEntry, Config};
    use paapeos_core::model::{Principal, Role};
    use std::sync::Arc;
    use std::time::Duration;

    const FILE: &str = r#"
        [access.apps.shop]
        people = { ana = "open" }

        [access.apps.board]
        people = { bo = "open" }

        [forward_auth.apps.shop]
        host = "shop.example.org"
        app = "shop"

        [forward_auth.apps.board]
        host = "board.example.org"
        app = "board"

        [forward_auth.apps.wiki]
        host = "wiki.example.org"
        link = "wiki"
    "#;

    fn link(name: &str, url: &str, place: Option<Shelf>) -> AppEntry {
        AppEntry {
            name: name.into(),
            url: url.into(),
            category: "apps".into(),
            place,
        }
    }

    fn lab(links: Vec<AppEntry>) -> Arc<Service> {
        let config = Config::from_toml(FILE).unwrap();
        let service = Service::new(Providers::default(), links, Duration::from_millis(50))
            .with_access(config.access.clone())
            .with_sign_in(&config.forward_auth.unwrap(), None, Vec::new());
        Arc::new(service)
    }

    #[test]
    fn a_site_is_told_to_who_may_open_its_app() {
        let service = lab(vec![
            link(
                "Shop",
                "http://shop.example.org/today",
                Some(Shelf::Everyday),
            ),
            // Without a place it says nothing, and the wiki is no app.
            link("Board", "https://board.example.org", None),
            link("Wiki", "https://wiki.example.org", Some(Shelf::Everyday)),
        ]);
        let sites = |service: &Service| -> Vec<(String, String)> {
            let all = service.app_sites().into_iter();
            all.map(|site| (site.app, site.url)).collect()
        };
        let shop = ("shop".into(), "https://shop.example.org/today".into());
        assert_eq!(sites(&service), std::slice::from_ref(&shop));
        for (name, wanted) in [("ana", vec![shop]), ("bo", vec![])] {
            let who = Principal {
                name: name.into(),
                role: Role::Member,
            };
            let subject = paapeos_core::access::Subject::person(&who);
            let view = service.viewed(&service.visible_to(&subject));
            assert_eq!(sites(&view), wanted, "{name}");
            // The link of a site is told of as its app is, and no other link.
            let links: Vec<&str> = view.declared_apps.iter().map(|l| l.name.as_str()).collect();
            let of_shop: &[&str] = if wanted.is_empty() { &[] } else { &["Shop"] };
            assert_eq!(links, of_shop, "{name}");
        }
    }
}
