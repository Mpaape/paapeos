//! The sites of the installed apps (ADR 92). An app whose own site a reverse
//! proxy serves behind this server's sign-in (`[forward_auth.apps]` names it
//! with `app`, ADR 85) and a link or a service declared at that same host are
//! one program. When the operator gave the link or the service a `place`,
//! that is where the program stands, and its icon opens the site. Of several
//! at that host the site is the one with the shortest path: another page of
//! the host is a link of its own, as behind any other name.
//!
//! Only the configuration is read: whether the site answers, and how its
//! sign-in stands, changes nothing of where it is.

use crate::Service;
use paapeos_core::access::Resource;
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
    /// Where its operator put it; `None` when nothing at that host was
    /// declared with a place, and then the app stands where its section does.
    pub place: Option<Shelf>,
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
            place: Some(place),
        })
    }

    /// The host of `app` alone, where nothing was declared with a place.
    #[must_use]
    pub fn unplaced(app: &str, host: &str) -> AppSite {
        AppSite {
            app: app.to_string(),
            host: host.to_string(),
            url: format!("https://{host}"),
            place: None,
        }
    }

    /// Whether `url` is an address of its host.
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

/// The path of `url`, an address of a site, without the slash at its end.
fn path_of(url: &str) -> &str {
    let at = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = at.find('/').map_or("", |slash| &at[slash..]);
    path.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/')
}

/// The installed app that `entry` names.
fn app_of(entry: &Entry) -> Option<&str> {
    match entry.resource()? {
        Resource::App(id, _) => Some(id),
        _ => None,
    }
}

impl Service {
    /// The site of each installed app that `[forward_auth.apps]` names and
    /// that this caller may open: the sign-in in front of it lets in by the
    /// same rule. Whether the app is installed is not asked.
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
            .filter(|(app, _)| self.opens_site(app))
            .map(|(app, host)| {
                let site = |(url, place): &(&str, Shelf)| AppSite::new(app, host, url, *place);
                let at_host = declared.iter().filter_map(site);
                at_host
                    .min_by_key(|site| path_of(&site.url).len())
                    .unwrap_or_else(|| AppSite::unplaced(app, host))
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
            let placed = all.filter(|site| site.place.is_some());
            placed.map(|site| (site.app, site.url)).collect()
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

    /// The sign-in in front of the site asks the rule of the app alone, so a
    /// rule of the link opens nothing: nobody is shown what refuses them.
    #[test]
    fn a_rule_of_the_link_shows_no_site_that_the_app_refuses() {
        let shop = link("Shop", "https://shop.example.org", Some(Shelf::Everyday));
        let feed = link("Feed", "https://shop.example.org/feed", None);
        let rules = format!(
            "{FILE}\n[access.links.shop]\npeople = {{ bo = \"open\", cy = \"open\" }}\n\
             [access.links.feed]\npeople = {{ bo = \"open\" }}\n"
        );
        let config = Config::from_toml(&rules).unwrap();
        let links = vec![shop, feed];
        let service = Service::new(Providers::default(), links, Duration::from_millis(50))
            .with_access(config.access.clone())
            .with_sign_in(&config.forward_auth.unwrap(), None, Vec::new());
        let service = Arc::new(service);
        // Ana may open the app, and the rule of the link does not name her.
        let expected: [(&str, &[&str]); 3] = [("ana", &[]), ("bo", &["Feed"]), ("cy", &[])];
        for (name, wanted) in expected {
            let who = Principal {
                name: name.into(),
                role: Role::Member,
            };
            let subject = paapeos_core::access::Subject::person(&who);
            let view = service.viewed(&service.visible_to(&subject));
            let links: Vec<&str> = view.declared_apps.iter().map(|l| l.name.as_str()).collect();
            assert_eq!(links, wanted, "{name}");
        }
    }

    /// Whoever no rule of the app names is refused by the sign-in in front of
    /// its site, whatever audience its manifest is for.
    #[tokio::test]
    async fn a_member_is_told_no_site_of_an_app_without_a_rule() {
        let config = Config::from_toml(FILE).unwrap();
        let links = vec![link(
            "Shop",
            "https://shop.example.org",
            Some(Shelf::Everyday),
        )];
        let service = Service::new(Providers::default(), links, Duration::from_millis(50));
        let service = service.with_sign_in(&config.forward_auth.unwrap(), None, Vec::new());
        let service = Arc::new(service);
        assert_eq!(service.app_sites().len(), 2);
        let who = Principal {
            name: "ana".into(),
            role: Role::Member,
        };
        let subject = paapeos_core::access::Subject::person(&who);
        let view = service.viewed(&service.visible_to(&subject));
        assert!(view.app_sites().is_empty());
        assert!(view.declared_apps.is_empty());
        // Nor how its sign-in stands, which names its host.
        assert_eq!(service.sign_ins().await.len(), 3);
        assert_eq!(view.sign_ins().await, Vec::new());
    }

    /// Behind one name a proxy keeps many pages: the app is the shortest, in
    /// whatever order they were declared.
    #[test]
    fn of_several_pages_at_one_host_the_app_is_the_first_of_them() {
        let admin = link(
            "Shop tools",
            "https://shop.example.org/admin",
            Some(Shelf::Tools),
        );
        let front = link("Shop", "https://shop.example.org/", Some(Shelf::Everyday));
        for links in [
            vec![admin.clone(), front.clone()],
            vec![front.clone(), admin.clone()],
        ] {
            let sites = lab(links).app_sites();
            let shop = sites.iter().find(|site| site.app == "shop").unwrap();
            assert_eq!(shop.place, Some(Shelf::Everyday));
            assert_eq!(shop.url, "https://shop.example.org/");
        }
        let sites = lab(vec![admin]).app_sites();
        let of = |app: &str| sites.iter().find(|site| site.app == app).unwrap();
        assert_eq!(of("shop").place, Some(Shelf::Tools));
        assert_eq!(
            *of("board"),
            AppSite::unplaced("board", "board.example.org")
        );
    }
}
