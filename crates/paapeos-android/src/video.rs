//! Links to videos, handed to the application a person installed for them
//! (ADR 54). This file is the adapter for `NewPipe`: its package ids and the
//! links it takes, read from the manifest of its version 0.29.3.
//!
//! The client only starts it. Whether the video plays, that application says.

use crate::intent::{Intent, Target};
use paapeos_client::Url;
use paapeos_core::service::{Capability, ServiceStatus};

/// The application's package ids, in the order they are tried: today's, and
/// the one its project names for a later version. The client's manifest lists
/// the same ones under `<queries>`.
pub const PACKAGES: [&str; 2] = ["org.schabi.newpipe", "net.newpipe.app"];

/// The hosts whose pages are under [`PATHS`].
const HOSTS: [&str; 4] = [
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
];

/// What the application takes on [`HOSTS`]; it leaves any other page, such as
/// the front one, to the browser.
const PATHS: [&str; 11] = [
    "/watch",
    "/shorts/",
    "/live/",
    "/embed/",
    "/v/",
    "/attribution_link",
    "/playlist",
    "/channel/",
    "/user/",
    "/c/",
    "/@",
];

/// The host of short links, where every path is a video.
const SHORT: &str = "youtu.be";

/// Whether the server hands video links over: one of its services says so.
#[must_use]
pub fn declared(services: &[ServiceStatus]) -> bool {
    services.iter().any(|status| {
        status
            .service
            .capabilities
            .contains(&Capability::VideoLinks)
    })
}

/// Whether the application takes `address`.
///
/// # Examples
///
/// ```
/// use paapeos_android::video::takes;
///
/// let takes = |address: &str| takes(&address.parse().unwrap());
/// assert!(takes("https://www.youtube.com/watch?v=abc"));
/// assert!(!takes("https://www.youtube.com.example.org/watch?v=abc"));
/// ```
#[must_use]
pub fn takes(address: &Url) -> bool {
    if !matches!(address.scheme(), "http" | "https") || address.port().is_some() {
        return false;
    }
    match address.host_str() {
        Some(SHORT) => address.path() != "/",
        Some(host) => {
            HOSTS.contains(&host) && PATHS.iter().any(|path| address.path().starts_with(path))
        }
        None => false,
    }
}

/// What to start for the video at `address`: each is tried until one is
/// installed.
#[must_use]
pub fn intents(address: &Url) -> Vec<Intent> {
    PACKAGES
        .iter()
        .map(|package| Intent::view(address.clone(), Target::Package(package)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_applications_own_links_are_handed_to_it() {
        for address in [
            "https://www.youtube.com/watch?v=abc&t=10",
            "http://youtube.com/watch?v=abc",
            "https://M.YouTube.com/shorts/abc",
            "https://music.youtube.com/playlist?list=abc",
            "https://www.youtube.com/@somebody",
            "https://www.youtube.com/channel/abc",
            "https://youtu.be/abc?t=10",
        ] {
            assert!(takes(&address.parse().unwrap()), "{address}");
        }
        for address in [
            // Look-alikes.
            "https://www.youtube.com.example.org/watch?v=abc",
            "https://notyoutube.com/watch?v=abc",
            "https://www.youtube.example/watch?v=abc",
            "https://example.org/https://www.youtube.com/watch?v=abc",
            "https://example.org/watch?v=abc#www.youtube.com",
            "https://y\u{043e}utube.com/watch?v=abc",
            "https://www.youtube.com./watch?v=abc",
            "https://www.youtube.com:8443/watch?v=abc",
            // Pages the application does not take.
            "https://www.youtube.com/",
            "https://www.youtube.com/feed/subscriptions",
            "https://studio.youtube.com/watch?v=abc",
            "https://youtu.be/",
            // Other schemes.
            "ftp://www.youtube.com/watch?v=abc",
            "vnd.youtube:abc",
            "intent://www.youtube.com/watch?v=abc",
            "mailto:watch@youtube.com",
        ] {
            assert!(!takes(&address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn a_video_is_viewed_in_each_known_package_and_in_no_other() {
        let address: Url = "https://youtu.be/abc".parse().unwrap();
        let intents = intents(&address);
        assert_eq!(
            intents.iter().map(|i| i.target).collect::<Vec<_>>(),
            [
                Target::Package("org.schabi.newpipe"),
                Target::Package("net.newpipe.app")
            ]
        );
        for intent in intents {
            assert_eq!(intent.address.as_ref(), Some(&address));
            assert!(intent.extras.is_empty());
        }
    }
}
