//! The applications of a Plex server that can be told what to play, and the
//! command that tells them (Plex Companion).
//!
//! Every call goes to the configured server, which hands the command to the
//! player: an application on a television opens no port, it waits at the
//! server for its commands.

use super::{list, numeric_id, Plex};
use crate::http::{capped_body, describe, json, text};
use paapeos_core::media_players::{Player, PlayerApp, PLATFORMS};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Method, Url};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long the server is given to bring the player's answer. It waits for
/// the player itself, so this is longer than for its own answers.
const PATIENCE: Duration = Duration::from_secs(15);

/// The part of a server that holds its libraries, in the addresses of items.
const LIBRARY: &str = "com.plexapp.plugins.library";

/// The application's identifier on each kind of device, each read in two
/// places that do not copy one another. For a desktop there is none.
const APPS: [(&str, &str); 4] = [
    // github.com/TheFab21/ha-samsungtv-smart, docs/App_list.md, and
    // github.com/blog-razrabotchika/homebridge-samsung-tizen-applications.
    // The number 3201512006963 beside it is the store's: an application of
    // the television opens another by this one.
    ("tizen", "kIciSQlYEM.plex"),
    // play.google.com/store/apps/details?id=com.plexapp.android, and
    // github.com/JeffLIrion/python-androidtv, androidtv/constants.py.
    ("android-tv", "com.plexapp.android"),
    ("android", "com.plexapp.android"),
    // forum.simplecontrol.com/t/lg-webos-3-0-application-launch-parameters,
    // and github.com/klein0r/fhem-docker, FHEM/82_LGTV_WebOS.pm.
    ("webos", "cdp-30"),
];

/// The number of the last command, one for the whole process: a service that
/// is set up again keeps its name, and its player remembers.
static LAST_COMMAND: AtomicU64 = AtomicU64::new(0);

/// The number of the next command. A player ignores one that is not above
/// the last it took from the same controller, before a restart of this
/// server too, so the numbers follow the clock, in milliseconds, and only
/// grow.
fn next_command() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    let after = |last: u64| now.max(last.saturating_add(1));
    LAST_COMMAND
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            Some(after(last))
        })
        .map_or(now, after)
}

/// Where a player reaches the media server.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reach {
    protocol: String,
    address: String,
    port: u16,
}

impl Reach {
    /// The parts of `url` a command can carry; `None` when it holds more
    /// than those (a path, a user) or is not a web address.
    fn of(url: &str) -> Option<Reach> {
        let url = Url::parse(url).ok()?;
        let bare = matches!(url.scheme(), "http" | "https")
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        if !bare {
            return None;
        }
        Some(Reach {
            protocol: url.scheme().to_owned(),
            address: url.host_str()?.to_owned(),
            port: url.port_or_known_default()?,
        })
    }
}

/// What commanding players needs besides the server.
pub(super) struct Companion {
    reach: Option<Reach>,
    apps: Vec<PlayerApp>,
    patience: Duration,
}

impl Companion {
    pub(super) fn new(url: &str) -> Companion {
        Companion {
            reach: Reach::of(url),
            apps: APPS
                .iter()
                .map(|(platform, id)| PlayerApp {
                    platform: (*platform).to_owned(),
                    id: (*id).to_owned(),
                })
                .collect(),
            patience: PATIENCE,
        }
    }

    /// Takes the options `player_url` and `player_apps`.
    pub(super) fn configure(
        &mut self,
        player_url: Option<&str>,
        player_apps: Option<&str>,
    ) -> Result<(), String> {
        if let Some(url) = player_url {
            self.reach = Some(Reach::of(url).ok_or(
                "options.player_url must be an http or https address without a path, such as \"http://media.example.org:32400\"",
            )?);
        }
        for app in player_apps.map(parse_apps).transpose()?.unwrap_or_default() {
            self.apps.retain(|known| known.platform != app.platform);
            self.apps.push(app);
        }
        Ok(())
    }

    pub(super) fn apps(&self) -> Vec<PlayerApp> {
        self.apps.clone()
    }
}

/// Reads `tizen=<id>,android-tv=<id>`.
fn parse_apps(raw: &str) -> Result<Vec<PlayerApp>, String> {
    let mut apps: Vec<PlayerApp> = Vec::new();
    for pair in raw.split(',') {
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
        apps.push(PlayerApp {
            platform: platform.to_owned(),
            id: id.to_owned(),
        });
    }
    Ok(apps)
}

/// An identifier that can go in a header or an address as it is.
fn plain(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

impl Plex {
    pub(super) async fn list_players(&self) -> ProviderResult<Vec<Player>> {
        parse_players(&self.get("/clients", &[]).await?)
    }

    pub(super) async fn start_on(
        &self,
        player: &str,
        item: &str,
        resume: bool,
    ) -> ProviderResult<()> {
        if !plain(player) {
            return Err(ProviderError::NotFound("plex: unknown player".into()));
        }
        if !numeric_id(item) {
            return Err(ProviderError::NotFound("plex: media unavailable".into()));
        }
        let reach = self.companion.reach.as_ref().ok_or_else(|| {
            ProviderError::Invalid(
                "plex: options.player_url must say where players reach the server".into(),
            )
        })?;
        let key = format!("/library/metadata/{item}");
        let reached = parse_offset(&self.get(&key, &[]).await?, item)?;
        let offset = if resume { reached } else { 0 };
        let server = parse_identity(&self.get("/identity", &[]).await?)?;
        let controller = self.controller();

        let queue = self
            .request(
                Method::POST,
                "/playQueues",
                &[
                    ("type", "video"),
                    ("uri", &format!("server://{server}/{LIBRARY}{key}")),
                    // An episode is followed by the next, as in the product.
                    ("continuous", "1"),
                    ("shuffle", "0"),
                    ("repeat", "0"),
                ],
            )
            .await?
            .header("X-Plex-Client-Identifier", &controller);
        let queue = parse_queue(&json(queue, "plex").await?)?;
        let token = self.temporary_token().await?;

        let port = reach.port.to_string();
        let offset = offset.to_string();
        let container = format!("/playQueues/{queue}?window=100&own=1");
        let number = next_command().to_string();
        let mut query = vec![
            ("commandID", number.as_str()),
            ("type", "video"),
            ("providerIdentifier", LIBRARY),
            ("machineIdentifier", server.as_str()),
            ("protocol", reach.protocol.as_str()),
            ("address", reach.address.as_str()),
            ("port", port.as_str()),
            ("key", key.as_str()),
            ("containerKey", container.as_str()),
            ("offset", offset.as_str()),
        ];
        if let Some(token) = &token {
            query.push(("token", token));
        }
        let command = self
            .request(Method::GET, "/player/playback/playMedia", &query)
            .await?
            .header("X-Plex-Client-Identifier", controller)
            .header("X-Plex-Target-Client-Identifier", player)
            .timeout(self.companion.patience);
        send(command).await
    }

    /// The name this service gives itself to the server and its players: the
    /// same after a restart, so that the server knows one device, not many.
    fn controller(&self) -> String {
        match &self.catalog_id {
            Some(id) => format!("paapeos-{id}"),
            None => "paapeos".to_owned(),
        }
    }

    /// The credential the player reads the film with: one the server makes
    /// for this, that ends by itself. A server that makes none (nobody has
    /// claimed it, or it is too old) has the player use its own sign-in.
    async fn temporary_token(&self) -> ProviderResult<Option<String>> {
        let request = self
            .request(
                Method::POST,
                "/security/token",
                &[("type", "delegation"), ("scope", "all")],
            )
            .await?;
        match json(request, "plex").await {
            Ok(body) => Ok(text(&body, "/MediaContainer/token")),
            Err(
                ProviderError::Unauthorized(_)
                | ProviderError::NotFound(_)
                | ProviderError::Unsupported(_),
            ) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Sends a command and tells a player that is gone from one that refused.
async fn send(command: reqwest::RequestBuilder) -> ProviderResult<()> {
    const GONE: &str = "plex: the player does not answer; its application may be closed";
    let response = command.send().await.map_err(|error| {
        if error.is_timeout() {
            ProviderError::Timeout(GONE.into())
        } else {
            ProviderError::Unreachable(format!("plex: {}", describe(&error)))
        }
    })?;
    let refused = |code: u16| {
        ProviderError::Unsupported(format!("plex: the player refused to play it ({code})"))
    };
    match response.status().as_u16() {
        200..=299 => {}
        // The server does not know the player any more: nobody said no.
        404 | 410 => return Err(ProviderError::Unreachable(GONE.into())),
        408 | 502..=504 => return Err(ProviderError::Timeout(GONE.into())),
        code => return Err(refused(code)),
    }
    // Accepted, unless the answer itself says otherwise. One that cannot be
    // read whole says nothing against it.
    let body = capped_body(response, "plex", 4096)
        .await
        .unwrap_or_default();
    match refusal(&String::from_utf8_lossy(&body)) {
        Some(code) => Err(refused(code)),
        None => Ok(()),
    }
}

/// The code of a player's `<Response code="…">` that is not a success. Read
/// as text: some players leave the element open, which is not valid XML.
fn refusal(body: &str) -> Option<u16> {
    let (_, response) = body.split_once("<Response")?;
    let (_, code) = response.split_once("code=\"")?;
    let code: u16 = code.split('"').next()?.parse().ok()?;
    (!(200..=299).contains(&code)).then_some(code)
}

/// The players of `GET /clients`. One may be listed twice, once by the
/// server's own address: the first is kept.
fn parse_players(body: &Value) -> ProviderResult<Vec<Player>> {
    let mut players: Vec<Player> = Vec::new();
    for entry in list(body, "Server")? {
        let Some(id) = text(entry, "/machineIdentifier").filter(|id| plain(id)) else {
            continue;
        };
        if players.iter().any(|player| player.id == id) {
            continue;
        }
        let product = text(entry, "/product").unwrap_or_default();
        let playback = text(entry, "/protocolCapabilities")
            .is_some_and(|all| all.split(',').any(|one| one.trim() == "playback"));
        players.push(Player {
            name: text(entry, "/name").unwrap_or_else(|| id.clone()),
            platform: platform(entry, &product).map(str::to_owned),
            // The music player takes the same commands, and plays no film.
            controllable: playback && product != "Plexamp",
            id,
            product,
        });
    }
    Ok(players)
}

/// Whether `GET /status/sessions` has `player` on `item`, or on an episode of
/// the season or series `item` names.
pub(super) fn parse_plays(body: &Value, player: &str, item: &str) -> ProviderResult<bool> {
    const KEYS: [&str; 3] = ["/ratingKey", "/parentRatingKey", "/grandparentRatingKey"];
    Ok(list(body, "Metadata")?.iter().any(|entry| {
        text(entry, "/Player/machineIdentifier").as_deref() == Some(player)
            && KEYS
                .iter()
                .any(|key| text(entry, key).as_deref() == Some(item))
    }))
}

/// The kind of device of an entry, from what it says of its platform and its
/// product. An entry of `/clients` seldom names the platform.
fn platform(entry: &Value, product: &str) -> Option<&'static str> {
    let product = product.to_lowercase();
    let platform = text(entry, "/platform").unwrap_or_default().to_lowercase();
    let says = |word: &str| product.contains(word) || platform.contains(word);
    if says("samsung") || says("tizen") {
        Some("tizen")
    } else if says("for lg") || says("webos") {
        Some("webos")
    } else if says("android") {
        let television = product.contains("(tv)")
            || matches!(text(entry, "/deviceClass").as_deref(), Some("tv" | "stb"));
        Some(if television { "android-tv" } else { "android" })
    } else if [
        "plex htpc",
        "plex for windows",
        "plex for mac",
        "plex for linux",
    ]
    .iter()
    .any(|desktop| product.starts_with(desktop))
    {
        Some("desktop")
    } else {
        None
    }
}

/// The point reached in `item`, in milliseconds; 0 when it was not begun.
fn parse_offset(body: &Value, item: &str) -> ProviderResult<u64> {
    let entry = list(body, "Metadata")?
        .iter()
        .find(|entry| text(entry, "/ratingKey").as_deref() == Some(item))
        .ok_or_else(|| ProviderError::NotFound("plex: media unavailable".into()))?;
    if !matches!(text(entry, "/type").as_deref(), Some("movie" | "episode")) {
        return Err(ProviderError::Unsupported(
            "plex: only a film or an episode can be played".into(),
        ));
    }
    Ok(entry.get("viewOffset").and_then(Value::as_u64).unwrap_or(0))
}

fn parse_identity(body: &Value) -> ProviderResult<String> {
    text(body, "/MediaContainer/machineIdentifier")
        .filter(|id| plain(id))
        .ok_or_else(|| ProviderError::Invalid("plex: the server did not say its identifier".into()))
}

fn parse_queue(body: &Value) -> ProviderResult<u64> {
    body.pointer("/MediaContainer/playQueueID")
        .and_then(Value::as_u64)
        .ok_or_else(|| ProviderError::Invalid("plex: the server made no play queue".into()))
}

#[cfg(test)]
#[path = "players_tests.rs"]
mod tests;
