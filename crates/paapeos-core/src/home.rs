//! The smart home: areas, devices, their state and battery, and the few
//! actions paapeOS may ask for (ADR 26).
//!
//! The types name no product. An adapter (`paapeos-providers`) reads a
//! home automation server and fills [`HomeState`]; the use case decides,
//! from `[home]` in the configuration ([`HomeSettings`]), which device may
//! be acted on, audits every attempt and throttles callers as it does for
//! restarts.
//!
//! **What opens the house is read-only by default.** A lock, an alarm, and
//! a door, gate, garage door or window (a cover that is not a blind) are
//! [sensitive](Device::sensitive): a pattern such as `lock.*` never allows
//! one. Only its exact id in `[home] allow` does, and then every action on
//! it must be confirmed.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::home::{DeviceKind, HomeSettings};
//!
//! let settings: HomeSettings = toml::from_str(r#"
//!     allow = ["light.*", "lock.front_door"]
//! "#)?;
//! assert!(settings.allows("light.kitchen", false));
//! // A pattern never reaches what opens the house; the exact id does.
//! assert!(!settings.allows("lock.back_door", true));
//! assert!(settings.allows("lock.front_door", true));
//! assert!(DeviceKind::Lock.always_sensitive());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::ports::ProviderResult;
use serde::{Deserialize, Serialize};

/// The longest device id paapeOS accepts, in bytes.
pub const DEVICE_ID_MAX: usize = 255;

/// Battery percentage under which a device is listed as low.
pub const LOW_BATTERY: u8 = 20;

/// What kind of thing a device is: what it shows and which actions fit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeviceKind {
    /// A light, maybe dimmable.
    Light,
    /// Something that is on or off: a plug, a relay.
    Switch,
    /// A fan.
    Fan,
    /// A thermostat or an air conditioner.
    Climate,
    /// A blind, a shade or a curtain: it moves, but opens nothing.
    Blind,
    /// A door, a gate, a garage door or a window: it opens the house.
    Opening,
    /// A lock.
    Lock,
    /// An alarm panel.
    Alarm,
    /// A scene: a saved set of states, run as a whole.
    Scene,
    /// A sensor that only reports (a battery, a temperature).
    Sensor,
    /// A kind this build does not know, sent by a newer server. Nothing may
    /// be done to it.
    #[serde(other)]
    Unknown,
}

impl DeviceKind {
    /// The name in the JSON API and in `locales/` (`home.kind.<slug>`).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            DeviceKind::Light => "light",
            DeviceKind::Switch => "switch",
            DeviceKind::Fan => "fan",
            DeviceKind::Climate => "climate",
            DeviceKind::Blind => "blind",
            DeviceKind::Opening => "opening",
            DeviceKind::Lock => "lock",
            DeviceKind::Alarm => "alarm",
            DeviceKind::Scene => "scene",
            DeviceKind::Sensor => "sensor",
            DeviceKind::Unknown => "unknown",
        }
    }

    /// Whether every device of this kind opens the house, or guards it.
    #[must_use]
    pub fn always_sensitive(self) -> bool {
        matches!(
            self,
            DeviceKind::Lock | DeviceKind::Alarm | DeviceKind::Opening | DeviceKind::Unknown
        )
    }

    /// The actions that fit this kind, whatever the configuration allows.
    #[must_use]
    pub fn fitting(self) -> &'static [ActionKind] {
        match self {
            DeviceKind::Light => &[ActionKind::On, ActionKind::Off, ActionKind::Dim],
            DeviceKind::Switch
            | DeviceKind::Fan
            | DeviceKind::Blind
            | DeviceKind::Opening
            | DeviceKind::Lock
            | DeviceKind::Alarm => &[ActionKind::On, ActionKind::Off],
            DeviceKind::Climate => &[ActionKind::On, ActionKind::Off, ActionKind::SetTemperature],
            DeviceKind::Scene => &[ActionKind::RunScene],
            DeviceKind::Sensor | DeviceKind::Unknown => &[],
        }
    }
}

/// The state of a device, in words every front end translates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeviceState {
    /// On (a light, a switch, a thermostat that heats or cools).
    On,
    /// Off.
    Off,
    /// Open (a cover, a door).
    Open,
    /// Closed.
    Closed,
    /// Moving (a cover opening or closing, a lock turning).
    Moving,
    /// Locked.
    Locked,
    /// Unlocked.
    Unlocked,
    /// A lock that could not finish turning.
    Jammed,
    /// An alarm that watches.
    Armed,
    /// An alarm that does not watch.
    Disarmed,
    /// An alarm that went off.
    Triggered,
    /// The server cannot reach the device.
    Unavailable,
    /// A scene or a sensor: it has no state of its own to show.
    Idle,
    /// A state this build does not know.
    #[serde(other)]
    Unknown,
}

impl DeviceState {
    /// The name in the JSON API and in `locales/` (`home.state.<slug>`).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            DeviceState::On => "on",
            DeviceState::Off => "off",
            DeviceState::Open => "open",
            DeviceState::Closed => "closed",
            DeviceState::Moving => "moving",
            DeviceState::Locked => "locked",
            DeviceState::Unlocked => "unlocked",
            DeviceState::Jammed => "jammed",
            DeviceState::Armed => "armed",
            DeviceState::Disarmed => "disarmed",
            DeviceState::Triggered => "triggered",
            DeviceState::Unavailable => "unavailable",
            DeviceState::Idle => "idle",
            DeviceState::Unknown => "unknown",
        }
    }

    /// Whether this state wants a person's eyes: a lock that jammed, an
    /// alarm that went off, a device the server lost.
    #[must_use]
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            DeviceState::Jammed | DeviceState::Triggered | DeviceState::Unavailable
        )
    }
}

/// One device, as the home automation server reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Its id on the server, such as `light.kitchen`. Actions name it.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// What it is.
    pub kind: DeviceKind,
    /// The area it is in, when the server says.
    pub area: Option<String>,
    /// How it is.
    pub state: DeviceState,
    /// Brightness of a light, from 0 to 100, when it reports one.
    pub brightness: Option<u8>,
    /// The temperature a thermostat measures, in its unit.
    pub temperature: Option<f64>,
    /// The temperature a thermostat aims for, in its unit.
    pub target: Option<f64>,
    /// The unit of the temperatures (`°C`, `°F`).
    pub unit: Option<String>,
    /// Its battery, from 0 to 100, when it runs on one.
    pub battery: Option<u8>,
    /// Whether it opens or guards the house. Set by the adapter from what
    /// the server says the device is; [`DeviceKind::always_sensitive`]
    /// kinds always are.
    pub sensitive: bool,
    /// Whether it is an alarm panel that asks for a code. paapeOS sends
    /// none, so its actions work only when the server has a default one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_code: bool,
    /// The actions the caller may ask for on it now. Filled by the use
    /// case from `[home]`; the adapter leaves it empty.
    #[serde(default)]
    pub actions: Vec<ActionKind>,
}

impl Device {
    /// Whether it opens or guards the house.
    #[must_use]
    pub fn is_sensitive(&self) -> bool {
        self.sensitive || self.kind.always_sensitive()
    }

    /// Whether its battery is under [`LOW_BATTERY`].
    #[must_use]
    pub fn low_battery(&self) -> bool {
        self.battery.is_some_and(|level| level < LOW_BATTERY)
    }
}

/// The home, as read at one moment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HomeState {
    /// The areas, in the server's order.
    pub areas: Vec<String>,
    /// Every device paapeOS shows, by area then name.
    pub devices: Vec<Device>,
}

/// An action on a device, without its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ActionKind {
    /// Turn on; lock a lock, arm an alarm, open a cover.
    On,
    /// Turn off; unlock a lock, disarm an alarm, close a cover.
    Off,
    /// Set a light's brightness.
    Dim,
    /// Set a thermostat's target temperature.
    SetTemperature,
    /// Run a scene.
    RunScene,
    /// An action this build does not know. Always refused.
    #[serde(other)]
    Unknown,
}

impl ActionKind {
    /// The name in the JSON API, the audit log and `locales/`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ActionKind::On => "on",
            ActionKind::Off => "off",
            ActionKind::Dim => "dim",
            ActionKind::SetTemperature => "set_temperature",
            ActionKind::RunScene => "run_scene",
            ActionKind::Unknown => "unknown",
        }
    }
}

/// An action, with its value: what the use case hands the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
#[non_exhaustive]
pub enum HomeCommand {
    /// Turn on (lock, arm, open).
    On,
    /// Turn off (unlock, disarm, close).
    Off,
    /// Set a light's brightness, from 1 to 100.
    Dim {
        /// The brightness.
        percent: u8,
    },
    /// Set a thermostat's target, in the thermostat's unit.
    SetTemperature {
        /// The target.
        temperature: f64,
    },
    /// Run a scene.
    RunScene,
}

impl HomeCommand {
    /// Its kind.
    #[must_use]
    pub fn kind(&self) -> ActionKind {
        match self {
            HomeCommand::On => ActionKind::On,
            HomeCommand::Off => ActionKind::Off,
            HomeCommand::Dim { .. } => ActionKind::Dim,
            HomeCommand::SetTemperature { .. } => ActionKind::SetTemperature,
            HomeCommand::RunScene => ActionKind::RunScene,
        }
    }

    /// Whether its value is one a device can take: a brightness from 1 to
    /// 100, a finite temperature from -50 to 100.
    #[must_use]
    pub fn value_is_valid(&self) -> bool {
        match self {
            HomeCommand::Dim { percent } => (1..=100).contains(percent),
            HomeCommand::SetTemperature { temperature } => {
                temperature.is_finite() && (-50.0..=100.0).contains(temperature)
            }
            _ => true,
        }
    }
}

/// `POST /api/v1/home/actions`: an action on one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeActionRequest {
    /// The device's id.
    pub device: String,
    /// What to do.
    pub action: ActionKind,
    /// The brightness for `dim` (1 to 100), the target for
    /// `set_temperature`; nothing for the others.
    #[serde(default)]
    pub value: Option<f64>,
    /// `true` to confirm an action on a device that opens the house; such
    /// an action without it is refused, and nothing is done.
    #[serde(default)]
    pub confirm: bool,
}

impl HomeActionRequest {
    /// The command it asks for.
    ///
    /// # Errors
    ///
    /// A sentence when the action is unknown, a value is missing, not
    /// wanted, or out of range.
    pub fn command(&self) -> Result<HomeCommand, String> {
        let command = match (self.action, self.value) {
            (ActionKind::On, None) => HomeCommand::On,
            (ActionKind::Off, None) => HomeCommand::Off,
            (ActionKind::RunScene, None) => HomeCommand::RunScene,
            (ActionKind::Dim, Some(value))
                if value.fract() == 0.0 && (1.0..=100.0).contains(&value) =>
            {
                // In range and whole, so the cast is exact.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let percent = value as u8;
                HomeCommand::Dim { percent }
            }
            (ActionKind::Dim, _) => return Err("dim takes a whole value from 1 to 100".to_string()),
            (ActionKind::SetTemperature, Some(temperature)) => {
                HomeCommand::SetTemperature { temperature }
            }
            (ActionKind::SetTemperature, None) => {
                return Err("set_temperature takes a value".to_string())
            }
            (ActionKind::Unknown, _) => return Err("this action is not known".to_string()),
            (_, Some(_)) => return Err(format!("{} takes no value", self.action.slug())),
        };
        if command.value_is_valid() {
            Ok(command)
        } else {
            Err("the value is out of range".to_string())
        }
    }
}

/// `GET /api/v1/home`: the home, as the caller may see and act on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeView {
    /// The name of the home server, when one is configured.
    pub name: Option<String>,
    /// The areas and devices, each with the actions the caller may ask for.
    pub home: crate::Section<HomeState>,
}

/// What an action on a device came to: the last audit event written, and
/// whether it was refused only for want of a confirmation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeAnswer {
    /// The last event written to the audit log for this attempt.
    pub event: crate::model::AuditEvent,
    /// `true` when the device opens the house and the request did not
    /// confirm: nothing was done; send it again with `confirm`.
    pub needs_confirmation: bool,
}

/// `[home]`: which devices may be acted on. Nothing by default: a home
/// configured without it is read-only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSettings {
    /// Device ids that may be acted on: an exact id (`light.kitchen`) or a
    /// whole domain (`light.*`). A pattern never allows a
    /// [sensitive](Device::is_sensitive) device: only its exact id does.
    #[serde(default)]
    pub allow: Vec<String>,
    /// People who are not operators and may still switch what `allow`
    /// names (ADR 31): each by the name they sign in with. Never a device
    /// that opens or guards the house, which stays an operator's.
    #[serde(default)]
    pub people: Vec<String>,
}

impl HomeSettings {
    /// Whether `asker` may act on a device that `allow` names, `sensitive`
    /// when it opens or guards the house: an operator may; a person
    /// `people` names may, signed in as themselves, on what is not
    /// sensitive.
    ///
    /// ```
    /// use paapeos_core::home::HomeSettings;
    /// use paapeos_core::model::{Principal, Role};
    /// use paapeos_core::people::Asker;
    ///
    /// let settings = HomeSettings { people: vec!["ana".into()], ..HomeSettings::default() };
    /// let ana = Asker::person(Principal { name: "ana".into(), role: Role::Member });
    /// assert!(settings.may_act(&ana, false));
    /// assert!(!settings.may_act(&ana, true));
    /// ```
    #[must_use]
    pub fn may_act(&self, asker: &crate::people::Asker, sensitive: bool) -> bool {
        let Some(principal) = asker.principal() else {
            return false;
        };
        principal.role.may_act()
            || (!sensitive && asker.is_person() && self.people.contains(&principal.name))
    }

    /// Whether the device `id` may be acted on; `sensitive` when it opens
    /// or guards the house.
    #[must_use]
    pub fn allows(&self, id: &str, sensitive: bool) -> bool {
        self.allow.iter().any(|entry| {
            if entry == id {
                return true;
            }
            if sensitive {
                return false;
            }
            entry
                .strip_suffix(".*")
                .is_some_and(|domain| id.split_once('.').is_some_and(|(d, _)| d == domain))
        })
    }

    /// Checks every entry: an id or a `domain.*` pattern, lowercase letters,
    /// digits, `_` and one `.`.
    ///
    /// # Errors
    ///
    /// The first entry that is not, in a sentence that names it.
    pub fn validate(&self) -> Result<(), String> {
        for entry in &self.allow {
            let valid = entry.len() <= DEVICE_ID_MAX
                && entry.split_once('.').is_some_and(|(domain, rest)| {
                    is_id_part(domain) && (rest == "*" || is_id_part(rest))
                });
            if !valid {
                return Err(format!(
                    "[home] allow: \"{}\" is neither a device id (light.kitchen) nor a domain (light.*)",
                    entry.escape_default()
                ));
            }
        }
        for name in &self.people {
            let named = crate::credentials::valid_name(name)
                || name
                    .strip_prefix("sso-")
                    .is_some_and(crate::credentials::valid_name);
            if !named {
                return Err(format!(
                    "[home] people: \"{}\" is not the name of a person",
                    name.escape_default()
                ));
            }
        }
        Ok(())
    }
}

/// Whether `text` is one part of a device id: lowercase ASCII letters,
/// digits and `_`, not empty.
fn is_id_part(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Whether `id` looks like a device id (`domain.object`).
#[must_use]
pub fn is_device_id(id: &str) -> bool {
    id.len() <= DEVICE_ID_MAX
        && id
            .split_once('.')
            .is_some_and(|(domain, rest)| is_id_part(domain) && is_id_part(rest))
}

/// A home automation server: what the house is like, and the few actions
/// paapeOS may ask of it. The use case calls [`act`](HomeProvider::act)
/// only after it checked the caller, the configuration and the
/// confirmation, and audited the request.
#[crate::async_trait]
pub trait HomeProvider: Send + Sync {
    /// The name people read, such as the server's location name.
    fn name(&self) -> String;

    /// Areas and devices, now.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the server
    /// cannot be asked or answers something unreadable.
    async fn home(&self) -> ProviderResult<HomeState>;

    /// Carries out `command` on `device`, as read by [`home`](Self::home).
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the server
    /// refuses or cannot be reached; [`ProviderError::Unsupported`](crate::ports::ProviderError::Unsupported)
    /// when the command does not fit the device.
    async fn act(&self, device: &Device, command: &HomeCommand) -> ProviderResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_never_reaches_what_opens_the_house() {
        let settings = HomeSettings {
            allow: vec!["cover.*".into(), "lock.*".into(), "light.*".into()],
            people: Vec::new(),
        };
        assert!(settings.allows("cover.living_blind", false));
        assert!(!settings.allows("cover.garage", true));
        assert!(!settings.allows("lock.front", true));
        assert!(settings.allows("light.hall", false));
        assert!(!settings.allows("switch.kettle", false));
        assert!(!HomeSettings::default().allows("light.hall", false));
    }

    #[test]
    fn entries_are_checked() {
        let bad = |entry: &str| {
            HomeSettings {
                allow: vec![entry.into()],
                people: Vec::new(),
            }
            .validate()
            .is_err()
        };
        assert!(bad("*"));
        assert!(bad("light"));
        let person = |name: &str| {
            HomeSettings {
                allow: Vec::new(),
                people: vec![name.into()],
            }
            .validate()
            .is_ok()
        };
        assert!(person("ana") && person("sso-1a2b3c"));
        assert!(!person("ana/phone") && !person("") && !person("sso-"));
        assert!(bad("Light.Kitchen"));
        assert!(bad("light.kitchen.x"));
        assert!(!bad("light.*"));
        assert!(!bad("lock.front_door"));
    }

    #[test]
    fn values_are_bounded() {
        assert!(!HomeCommand::Dim { percent: 0 }.value_is_valid());
        assert!(HomeCommand::Dim { percent: 100 }.value_is_valid());
        assert!(!HomeCommand::SetTemperature {
            temperature: f64::NAN
        }
        .value_is_valid());
        assert!(!HomeCommand::SetTemperature { temperature: 400.0 }.value_is_valid());
    }

    #[test]
    fn a_request_reads_flat() {
        let request: HomeActionRequest =
            serde_json::from_str(r#"{"device":"light.kitchen","action":"dim","value":40}"#)
                .unwrap();
        assert_eq!(request.command(), Ok(HomeCommand::Dim { percent: 40 }));
        assert!(!request.confirm);
        let unknown: HomeActionRequest =
            serde_json::from_str(r#"{"device":"lock.x","action":"open_sesame"}"#).unwrap();
        assert!(unknown.command().is_err());
        assert!(serde_json::from_str::<HomeActionRequest>(
            r#"{"device":"lock.x","action":"on","force":true}"#
        )
        .is_err());
        let off_with_value: HomeActionRequest =
            serde_json::from_str(r#"{"device":"light.x","action":"off","value":3}"#).unwrap();
        assert!(off_with_value.command().is_err());
    }
}
