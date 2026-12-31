//! Where a link of the client goes, by the desktop client's rules
//! ([`paapeos_desktop::links`]): a page under a declared service opens in the
//! service's screen, a path of the server in the shell, any other web or mail
//! address in the system, and everything else nowhere. Two kinds of link go
//! to an application of their own: a video, when the server says so
//! ([`crate::video`]), and the server's page that plays a gaming computer
//! ([`crate::streaming`]).
//!
//! Android's web view knows whether a gesture started a navigation, but `wry`
//! hands the program the address alone, as `WebKit` does to the desktop client.
//! So the shell's screen opens things out at the desktop's bounded pace, and a
//! service's screen never does.

use crate::streaming::{self, Asked};
use crate::video;
use paapeos_client::Url;
use paapeos_core::model::App;
use paapeos_core::service::ServiceStatus;
use paapeos_desktop::links::{self, Ask, Declared, DeclaredApp, Destination, Gesture, Pace};
use std::time::Duration;

/// How long what the server declares is used before it is read again.
pub const LIST_LASTS: Duration = Duration::from_secs(30);

/// The paths of the shell's origin that this client answers itself, for a page
/// that asks what a web view cannot do. Nothing is served there.
///
/// Shares what follows `#text=` through the system's own sheet: after the mark
/// it is in no request.
pub const SHARE: &str = "/shell/client/share";
/// Writes the code that was copied in the field of the page.
pub const PASTE: &str = "/shell/client/paste";
/// Said to every page before its own scripts, so that one asks for those two
/// only where they are answered (`gate.js`).
pub const DOES: &str = "window.paapeosClient=['share','paste'];";
/// The most characters that are shared for a page.
const SHARED_MOST: usize = 4096;
/// The page of two-step verification, where an authenticator app is asked for.
const SECOND_FACTOR: &str = "/second-factor";

/// What the server listed: its services and its web apps.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    /// `GET /api/v1/services`.
    pub services: Vec<ServiceStatus>,
    /// `GET /api/v1/apps`.
    pub apps: Vec<App>,
}

/// The page a link is followed on.
#[derive(Debug, Clone, Copy)]
pub enum View<'a> {
    /// One of the client's own, before the shell opens or over it.
    Own {
        /// The private origin of the shell that is open, if one is.
        shell: Option<&'a Url>,
    },
    /// The shell of `server`, drawn from the origin `local`.
    Shell {
        /// The server's address.
        server: &'a Url,
        /// The shell's private origin on this device.
        local: &'a Url,
    },
}

/// What the client does with an address its screen is asked to show.
// A step is decided and used at once, never kept: its size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Show it where it was asked.
    Stay,
    /// Neither show it nor open it anywhere.
    Refuse,
    /// Show this address of the shell instead.
    Load(Url),
    /// Open it in the screen of a declared service.
    Service {
        /// The service.
        app: DeclaredApp,
        /// The address to open.
        address: Url,
    },
    /// Hand it to the system: its browser or its mail program.
    System(Url),
    /// Hand this key to the authenticator app; the page is told when there is
    /// none.
    Authenticator(Url),
    /// Share this text through the system's own sheet.
    Share(String),
    /// Write the code that was copied in the page.
    Paste,
    /// Hand it to the application for videos, or else to the system.
    Video(Url),
    /// Play a gaming computer in the application for its stream.
    Play(Asked),
    /// Download the file at this path of the server, with the client's own
    /// credential: no other application is given it.
    Download(String),
    /// Sign this device out, once the person confirms it.
    SignOut,
    /// Ask for another server's address.
    ChangeServer,
    /// The shell asked for a service the server does not declare.
    Undeclared,
    /// Only what the server declares can tell: read it and decide again.
    Ask,
}

/// The desktop client's pace of openings: more than a person taps, fewer than
/// a page that opens them in a loop.
#[must_use]
pub fn pace() -> Pace {
    Pace::new(5, Duration::from_secs(10))
}

/// The read of what the server declares, for the links that wait for it
/// ([`Step::Ask`]): one at a time, whatever a page asks for meanwhile. The
/// newest address is the one followed when the list arrives.
///
/// # Examples
///
/// ```
/// use paapeos_android::links::Reading;
///
/// let mut reading = Reading::default();
/// assert!(reading.wants("https://one.example.org/".into()));
/// assert!(!reading.wants("https://two.example.org/".into()));
/// assert_eq!(reading.ended().as_deref(), Some("https://two.example.org/"));
/// ```
#[derive(Debug, Default)]
pub struct Reading(Option<String>);

impl Reading {
    /// `address` needs the list. Returns whether to read it now: not while
    /// one read is under way.
    #[must_use]
    pub fn wants(&mut self, address: String) -> bool {
        self.0.replace(address).is_none()
    }

    /// The read ended, well or not. Returns the address that waited for it;
    /// the next one that needs the list reads it again.
    pub fn ended(&mut self) -> Option<String> {
        self.0.take()
    }
}

/// What to do with `address`, followed on `view`. `listing` is what the
/// server declares, when it is at hand: [`Step::Ask`] says it is needed.
///
/// The shell names a service by `/service/{id}` on its own origin. The
/// client's own pages have one link, where the code is approved, and it opens
/// in the browser. The shell takes the place of any of them, also of one that
/// came to the screen after the client asked for the shell: the web view asks
/// this of what the client itself loads too.
///
/// # Examples
///
/// ```
/// use paapeos_android::links::{decide, Step, View};
///
/// let own = View::Own { shell: None };
/// let approval = "https://paapeos.homelab.example/device?code=BCDF-GHJK";
/// assert!(matches!(decide(approval, own, None), Step::System(_)));
/// assert_eq!(decide("file:///etc/passwd", own, None), Step::Refuse);
/// ```
#[must_use]
pub fn decide(address: &str, view: View<'_>, listing: Option<&Listing>) -> Step {
    let (server, local) = match view {
        View::Shell { server, local } => (server, local),
        View::Own { shell } => return from_own_page(address, shell),
    };
    if let Ok(url) = Url::parse(address.trim()) {
        // The store of the system, searched, from a page of the shell alone.
        if url.scheme() == "market" && url.host_str() == Some("search") {
            return Step::System(url);
        }
        if is_shell(&url, local) {
            match url.path() {
                SHARE => return shared(url).map_or(Step::Refuse, Step::Share),
                PASTE => return Step::Paste,
                _ => {}
            }
            return match url.path().strip_prefix("/service/") {
                Some(rest) => named(
                    rest.split('/').next().unwrap_or_default(),
                    server,
                    local,
                    listing,
                ),
                None => match links::decide(address, server, local, &Declared::default()) {
                    Destination::Shell(_) | Destination::Play { .. } => {
                        streaming::asked(&url).map_or(Step::Stay, Step::Play)
                    }
                    own => step(own, local),
                },
            };
        }
    }
    let declared = declared(server, listing);
    match links::decide(address, server, local, &declared) {
        // Whether a web address is a service's only the list can tell.
        Destination::Browser(url)
            if listing.is_none() && matches!(url.scheme(), "http" | "https") =>
        {
            Step::Ask
        }
        Destination::Browser(url)
            if video::takes(&url)
                && listing.is_some_and(|listing| video::declared(&listing.services)) =>
        {
            Step::Video(url)
        }
        other => step(other, local),
    }
}

/// The text that a page asks to share, as it follows the mark of `url`.
fn shared(mut url: Url) -> Option<String> {
    let said = url.fragment()?.to_owned();
    url.set_query(Some(&said));
    let text = url.query_pairs().find(|(name, _)| name == "text")?.1;
    (!text.trim().is_empty() && text.chars().count() <= SHARED_MOST).then(|| text.into_owned())
}

/// The six digits of the code in `copied`, when that is what was copied:
/// nothing else of the clipboard ever reaches a page.
#[must_use]
pub fn code_in(copied: &str) -> Option<String> {
    let bare: String = copied
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    (bare.len() == 6 && bare.bytes().all(|byte| byte.is_ascii_digit())).then_some(bare)
}

/// Whether the page at `address`, of the shell drawn from `local`, hands a key
/// to an authenticator app.
#[must_use]
pub fn asks_for_an_authenticator(address: &Url, local: &Url) -> bool {
    is_shell(address, local) && address.path() == SECOND_FACTOR
}

/// What to do with `address`, followed on a page of the client's own.
fn from_own_page(address: &str, shell: Option<&Url>) -> Step {
    match Url::parse(address.trim()) {
        Ok(url) if shell.is_some_and(|local| is_shell(&url, local)) => Step::Stay,
        Ok(url)
            if matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none() =>
        {
            Step::System(url)
        }
        _ => Step::Refuse,
    }
}

/// Whether the page at `address` is one of the shell drawn from `local`. The
/// client's own pages have no address there, so this tells the two apart when
/// Android's Back returns from one to the other.
#[must_use]
pub fn is_shell(address: &Url, local: &Url) -> bool {
    address.origin() == local.origin()
}

/// Whether the screen of `app` may show `address` itself: the desktop's rule
/// for a service's window when the engine does not say who asked, so nothing
/// leaves the service's origin.
#[must_use]
pub fn service_shows(app: &DeclaredApp, address: &str, server: &Url, local: &Url) -> bool {
    links::in_service(
        app,
        address,
        Ask::Navigation(Gesture::Unknown),
        server,
        local,
        &Declared::default(),
    ) == links::Step::Stay
}

fn declared(server: &Url, listing: Option<&Listing>) -> Declared {
    listing.map_or_else(Declared::default, |listing| {
        Declared::from_lists(server, &listing.services, &listing.apps)
    })
}

/// Whether `id` can be the id of a service in an address.
pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

/// The service the shell calls `id`: its address, decided as a link is.
fn named(id: &str, server: &Url, local: &Url, listing: Option<&Listing>) -> Step {
    if !is_id(id) {
        return Step::Refuse;
    }
    let Some(listing) = listing else {
        return Step::Ask;
    };
    let address = listing
        .services
        .iter()
        .find(|status| status.service.id == id)
        .and_then(|status| status.found.address(status.service.url.as_deref()));
    let Some(address) = address else {
        return Step::Undeclared;
    };
    match links::decide(address, server, local, &declared(server, Some(listing))) {
        // A service whose address cannot be used is as good as none.
        Destination::Refused => Step::Undeclared,
        other => step(other, local),
    }
}

fn step(destination: Destination, local: &Url) -> Step {
    match destination {
        // Written after the origin, never joined: `//host` stays a path.
        Destination::Shell(path) => Url::parse(&format!(
            "{}/{}",
            local.origin().ascii_serialization(),
            path.trim_start_matches('/')
        ))
        .map_or(Step::Refuse, |url| {
            streaming::asked(&url).map_or_else(|| Step::Load(url), Step::Play)
        }),
        // The play page, which hands over to the streaming application.
        Destination::Play { computer, app } => step(
            Destination::Shell(format!("/games/computers/{computer}/play?app={app}")),
            local,
        ),
        Destination::Download(path) => Step::Download(path),
        Destination::SignOut => Step::SignOut,
        Destination::ChangeServer => Step::ChangeServer,
        Destination::App { app, address } => Step::Service { app, address },
        Destination::Browser(url) if url.scheme() == links::AUTHENTICATOR => {
            Step::Authenticator(url)
        }
        Destination::Browser(url) => Step::System(url),
        Destination::Refused => Step::Refuse,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{AppSource, Health};
    use paapeos_core::service::{Capability, ServiceInfo};

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    fn service(id: &str, name: &str, address: Option<&str>) -> ServiceStatus {
        ServiceStatus {
            service: ServiceInfo {
                place: None,
                id: id.into(),
                name: name.into(),
                adapter: "web".into(),
                capabilities: Vec::new(),
                modules: Vec::new(),
                url: address.map(Into::into),
                runs_on: None,
                health_url: None,
                url_is_page: true,
            },
            health: Health::Up,
            found: Default::default(),
            checked_at: None,
            on_purpose: false,
        }
    }

    const SERVER: &str = "https://paapeos.homelab.example/";
    const LOCAL: &str = "http://0123456789abcdef.localhost:45678/";

    /// The services of the desktop client's own tests, and two of hosts that
    /// are written in more than one way.
    fn lab() -> Listing {
        Listing {
            services: vec![
                service(
                    "grafana",
                    "Grafana",
                    Some("https://grafana.homelab.example"),
                ),
                service("code", "Forgejo", Some("https://homelab.example/git/")),
                service("bare", "No address", None),
                service("odd", "Odd", Some("ftp://files.homelab.example")),
                service(
                    "creds",
                    "With a password",
                    Some("https://user:secret@metrics.homelab.example"),
                ),
                service("self", "paapeOS", Some(SERVER)),
                service("box", "Box", Some("http://192.0.2.10:8080/")),
                service("books", "Books", Some("https://bücher.example/")),
            ],
            apps: vec![App {
                place: None,
                name: "Media Server".into(),
                url: "http://media.homelab.example:32400/web".into(),
                category: "Media".into(),
                source: AppSource::Declared,
                health: Health::Up,
                sign_in: None,
                found: Default::default(),
                checked_at: None,
            }],
        }
    }

    fn in_shell(address: &str, listing: Option<&Listing>) -> Step {
        let (server, local) = (url(SERVER), url(LOCAL));
        let view = View::Shell {
            server: &server,
            local: &local,
        };
        decide(address, view, listing)
    }

    fn opens(address: &str) -> String {
        match in_shell(address, Some(&lab())) {
            Step::Service { app, .. } => app.name,
            Step::System(_) => "system".into(),
            Step::Load(to) => format!("shell {}", to.path()),
            Step::Refuse => "nothing".into(),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn the_desktops_table_of_addresses_is_decided_alike() {
        for (address, expected) in [
            ("https://grafana.homelab.example/d/abc?x=1", "Grafana"),
            (
                "http://media.homelab.example:32400/web/index.html",
                "Media Server",
            ),
            ("https://homelab.example/git/me/repo", "Forgejo"),
            ("https://HOMELAB.example/git", "Forgejo"),
            // Look-alikes: another path, scheme, port or host.
            ("https://homelab.example/other", "system"),
            ("https://homelab.example/gitlab", "system"),
            ("http://grafana.homelab.example/", "system"),
            ("https://grafana.homelab.example:8443/", "system"),
            ("http://media.homelab.example/web", "system"),
            (
                "https://evil.example/https://grafana.homelab.example/",
                "system",
            ),
            ("https://grafana.homelab.example.evil.example/", "system"),
            ("https://metrics.homelab.example/", "system"),
            // The same host written otherwise, and hosts that only look it.
            ("http://3221225994:8080/x", "Box"),
            ("http://192.0.2.10.:8080/x", "Box"),
            ("https://xn--bcher-kva.example/shelf", "Books"),
            ("https://bucher.example/", "system"),
            ("https://bu\u{0441}her.example/", "system"),
            ("http://192.0.2.100:8080/x", "system"),
            ("https://PAAPEOS.HomeLab.example/x", "shell /x"),
            ("https://paapeos.homelab.example./x", "system"),
            (
                "https://paapeos.homelab.example/device?code=BCDF-GHJK",
                "shell /device",
            ),
            // User names in addresses, and what is not the web or mail.
            ("https://user:pw@example.org/", "nothing"),
            ("https://user@grafana.homelab.example/", "nothing"),
            ("ftp://files.homelab.example/", "nothing"),
            ("file:///etc/passwd", "nothing"),
            ("javascript:alert(1)", "nothing"),
            ("data:text/html,x", "nothing"),
            ("intent://scan/#Intent;scheme=zxing;end", "nothing"),
            ("about:blank", "nothing"),
            ("not a url", "nothing"),
            ("mailto:someone@example.org", "system"),
        ] {
            assert_eq!(opens(address), expected, "{address}");
        }
    }

    #[test]
    fn a_video_goes_to_its_application_only_when_the_server_says_so() {
        let video = "https://www.youtube.com/watch?v=abc";
        assert_eq!(in_shell(video, None), Step::Ask);
        assert_eq!(in_shell(video, Some(&lab())), Step::System(url(video)));

        let mut declaring = lab();
        let mut entry = service("videos", "Videos", None);
        entry.service.capabilities = vec![Capability::VideoLinks];
        declaring.services.push(entry);
        assert_eq!(in_shell(video, Some(&declaring)), Step::Video(url(video)));
        for other in [
            "https://www.youtube.com.example.org/watch?v=abc",
            "https://example.org/watch?v=abc",
            "mailto:someone@example.org",
        ] {
            assert_eq!(
                in_shell(other, Some(&declaring)),
                Step::System(url(other)),
                "{other}"
            );
        }
        assert_eq!(
            in_shell("https://me@youtu.be/abc", Some(&declaring)),
            Step::Refuse
        );
        // A service the server declares at that host keeps its screen.
        declaring
            .services
            .push(service("tube", "Tube", Some("https://www.youtube.com")));
        assert!(matches!(
            in_shell(video, Some(&declaring)),
            Step::Service { .. }
        ));
    }

    #[test]
    fn only_the_servers_own_page_plays_a_computer() {
        let path = "games/computers/tower/play?app=1";
        let page = format!("{LOCAL}{path}");
        for address in [page.clone(), format!("{SERVER}{path}")] {
            match in_shell(&address, None) {
                Step::Play(asked) => {
                    assert_eq!((asked.computer.as_str(), asked.app), ("tower", Some(1)));
                    assert_eq!(asked.page, url(&page));
                }
                other => panic!("{address}: {other:?}"),
            }
        }
        let elsewhere = format!("https://example.org/{path}");
        assert_eq!(
            in_shell(&elsewhere, Some(&lab())),
            Step::System(url(&elsewhere))
        );
        assert_eq!(
            in_shell(&format!("{LOCAL}games/computers/tower/play?app=x"), None),
            Step::Stay
        );
    }

    #[test]
    fn the_shells_links_for_the_client_are_answered_by_it() {
        use paapeos_desktop::links::{CHANGE_SERVER, SIGN_OUT};
        let film = "/api/v1/files/home/content?path=films%2Fa.mkv";
        let download = format!("{film}&download=1");
        let kept = "/api/v1/tasks/4/artifacts/1/report.pdf";
        for origin in [SERVER, LOCAL] {
            let at =
                |path: &str| in_shell(&format!("{}{path}", origin.trim_end_matches('/')), None);
            assert_eq!(at(SIGN_OUT), Step::SignOut);
            assert_eq!(at(CHANGE_SERVER), Step::ChangeServer);
            assert_eq!(at(&download), Step::Download(download.clone()));
            assert_eq!(at(kept), Step::Download(kept.into()));
        }
        // A film opened in place is shown, not downloaded.
        let local = LOCAL.trim_end_matches('/');
        assert_eq!(in_shell(&format!("{local}{film}"), None), Step::Stay);
        // Another site's address like it is a link like any other.
        let elsewhere = format!("https://example.org{download}");
        assert_eq!(
            in_shell(&elsewhere, Some(&lab())),
            Step::System(url(&elsewhere))
        );
    }

    #[test]
    fn mail_carries_only_its_subject_and_body() {
        let step = in_shell("mailto:someone@example.org?attach=/x&subject=Hi", None);
        assert_eq!(
            step,
            Step::System(url("mailto:someone@example.org?subject=Hi"))
        );
    }

    /// The button "Open in the authenticator app" of two-step verification: on
    /// the telephone nobody can read the QR code of their own screen.
    #[test]
    fn a_key_goes_to_the_authenticator_app() {
        let key = "otpauth://totp/paapeOS:Ana%20Souza?secret=GEZDGNBVGY3TQOJQ&issuer=paapeOS";
        for listing in [None, Some(&lab())] {
            assert_eq!(in_shell(key, listing), Step::Authenticator(url(key)));
        }
        let own = View::Own { shell: None };
        assert_eq!(decide(key, own, None), Step::Refuse);
        let local = url(LOCAL);
        for (page, asks) in [
            (format!("{LOCAL}second-factor?next=/shell"), true),
            (format!("{LOCAL}shell"), false),
            (format!("{SERVER}second-factor"), false),
        ] {
            assert_eq!(asks_for_an_authenticator(&url(&page), &local), asks);
        }
    }

    /// Where no such app is, the page leads to the store: a search, and
    /// nothing else of it.
    #[test]
    fn the_store_opens_on_a_search_from_a_page_of_the_shell() {
        let search = "market://search?q=authenticator&c=apps";
        assert_eq!(in_shell(search, None), Step::System(url(search)));
        for other in ["market://details?id=org.example", "marketing://search?q=x"] {
            assert_eq!(in_shell(other, Some(&lab())), Step::Refuse, "{other}");
        }
        assert_eq!(
            decide(search, View::Own { shell: None }, None),
            Step::Refuse
        );
    }

    /// The recovery codes go to the place their person chooses, and the code
    /// that was copied comes from the clipboard, for a page of the shell.
    #[test]
    fn a_page_of_the_shell_shares_a_text_and_takes_the_code_that_was_copied() {
        let share = format!("{LOCAL}shell/client/share");
        let codes = format!("{share}#text=kfqz-mtrw%0Abhdn-xpvc");
        let both = Step::Share("kfqz-mtrw\nbhdn-xpvc".into());
        assert_eq!(in_shell(&codes, None), both);
        for nothing in [
            share.clone(),
            format!("{share}#text="),
            format!("{share}?text=in-a-request"),
            format!("{share}#text={}", "x".repeat(5000)),
        ] {
            assert_eq!(in_shell(&nothing, None), Step::Refuse, "{nothing}");
        }
        let paste = format!("{LOCAL}shell/client/paste");
        assert_eq!(in_shell(&paste, None), Step::Paste);
        for elsewhere in [
            format!("{SERVER}shell/client/paste"),
            "https://example.org/shell/client/paste".into(),
        ] {
            assert_ne!(in_shell(&elsewhere, Some(&lab())), Step::Paste);
        }
        for (copied, code) in [
            ("482913", Some("482913")),
            (" 482 913\n", Some("482913")),
            ("4829137", None),
            ("a password", None),
            ("", None),
        ] {
            assert_eq!(code_in(copied).as_deref(), code, "{copied}");
        }
    }

    #[test]
    fn the_shells_own_addresses_stay_and_the_servers_load_in_it() {
        let own = format!("{LOCAL}shell#settings");
        assert_eq!(in_shell(&own, None), Step::Stay);
        assert_eq!(
            in_shell("https://paapeos.homelab.example/sessions?x=1", None),
            Step::Load(url(&format!("{LOCAL}sessions?x=1")))
        );
        // A path that looks like another host stays on the shell's origin.
        assert_eq!(
            in_shell("https://paapeos.homelab.example//example.org/x", None),
            Step::Load(url(&format!("{LOCAL}example.org/x")))
        );
        // Another name under `.localhost` is not the shell's origin.
        assert_eq!(
            in_shell("http://other.localhost:45678/shell", Some(&lab())),
            Step::System(url("http://other.localhost:45678/shell"))
        );
    }

    #[test]
    fn the_list_is_asked_for_only_when_the_answer_depends_on_it() {
        for address in [
            "https://grafana.homelab.example/",
            "https://example.org/",
            &format!("{LOCAL}service/grafana"),
        ] {
            assert_eq!(in_shell(address, None), Step::Ask, "{address}");
        }
        assert_eq!(in_shell("file:///etc/passwd", None), Step::Refuse);
    }

    #[test]
    fn the_shell_names_a_service_by_its_id() {
        let listing = lab();
        let at = |rest: &str| in_shell(&format!("{LOCAL}service/{rest}"), Some(&listing));
        match at("code") {
            Step::Service { app, address } => {
                assert_eq!(app.name, "Forgejo");
                assert_eq!(address.as_str(), "https://homelab.example/git/");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(at("self"), Step::Load(url(LOCAL)));
        for unusable in ["missing", "bare", "odd", "creds"] {
            assert_eq!(at(unusable), Step::Undeclared, "{unusable}");
        }
        for bad in ["", "a%20b", "x.y", &"a".repeat(129)] {
            assert_eq!(at(bad), Step::Refuse, "{bad}");
        }
    }

    #[test]
    fn only_a_page_of_its_private_origin_is_the_shells() {
        let local = url(LOCAL);
        for page in ["shell", "sessions?x=1", "service/grafana"] {
            assert!(is_shell(&url(&format!("{LOCAL}{page}")), &local), "{page}");
        }
        for page in [
            // What Android calls a page of the client's own.
            "about:blank",
            "data:text/html,x",
            SERVER,
            "http://other.localhost:45678/shell",
            "http://0123456789abcdef.localhost:45679/shell",
        ] {
            assert!(!is_shell(&url(page), &local), "{page}");
        }
    }

    #[test]
    fn the_clients_own_pages_send_only_web_links_to_the_browser() {
        let approval = "https://paapeos.homelab.example/device?code=BCDF-GHJK";
        let own = View::Own { shell: None };
        assert_eq!(decide(approval, own, None), Step::System(url(approval)));
        for address in [
            "https://user:pw@example.org/",
            "mailto:someone@example.org",
            "javascript:alert(1)",
            "about:blank",
        ] {
            assert_eq!(decide(address, own, None), Step::Refuse, "{address}");
        }
    }

    #[test]
    fn the_shell_takes_the_place_of_a_page_of_the_clients_that_came_late() {
        let (shell, local) = (format!("{LOCAL}shell"), url(LOCAL));
        let over = View::Own {
            shell: Some(&local),
        };
        assert_eq!(decide(&shell, over, None), Step::Stay);
        // Any other address still leaves for the browser, and so does that of
        // a shell that is not open.
        let approval = "https://paapeos.homelab.example/device?code=BCDF-GHJK";
        assert_eq!(decide(approval, over, None), Step::System(url(approval)));
        let left = View::Own { shell: None };
        assert_eq!(decide(&shell, left, None), Step::System(url(&shell)));
    }

    #[test]
    fn a_services_screen_lets_nothing_leave_its_origin() {
        let (server, local) = (url(SERVER), url(LOCAL));
        let Step::Service { app, .. } = in_shell("https://grafana.homelab.example/", Some(&lab()))
        else {
            panic!("grafana is declared");
        };
        for own in ["https://grafana.homelab.example/login", "about:blank"] {
            assert!(service_shows(&app, own, &server, &local), "{own}");
        }
        for away in [
            "https://example.org/",
            "https://homelab.example/git/",
            "https://grafana.homelab.example.evil.example/",
            SERVER,
            LOCAL,
            "mailto:someone@example.org",
            "intent://x",
        ] {
            assert!(!service_shows(&app, away, &server, &local), "{away}");
        }
    }

    #[test]
    fn the_list_is_read_once_for_every_link_that_waits_for_it() {
        let mut reading = Reading::default();
        // Two links before the first answer: one read, and the newest goes.
        assert!(reading.wants("one".into()));
        assert!(!reading.wants("two".into()));
        assert_eq!(reading.ended().as_deref(), Some("two"));
        assert_eq!(reading.ended(), None);
        // A read that failed ended as well: the next link reads again.
        assert!(reading.wants("three".into()));
        let _ = reading.ended();
        assert!(reading.wants("four".into()));
    }

    #[test]
    fn openings_come_at_the_desktops_pace() {
        let start = std::time::Instant::now();
        let mut pace = pace();
        assert!((0..5).all(|_| pace.allow(start)));
        assert!(!pace.allow(start + Duration::from_secs(9)));
        assert!(pace.allow(start + Duration::from_secs(10)));
    }
}
