//! The applications signed in to a Jellyfin server that can be told what to
//! play, and the command that tells them.
//!
//! The command goes to the server, which hands it to the application over
//! the connection that application keeps open. Nothing but the ids of the
//! titles and the point to start from travels: the application reads the
//! film with its own sign-in.

use super::titles::ticks;
use super::{is_id, Jellyfin};
use crate::http::{describe, expect, status_error, text};
use paapeos_core::media_players::Player;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Method;
use serde_json::Value;

/// The application's identifier on each kind of device, each read in two
/// places. For a desktop there is none.
pub(super) const APPS: [(&str, &str); 4] = [
    // github.com/jellyfin/jellyfin-tizen, config.xml, and
    // github.com/Georift/install-jellyfin-tizen, README.md.
    ("tizen", "AprZAARz4r.Jellyfin"),
    // github.com/jellyfin/jellyfin-androidtv, app/build.gradle.kts, and
    // play.google.com/store/apps/details?id=org.jellyfin.androidtv.
    ("android-tv", "org.jellyfin.androidtv"),
    // github.com/jellyfin/jellyfin-android, app/build.gradle.kts, and
    // play.google.com/store/apps/details?id=org.jellyfin.mobile.
    ("android", "org.jellyfin.mobile"),
    // github.com/jellyfin/jellyfin-webos, frontend/appinfo.json, and
    // github.com/webosbrew/apps-repo, packages/org.jellyfin.webos.yml.
    ("webos", "org.jellyfin.webos"),
];

impl Jellyfin {
    pub(super) async fn list_players(&self) -> ProviderResult<Vec<Player>> {
        parse_players(&self.get("/Sessions", &[]).await?)
    }

    pub(super) async fn start_on(
        &self,
        player: &str,
        item: &str,
        resume: bool,
    ) -> ProviderResult<()> {
        if !is_id(player) {
            return Err(gone());
        }
        let user = self.user().await?;
        let entry = self.item(&user, item).await?;
        if !matches!(text(&entry, "/Type").as_deref(), Some("Movie" | "Episode")) {
            return Err(ProviderError::Unsupported(
                "jellyfin: only a film or an episode can be played; choose an episode".into(),
            ));
        }
        // The server answers the command with success also when the
        // application has closed its connection, so that is looked at first.
        let session = self
            .list_players()
            .await?
            .into_iter()
            .find(|session| session.id == player)
            .ok_or_else(gone)?;
        if !session.controllable {
            return Err(ProviderError::Unsupported(
                "jellyfin: this player takes no commands now; open Jellyfin on it, or choose the title there".into(),
            ));
        }
        // Always said, so that "from the beginning" does not depend on what
        // the application does when it is told nothing.
        let start = if resume { ticks(&entry) } else { 0 };
        let response = self
            .request(
                Method::POST,
                &format!("/Sessions/{player}/Playing"),
                &[
                    ("playCommand", "PlayNow"),
                    ("itemIds", item),
                    ("startPositionTicks", &start.to_string()),
                ],
            )
            .await?
            .send()
            .await
            .map_err(|error| {
                let message = format!("jellyfin: {}", describe(&error));
                if error.is_timeout() {
                    ProviderError::Timeout(message)
                } else {
                    ProviderError::Unreachable(message)
                }
            })?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            // The server knows the title, so it is the session it does not.
            404 | 410 => Err(gone()),
            400 => Err(ProviderError::Unsupported(
                "jellyfin: the player refused the title; check that the person signed in on it may play it".into(),
            )),
            code => Err(status_error("jellyfin", code)),
        }
    }
}

fn gone() -> ProviderError {
    ProviderError::Unreachable(
        "jellyfin: the player is no longer there; open Jellyfin on it and try again".into(),
    )
}

/// The sessions of `GET /Sessions` that play something. One that plays
/// nothing at all is a program that reads the API, as this one does.
fn parse_players(body: &Value) -> ProviderResult<Vec<Player>> {
    Ok(expect(Some(body), "jellyfin", "session")?
        .iter()
        .filter_map(|session| {
            let id = text(session, "/Id").filter(|id| is_id(id))?;
            let media = session.get("PlayableMediaTypes")?.as_array()?;
            if media.is_empty() {
                return None;
            }
            let product = text(session, "/Client").unwrap_or_default();
            let name = text(session, "/DeviceName").filter(|name| !name.is_empty());
            let commanded = session
                .get("SupportsRemoteControl")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(Player {
                platform: platform(&product, name.as_deref()).map(str::to_owned),
                name: name.unwrap_or_else(|| id.clone()),
                controllable: commanded && media.iter().any(|kind| kind == "Video"),
                id,
                product,
            })
        })
        .collect())
}

/// Whether `GET /Sessions` has `player` on `item`, or on an episode of the
/// season or series `item` names.
pub(super) fn parse_plays(body: &Value, player: &str, item: &str) -> ProviderResult<bool> {
    const IDS: [&str; 3] = [
        "/NowPlayingItem/Id",
        "/NowPlayingItem/SeasonId",
        "/NowPlayingItem/SeriesId",
    ];
    Ok(expect(Some(body), "jellyfin", "session")?
        .iter()
        .filter(|session| text(session, "/Id").as_deref() == Some(player))
        .any(|session| {
            IDS.iter()
                .any(|id| text(session, id).as_deref() == Some(item))
        }))
}

/// The kind of device, from the names the project's own applications give:
/// `appName` in `tizen.js` and `webOS.js`, `clientName` in the Android ones.
/// A browser is none of them, whatever it runs on: it is not the application
/// that would be opened there.
fn platform(client: &str, device: Option<&str>) -> Option<&'static str> {
    let client = client.to_lowercase();
    if client.contains("tizen") || device == Some("Samsung Smart TV") {
        Some("tizen")
    } else if client.contains("webos") || device == Some("LG Smart TV") {
        Some("webos")
    } else if client.contains("android tv") || client.contains("androidtv") {
        Some("android-tv")
    } else if client.contains("android") {
        Some("android")
    } else if client == "jellyfin desktop" || client == "jellyfin media player" {
        Some("desktop")
    } else {
        None
    }
}

#[cfg(test)]
#[path = "players_tests.rs"]
mod tests;
