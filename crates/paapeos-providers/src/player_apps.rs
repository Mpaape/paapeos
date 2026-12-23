//! The option `player_apps` of a media server's adapter: which application
//! to open on a kind of device, in place of the ones the adapter knows.

use paapeos_core::media_players::{PlayerApp, PLATFORMS};

/// The applications an adapter knows, with those of `option`
/// (`tizen=<id>,android-tv=<id>`) in the place of the ones of the platforms
/// it names.
///
/// # Errors
///
/// A sentence that says how the option is written.
pub(crate) fn player_apps(
    known: &[(&str, &str)],
    option: Option<&str>,
) -> Result<Vec<PlayerApp>, String> {
    let mut apps: Vec<PlayerApp> = Vec::new();
    for pair in option.into_iter().flat_map(|raw| raw.split(',')) {
        let (platform, id) = pair
            .split_once('=')
            .map(|(platform, id)| (platform.trim(), id.trim()))
            .filter(|(_, id)| plain(id))
            .ok_or("options.player_apps must read \"tizen=<id>,android-tv=<id>\"")?;
        if !PLATFORMS.contains(&platform) {
            return Err(format!(
                "options.player_apps knows the platforms {}",
                PLATFORMS.join(", ")
            ));
        }
        if apps.iter().any(|app| app.platform == platform) {
            return Err(format!("options.player_apps names {platform} twice"));
        }
        apps.push(app(platform, id));
    }
    for app in self::known(known) {
        if !apps.iter().any(|told| told.platform == app.platform) {
            apps.push(app);
        }
    }
    Ok(apps)
}

/// The applications an adapter knows, when nothing is told.
pub(crate) fn known(known: &[(&str, &str)]) -> Vec<PlayerApp> {
    known
        .iter()
        .map(|(platform, id)| app(platform, id))
        .collect()
}

fn app(platform: &str, id: &str) -> PlayerApp {
    PlayerApp {
        platform: platform.to_owned(),
        id: id.to_owned(),
    }
}

/// An identifier that can go in a header or an address as it is.
pub(crate) fn plain(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: [(&str, &str); 2] = [("tizen", "Known1.player"), ("webos", "known.webos")];

    #[test]
    fn the_option_replaces_the_application_of_the_platforms_it_names() {
        let ids = |option| {
            let mut apps: Vec<(String, String)> = player_apps(&KNOWN, option)
                .unwrap()
                .into_iter()
                .map(|app| (app.platform, app.id))
                .collect();
            apps.sort();
            apps
        };
        let pair = |platform: &str, id: &str| (platform.to_owned(), id.to_owned());
        assert_eq!(
            ids(None),
            [pair("tizen", "Known1.player"), pair("webos", "known.webos")]
        );
        assert_eq!(
            ids(Some("tizen=Abc123.player, desktop=player.desktop")),
            [
                pair("desktop", "player.desktop"),
                pair("tizen", "Abc123.player"),
                pair("webos", "known.webos"),
            ]
        );
    }

    #[test]
    fn an_option_that_cannot_be_read_says_how_it_is_written() {
        for bad in [
            "",
            "tizen",
            "tizen=",
            "tizen=a b",
            "roku=1",
            "tizen=a,tizen=b",
            "tizen=a,",
        ] {
            let error = player_apps(&KNOWN, Some(bad)).unwrap_err();
            assert!(error.contains("options.player_apps"), "{bad}: {error}");
        }
    }
}
