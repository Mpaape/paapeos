//! A smart home through the Home Assistant REST API (documented at
//! `developers.home-assistant.io/docs/api/rest`, read for Home Assistant
//! 2026.12), with a long-lived access token sent as
//! `Authorization: Bearer`.
//!
//! Reading the home takes two calls:
//!
//! - `GET /api/states`: every entity with `entity_id`, `state` and
//!   `attributes` (`friendly_name`, `device_class`, `brightness`,
//!   `current_temperature`, `temperature`, `battery_level`...);
//! - `POST /api/template` with [`AREAS_TEMPLATE`], which renders, for each
//!   entity, its area's name and its device's id (the template functions
//!   `areas`, `area_name` and `device_id`). The REST API has no other way
//!   to the areas; when the template cannot be rendered, devices show
//!   without an area instead of the home failing. Home Assistant renders
//!   templates for administrators only: it answers 401 to anyone else, and
//!   counts that as a failed sign-in, so a token it refused is not used to
//!   ask again.
//!
//! An action is `POST /api/services/<domain>/<service>` with
//! `{"entity_id": ...}` and the service's data (`brightness_pct`,
//! `temperature`). Which device may be acted on is not decided here: the
//! use case only calls [`HomeProvider::act`] after it checked `[home]`.

use crate::http::{base, json_capped, secret, status_error};
use async_trait::async_trait;
use paapeos_core::home::{
    is_device_id, Device, DeviceKind, DeviceState, HomeCommand, HomeProvider, HomeState,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

const PROVIDER: &str = "home-assistant";
/// The largest answer read from `/api/states` or the template.
const MAX_BODY: usize = 8 * 1024 * 1024;
/// The most devices listed; a larger home shows the first ones by area.
pub const MAX_DEVICES: usize = 500;

/// The template that names each entity's area and device, as JSON:
/// `{"areas": [names], "entities": [[entity_id, area, device_id], ...]}`.
pub const AREAS_TEMPLATE: &str = "{\"areas\": {{ areas() | map('area_name') | list | tojson }}, \"entities\": [{% for s in states %}{{ [s.entity_id, area_name(s.entity_id) or '', device_id(s.entity_id) or ''] | tojson }}{{ ',' if not loop.last }}{% endfor %}]}";

/// A Home Assistant server.
pub struct HomeAssistant {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
    /// The token that may read the states but not render the template.
    no_areas: Mutex<Option<String>>,
}

impl HomeAssistant {
    /// A server at `url`, asked with the long-lived access token in
    /// `token_file`.
    #[must_use]
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        token_file: PathBuf,
    ) -> HomeAssistant {
        HomeAssistant {
            client,
            url: base(url),
            name: name.unwrap_or("Home").to_string(),
            token_file,
            no_areas: Mutex::new(None),
        }
    }

    async fn token(&self) -> ProviderResult<String> {
        secret(&self.token_file, "access token").await
    }

    fn no_areas(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.no_areas
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    async fn places(&self, token: &str) -> ProviderResult<Places> {
        if self.no_areas().as_deref() == Some(token) {
            return Ok(Places::default());
        }
        let template = self
            .client
            .post(format!("{}/api/template", self.url))
            .bearer_auth(token)
            .json(&json!({ "template": AREAS_TEMPLATE }));
        json_capped(template, PROVIDER, MAX_BODY)
            .await
            .map(|value| parse_places(&value))
    }
}

#[async_trait]
impl HomeProvider for HomeAssistant {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn home(&self) -> ProviderResult<HomeState> {
        let token = self.token().await?;
        let states = self
            .client
            .get(format!("{}/api/states", self.url))
            .bearer_auth(&token);
        let (states, places) =
            futures::join!(json_capped(states, PROVIDER, MAX_BODY), self.places(&token));
        // A token the server does not know is refused here too.
        let states = states?;
        // A failure of the template only costs the areas.
        if matches!(places, Err(ProviderError::Unauthorized(_))) {
            *self.no_areas() = Some(token);
        }
        parse_home(&states, &places.unwrap_or_default())
    }

    async fn act(&self, device: &Device, command: &HomeCommand) -> ProviderResult<()> {
        let (domain, service, data) = service_call(device, command)?;
        let token = self.token().await?;
        let response = self
            .client
            .post(format!("{}/api/services/{domain}/{service}", self.url))
            .bearer_auth(&token)
            .json(&data)
            .send()
            .await
            .map_err(|error| {
                let message = format!("{PROVIDER}: request failed");
                if error.is_timeout() {
                    ProviderError::Timeout(message)
                } else {
                    ProviderError::Unreachable(message)
                }
            })?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else if status == 400 {
            let why = if device.needs_code {
                "the panel asks for a code, which paapeOS does not send: set a default code for \
                 it in Home Assistant, or use it there"
                    .to_string()
            } else {
                format!("the server refused {domain}.{service} for this device")
            };
            Err(ProviderError::Invalid(format!(
                "{PROVIDER}: HTTP 400, {why}"
            )))
        } else {
            Err(status_error(PROVIDER, status))
        }
    }
}

/// What the areas template said: each entity's area and device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// The areas, in the server's order.
    pub areas: Vec<String>,
    /// Entity id to (area name, device id); empty strings for none.
    pub entities: HashMap<String, (String, String)>,
}

/// Reads the answer of [`AREAS_TEMPLATE`]; anything unexpected reads as no
/// areas at all.
#[must_use]
pub fn parse_places(value: &Value) -> Places {
    let areas = value
        .get("areas")
        .and_then(Value::as_array)
        .map(|areas| {
            areas
                .iter()
                .filter_map(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let entities = value
        .get("entities")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let row = row.as_array()?;
                    let text = |index: usize| row.get(index)?.as_str().map(str::to_string);
                    Some((text(0)?, (text(1)?, text(2)?)))
                })
                .collect()
        })
        .unwrap_or_default();
    Places { areas, entities }
}

/// Cover classes that move something in front of an opening without
/// opening it.
const BLIND_CLASSES: [&str; 6] = ["awning", "blind", "curtain", "damper", "shade", "shutter"];

fn kind_of(domain: &str, device_class: Option<&str>) -> Option<DeviceKind> {
    Some(match domain {
        "light" => DeviceKind::Light,
        "switch" | "input_boolean" => DeviceKind::Switch,
        "fan" => DeviceKind::Fan,
        "climate" => DeviceKind::Climate,
        "cover" if device_class.is_some_and(|class| BLIND_CLASSES.contains(&class)) => {
            DeviceKind::Blind
        }
        // A door, a gate, a garage, a window, or a cover that does not say.
        "cover" => DeviceKind::Opening,
        "lock" => DeviceKind::Lock,
        "alarm_control_panel" => DeviceKind::Alarm,
        "scene" => DeviceKind::Scene,
        _ => return None,
    })
}

fn state_of(kind: DeviceKind, state: &str) -> DeviceState {
    match (kind, state) {
        // A scene's state is when it last ran: unknown until it does.
        (DeviceKind::Scene, "unknown") => DeviceState::Idle,
        (_, "unavailable" | "unknown") => DeviceState::Unavailable,
        (DeviceKind::Scene, _) => DeviceState::Idle,
        (DeviceKind::Climate, "off") => DeviceState::Off,
        (DeviceKind::Climate, _) => DeviceState::On,
        (_, "on") => DeviceState::On,
        (_, "off") => DeviceState::Off,
        (_, "open") => DeviceState::Open,
        (_, "closed") => DeviceState::Closed,
        (
            _,
            "opening" | "closing" | "locking" | "unlocking" | "arming" | "disarming" | "pending",
        ) => DeviceState::Moving,
        (_, "locked") => DeviceState::Locked,
        (_, "unlocked") => DeviceState::Unlocked,
        (_, "jammed") => DeviceState::Jammed,
        (_, "disarmed") => DeviceState::Disarmed,
        (_, "triggered") => DeviceState::Triggered,
        (DeviceKind::Alarm, armed) if armed.starts_with("armed_") => DeviceState::Armed,
        _ => DeviceState::Unknown,
    }
}

fn percent(value: f64) -> Option<u8> {
    // Clamped to 0..=100 first, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    value
        .is_finite()
        .then(|| value.round().clamp(0.0, 100.0) as u8)
}

fn number(attributes: &Map<String, Value>, key: &str) -> Option<f64> {
    match attributes.get(key)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// Whether an alarm panel asks for a code: it says in which form one is
/// typed, or that arming needs one (`AlarmControlPanelEntity` of Home
/// Assistant). Its state does not tell whether the owner set a default code.
fn asks_for_a_code(attributes: &Map<String, Value>) -> bool {
    attributes
        .get("code_format")
        .is_some_and(|format| !format.is_null())
        || attributes.get("code_arm_required").and_then(Value::as_bool) == Some(true)
}

/// Builds the home from `GET /api/states` and the areas template.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the states are not a list.
pub fn parse_home(states: &Value, places: &Places) -> ProviderResult<HomeState> {
    let entries = states.as_array().ok_or_else(|| {
        ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no state list"))
    })?;
    let empty = Map::new();
    // Batteries reported by a sensor of their own, with their device's id.
    let mut batteries: Vec<(&str, u8, Device)> = Vec::new();
    let mut devices = Vec::new();
    for entry in entries {
        let Some(id) = entry.get("entity_id").and_then(Value::as_str) else {
            continue;
        };
        if !is_device_id(id) {
            continue;
        }
        let state = entry.get("state").and_then(Value::as_str).unwrap_or("");
        let attributes = entry
            .get("attributes")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let class = attributes.get("device_class").and_then(Value::as_str);
        let name = attributes
            .get("friendly_name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(id)
            .to_string();
        let (area, device_id) = places
            .entities
            .get(id)
            .map(|(area, device)| (area.as_str(), device.as_str()))
            .unwrap_or(("", ""));
        let area = (!area.is_empty()).then(|| area.to_string());
        let domain = id.split_once('.').map_or("", |(domain, _)| domain);
        if domain == "sensor" && class == Some("battery") {
            let Some(level) = state.parse::<f64>().ok().and_then(percent) else {
                continue;
            };
            batteries.push((
                device_id,
                level,
                Device {
                    id: id.to_string(),
                    name,
                    kind: DeviceKind::Sensor,
                    area,
                    state: DeviceState::Idle,
                    brightness: None,
                    temperature: None,
                    target: None,
                    unit: None,
                    battery: Some(level),
                    sensitive: false,
                    needs_code: false,
                    actions: Vec::new(),
                },
            ));
            continue;
        }
        let Some(kind) = kind_of(domain, class) else {
            continue;
        };
        let device_state = state_of(kind, state);
        devices.push((
            device_id,
            Device {
                id: id.to_string(),
                name,
                kind,
                area,
                state: device_state,
                brightness: number(attributes, "brightness")
                    .filter(|_| device_state == DeviceState::On)
                    .and_then(|value| percent(value * 100.0 / 255.0)),
                temperature: number(attributes, "current_temperature"),
                target: number(attributes, "temperature"),
                unit: attributes
                    .get("temperature_unit")
                    .or_else(|| attributes.get("unit_of_measurement"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                battery: number(attributes, "battery_level").and_then(percent),
                sensitive: kind.always_sensitive(),
                needs_code: kind == DeviceKind::Alarm && asks_for_a_code(attributes),
                actions: Vec::new(),
            },
        ));
    }
    let levels: HashMap<&str, u8> = batteries
        .iter()
        .filter(|(device_id, ..)| !device_id.is_empty())
        .map(|(device_id, level, _)| (*device_id, *level))
        .collect();
    // A battery whose device shows nothing else (a thermometer, a motion
    // sensor) is listed by itself.
    let shown: HashSet<&str> = devices.iter().map(|(device_id, _)| *device_id).collect();
    let lone_batteries: Vec<Device> = batteries
        .into_iter()
        .filter(|(device_id, ..)| device_id.is_empty() || !shown.contains(device_id))
        .map(|(_, _, battery)| battery)
        .collect();
    let mut devices: Vec<Device> = devices
        .into_iter()
        .map(|(device_id, mut device)| {
            if device.battery.is_none() {
                device.battery = levels.get(device_id).copied();
            }
            device
        })
        .chain(lone_batteries)
        .collect();
    let order = |area: &Option<String>| {
        area.as_ref()
            .and_then(|area| places.areas.iter().position(|known| known == area))
            .unwrap_or(usize::MAX)
    };
    devices.sort_by(|a, b| {
        order(&a.area)
            .cmp(&order(&b.area))
            .then_with(|| a.area.cmp(&b.area))
            .then_with(|| a.name.cmp(&b.name))
    });
    devices.truncate(MAX_DEVICES);
    Ok(HomeState {
        areas: places.areas.clone(),
        devices,
    })
}

/// The service a command calls on a device: domain, service and data.
///
/// # Errors
///
/// [`ProviderError::Unsupported`] when the command does not fit the device.
pub fn service_call(
    device: &Device,
    command: &HomeCommand,
) -> ProviderResult<(String, &'static str, Value)> {
    let domain = device
        .id
        .split_once('.')
        .map_or("", |(domain, _)| domain)
        .to_string();
    let mut data = json!({ "entity_id": device.id });
    let service = match (device.kind, command) {
        (
            DeviceKind::Light | DeviceKind::Switch | DeviceKind::Fan | DeviceKind::Climate,
            HomeCommand::On,
        ) => "turn_on",
        (
            DeviceKind::Light | DeviceKind::Switch | DeviceKind::Fan | DeviceKind::Climate,
            HomeCommand::Off,
        ) => "turn_off",
        (DeviceKind::Light, HomeCommand::Dim { percent }) => {
            data["brightness_pct"] = json!(percent);
            "turn_on"
        }
        (DeviceKind::Climate, HomeCommand::SetTemperature { temperature }) => {
            data["temperature"] = json!(temperature);
            "set_temperature"
        }
        (DeviceKind::Blind | DeviceKind::Opening, HomeCommand::On) => "open_cover",
        (DeviceKind::Blind | DeviceKind::Opening, HomeCommand::Off) => "close_cover",
        (DeviceKind::Lock, HomeCommand::On) => "lock",
        (DeviceKind::Lock, HomeCommand::Off) => "unlock",
        (DeviceKind::Alarm, HomeCommand::On) => "alarm_arm_away",
        (DeviceKind::Alarm, HomeCommand::Off) => "alarm_disarm",
        (DeviceKind::Scene, HomeCommand::RunScene) => "turn_on",
        _ => {
            return Err(ProviderError::Unsupported(format!(
                "{PROVIDER}: {} does not fit a {}",
                command.kind().slug(),
                device.kind.slug()
            )))
        }
    };
    Ok((domain, service, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states() -> Value {
        json!([
            {"entity_id": "light.kitchen", "state": "on",
             "attributes": {"friendly_name": "Kitchen", "brightness": 128}},
            {"entity_id": "cover.garage", "state": "closed",
             "attributes": {"friendly_name": "Garage door", "device_class": "garage"}},
            {"entity_id": "cover.living_blind", "state": "open",
             "attributes": {"friendly_name": "Living blind", "device_class": "blind"}},
            {"entity_id": "lock.front_door", "state": "jammed",
             "attributes": {"friendly_name": "Front door"}},
            {"entity_id": "sensor.front_door_battery", "state": "12",
             "attributes": {"device_class": "battery", "unit_of_measurement": "%"}},
            {"entity_id": "sensor.outdoor_battery", "state": "80",
             "attributes": {"device_class": "battery", "friendly_name": "Outdoor sensor"}},
            {"entity_id": "climate.living", "state": "heat",
             "attributes": {"friendly_name": "Living room", "current_temperature": 19.5, "temperature": 21}},
            {"entity_id": "sun.sun", "state": "below_horizon", "attributes": {}},
            {"entity_id": "scene.movie", "state": "2026-12-01T20:00:00+00:00",
             "attributes": {"friendly_name": "Movie night"}}
        ])
    }

    fn places() -> Places {
        parse_places(&json!({
            "areas": ["Kitchen", "Living room", "Entrance"],
            "entities": [
                ["light.kitchen", "Kitchen", "d1"],
                ["lock.front_door", "Entrance", "d2"],
                ["sensor.front_door_battery", "Entrance", "d2"],
                ["climate.living", "Living room", "d3"],
                ["cover.living_blind", "Living room", ""]
            ]
        }))
    }

    #[test]
    fn reads_devices_areas_and_batteries() {
        let home = parse_home(&states(), &places()).unwrap();
        let find = |id: &str| home.devices.iter().find(|d| d.id == id).unwrap();
        assert_eq!(home.areas, ["Kitchen", "Living room", "Entrance"]);
        assert_eq!(find("light.kitchen").brightness, Some(50));
        assert_eq!(find("light.kitchen").area.as_deref(), Some("Kitchen"));
        assert_eq!(find("cover.garage").kind, DeviceKind::Opening);
        assert!(find("cover.garage").is_sensitive());
        assert_eq!(find("cover.living_blind").kind, DeviceKind::Blind);
        assert!(!find("cover.living_blind").is_sensitive());
        let lock = find("lock.front_door");
        assert_eq!(lock.state, DeviceState::Jammed);
        // The battery of the lock comes from a sensor of the same device.
        assert_eq!(lock.battery, Some(12));
        assert!(lock.low_battery());
        assert_eq!(find("sensor.outdoor_battery").battery, Some(80));
        assert_eq!(find("climate.living").state, DeviceState::On);
        assert_eq!(find("climate.living").target, Some(21.0));
        assert_eq!(find("scene.movie").state, DeviceState::Idle);
        assert!(home.devices.iter().all(|d| d.id != "sun.sun"));
        // Ordered by the server's areas, devices without one last.
        assert_eq!(home.devices[0].id, "light.kitchen");
    }

    #[test]
    fn an_alarm_panel_that_asks_for_a_code_says_so() {
        let panel = |id: &str, attributes: Value| json!({"entity_id": id, "state": "disarmed", "attributes": attributes});
        let states = json!([
            panel(
                "alarm_control_panel.typed",
                json!({"code_format": "number", "code_arm_required": false})
            ),
            panel(
                "alarm_control_panel.arm",
                json!({"code_format": null, "code_arm_required": true})
            ),
            panel(
                "alarm_control_panel.none",
                json!({"code_format": null, "code_arm_required": false})
            ),
            // Only an alarm panel is asked.
            {"entity_id": "lock.door", "state": "locked", "attributes": {"code_format": "number"}},
        ]);
        let home = parse_home(&states, &Places::default()).unwrap();
        let needs = |id: &str| home.devices.iter().find(|d| d.id == id).unwrap().needs_code;
        assert!(needs("alarm_control_panel.typed"));
        assert!(needs("alarm_control_panel.arm"));
        assert!(!needs("alarm_control_panel.none"));
        assert!(!needs("lock.door"));
    }

    #[tokio::test]
    async fn a_refusal_of_a_panel_that_asks_for_a_code_says_what_to_do() {
        let app = axum::Router::new().route(
            "/api/services/{domain}/{service}",
            axum::routing::post(|| async { axum::http::StatusCode::BAD_REQUEST }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let token = std::env::temp_dir().join(format!("paapeos-ha-code-{}", std::process::id()));
        std::fs::write(&token, "a-token").unwrap();
        let house = HomeAssistant::new(Client::new(), &url, None, token.clone());
        for (needed, said) in [
            (true, "set a default code"),
            (false, "refused alarm_control_panel.alarm_arm_away"),
        ] {
            let states = json!([{"entity_id": "alarm_control_panel.hall", "state": "disarmed",
                                 "attributes": {"code_arm_required": needed}}]);
            let home = parse_home(&states, &Places::default()).unwrap();
            let refused = house.act(&home.devices[0], &HomeCommand::On).await;
            let Err(ProviderError::Invalid(message)) = refused else {
                panic!("{refused:?}");
            };
            assert!(message.contains(said), "{message}");
        }
        std::fs::remove_file(token).ok();
    }

    /// What Home Assistant 2026.12.3 answered about its `demo` integration
    /// (`.github/live/house/home-assistant.sh`), a few entities of it.
    fn real_states() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/home-assistant/states.json")).unwrap()
    }

    #[test]
    fn reads_what_a_real_server_answers() {
        let places = parse_places(&json!({
            "areas": ["Living Room", "Kitchen", "Bedroom"],
            "entities": [
                ["light.ceiling_lights", "Living Room", "d1"],
                ["sensor.outside_temperature", "Kitchen", "d2"],
                ["sensor.outside_temperature_battery", "Kitchen", "d2"]
            ]
        }));
        let home = parse_home(&real_states(), &places).unwrap();
        let find = |id: &str| home.devices.iter().find(|d| d.id == id).unwrap();
        assert_eq!(find("light.ceiling_lights").brightness, Some(71));
        assert_eq!(find("climate.hvac").unit.as_deref(), Some("°C"));
        assert_eq!(find("lock.front_door").state, DeviceState::Locked);
        // A scene that never ran says "unknown".
        assert_eq!(find("scene.movie_night").state, DeviceState::Idle);
        // The thermometer is not listed, so its battery is, by itself.
        let battery = find("sensor.outside_temperature_battery");
        assert_eq!(battery.kind, DeviceKind::Sensor);
        assert_eq!(battery.battery, Some(12));
        assert_eq!(battery.area.as_deref(), Some("Kitchen"));
        assert_eq!(home.devices.len(), 7);
    }

    #[tokio::test]
    async fn a_token_that_is_not_an_administrators_costs_the_areas_and_is_asked_once() {
        use axum::http::StatusCode;
        use std::sync::atomic::{AtomicU64, Ordering};
        let asked = std::sync::Arc::new(AtomicU64::new(0));
        let count = asked.clone();
        let app = axum::Router::new()
            .route(
                "/api/states",
                axum::routing::get(|| async { axum::Json(real_states()) }),
            )
            .route(
                "/api/template",
                axum::routing::post(move || async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    (StatusCode::UNAUTHORIZED, "401: Unauthorized")
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let token = std::env::temp_dir().join(format!("paapeos-ha-{}", std::process::id()));
        std::fs::write(&token, "a-reader").unwrap();
        let house = HomeAssistant::new(Client::new(), &url, None, token.clone());
        for _ in 0..2 {
            let home = house.home().await.unwrap();
            assert!(home.areas.is_empty() && !home.devices.is_empty());
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // Another token is tried.
        std::fs::write(&token, "someone-else").unwrap();
        house.home().await.unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        std::fs::remove_file(token).ok();
    }

    #[test]
    fn without_areas_the_home_still_reads() {
        let home = parse_home(&states(), &parse_places(&json!("no"))).unwrap();
        assert!(home.areas.is_empty());
        assert!(home.devices.iter().all(|d| d.area.is_none()));
        assert!(parse_home(&json!({"message": "no"}), &Places::default()).is_err());
    }

    #[test]
    fn commands_map_to_services() {
        let home = parse_home(&states(), &places()).unwrap();
        let find = |id: &str| home.devices.iter().find(|d| d.id == id).unwrap().clone();
        let (domain, service, data) =
            service_call(&find("light.kitchen"), &HomeCommand::Dim { percent: 30 }).unwrap();
        assert_eq!((domain.as_str(), service), ("light", "turn_on"));
        assert_eq!(data["brightness_pct"], 30);
        let (_, service, _) = service_call(&find("lock.front_door"), &HomeCommand::Off).unwrap();
        assert_eq!(service, "unlock");
        let (_, service, data) = service_call(
            &find("climate.living"),
            &HomeCommand::SetTemperature { temperature: 20.5 },
        )
        .unwrap();
        assert_eq!(
            (service, data["temperature"].as_f64()),
            ("set_temperature", Some(20.5))
        );
        assert!(service_call(&find("scene.movie"), &HomeCommand::Off).is_err());
        assert!(service_call(&find("sensor.outdoor_battery"), &HomeCommand::On).is_err());
    }
}
