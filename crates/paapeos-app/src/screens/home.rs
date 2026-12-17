//! The smart home's screen (ADR 26): one sentence on how the house is,
//! what needs a person (a lock that jammed, an alarm that went off, a
//! device the server lost, a low battery), then every device by area.
//!
//! The screen only shows; actions are asked for through the API, the
//! command line and MCP, which check and audit them.

use super::Texts;
use paapeos_core::home::{ActionKind, Device, DeviceKind, DeviceState, HomeView};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Cell, Column, Fact, Screen, Status};
use paapeos_core::Section;

/// What to add to the configuration for a home.
pub const HOME_HINT: &str = "[[services]]\nid = \"home\"\nadapter = \"home-assistant\"\nurl = \"http://192.0.2.30:8123\"\ntoken_file = \"/run/secrets/paapeos/home-assistant\"\n\n[home]\nallow = [\"light.*\", \"scene.*\"]   # what may be acted on; nothing by default";

fn needs_you(device: &Device) -> bool {
    device.state.needs_attention() || device.low_battery()
}

fn state_health(state: DeviceState) -> Health {
    match state {
        DeviceState::Jammed | DeviceState::Triggered => Health::Down,
        DeviceState::Unavailable | DeviceState::Unknown => Health::Unknown,
        DeviceState::Open | DeviceState::Unlocked | DeviceState::Disarmed | DeviceState::Moving => {
            Health::Degraded
        }
        _ => Health::Up,
    }
}

/// The detail of a device: brightness, temperatures.
fn detail(tx: &Texts, device: &Device) -> Option<String> {
    let unit = device.unit.as_deref().unwrap_or("");
    match (device.brightness, device.temperature, device.target) {
        (Some(brightness), _, _) => Some(format!("{brightness}%")),
        (None, Some(now), Some(target)) => Some(format!("{now}{unit} → {target}{unit}",)),
        (None, Some(now), None) => Some(format!("{now}{unit}")),
        (None, None, Some(target)) => Some(format!("{} {target}{unit}", tx.t("home.target"))),
        _ => None,
    }
}

fn state_text(tx: &Texts, device: &Device) -> String {
    tx.t(&format!("home.state.{}", device.state.slug()))
}

fn actions_text(tx: &Texts, device: &Device) -> Cell {
    if device.actions.is_empty() {
        return if device.is_sensitive() {
            Cell::text(tx.t("home.read_only_sensitive"))
        } else {
            Cell::Empty
        };
    }
    Cell::Tags {
        tags: device
            .actions
            .iter()
            .map(|action| tx.t(&format!("home.action.{}", action.slug())))
            .collect(),
    }
}

/// The home's blocks, without the screen around them: for the section it
/// is placed in.
#[must_use]
pub fn home_blocks(tx: &Texts, view: &HomeView) -> Vec<Block> {
    let title = view.name.clone().unwrap_or_else(|| tx.t("home.title"));
    let state = match &view.home {
        Section::Ready(state) => state,
        Section::NotConfigured => {
            return vec![tx.not_configured(tx.t("home.title"), HOME_HINT.to_string())];
        }
        Section::Failed(failure) => return vec![tx.failed(title, failure)],
    };
    let devices = &state.devices;
    let attention: Vec<&Device> = devices.iter().filter(|d| needs_you(d)).collect();
    let lights_on = devices
        .iter()
        .filter(|d| d.kind == DeviceKind::Light && d.state == DeviceState::On)
        .count();
    let open = devices
        .iter()
        .filter(|d| {
            d.is_sensitive() && matches!(d.state, DeviceState::Open | DeviceState::Unlocked)
        })
        .count();
    let headline = if attention.is_empty() {
        tx.t("home.calm")
    } else {
        tx.count("home.needs_you", attention.len() as u64)
    };
    let mut blocks = vec![Block::Hero {
        eyebrow: title,
        headline,
        health: if attention.is_empty() {
            Health::Up
        } else {
            Health::Degraded
        },
        facts: vec![
            Fact {
                value: devices.len().to_string(),
                label: tx.t("home.devices"),
            },
            Fact {
                value: lights_on.to_string(),
                label: tx.t("home.lights_on"),
            },
            Fact {
                value: open.to_string(),
                label: tx.t("home.open"),
            },
        ],
    }];
    if !attention.is_empty() {
        blocks.push(Block::Cards {
            title: tx.t("home.attention"),
            style: CardStyle::Alert,
            cards: attention
                .iter()
                .map(|device| Card {
                    title: device.name.clone(),
                    eyebrow: device.area.clone(),
                    subtitle: Some(if device.state.needs_attention() {
                        state_text(tx, device)
                    } else {
                        tx.t("home.low_battery")
                    }),
                    status: Some(Status {
                        health: if device.state.needs_attention() {
                            state_health(device.state)
                        } else {
                            Health::Degraded
                        },
                        label: state_text(tx, device),
                    }),
                    footer: device
                        .battery
                        .map(|level| format!("{} {level}%", tx.t("home.battery"))),
                    ..Card::default()
                })
                .collect(),
        });
    }
    if devices.is_empty() {
        blocks.push(tx.empty(tx.t("home.devices_title")));
        return blocks;
    }
    let rows = devices
        .iter()
        .map(|device| {
            vec![
                Cell::text(device.name.clone()),
                Cell::optional(device.area.as_deref()),
                Cell::text(tx.t(&format!("home.kind.{}", device.kind.slug()))),
                Cell::Status {
                    health: state_health(device.state),
                    label: state_text(tx, device),
                },
                Cell::optional(detail(tx, device).as_deref()),
                match device.battery {
                    Some(level) => Cell::Meter {
                        percent: f64::from(level),
                        label: format!("{} {level}%", tx.t("home.battery")),
                    },
                    None => Cell::Empty,
                },
                actions_text(tx, device),
            ]
        })
        .collect();
    blocks.push(Block::Table {
        title: tx.t("home.devices_title"),
        note: Some(tx.t("home.devices_note")),
        columns: vec![
            Column::text(tx.t("home.col.name")),
            Column::text(tx.t("home.col.area")),
            Column::text(tx.t("home.col.kind")),
            Column::text(tx.t("home.col.state")),
            Column::text(tx.t("home.col.detail")),
            Column::text(tx.t("home.battery")),
            Column::text(tx.t("home.col.actions")),
        ],
        rows,
    });
    blocks
}

/// The home as a screen of its own (`GET /api/v1/home/ui`).
#[must_use]
pub fn home(tx: &Texts, view: &HomeView) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("home.title"),
        blocks: home_blocks(tx, view),
    }
}

/// The words for an action, for a front end that lists them.
#[must_use]
pub fn action_label(tx: &Texts, action: ActionKind) -> String {
    tx.t(&format!("home.action.{}", action.slug()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::home::HomeState;
    use paapeos_core::presentation::i18n::{I18n, Lang};

    fn device(id: &str, kind: DeviceKind, state: DeviceState, battery: Option<u8>) -> Device {
        Device {
            id: id.into(),
            name: id.into(),
            kind,
            area: Some("Hall".into()),
            state,
            brightness: None,
            temperature: None,
            target: None,
            unit: None,
            battery,
            sensitive: kind.always_sensitive(),
            actions: Vec::new(),
        }
    }

    fn texts(i18n: &I18n) -> Texts<'_> {
        Texts {
            i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        }
    }

    #[test]
    fn what_needs_a_person_comes_first() {
        let i18n = I18n::load().unwrap();
        let tx = texts(&i18n);
        let view = HomeView {
            name: Some("Home".into()),
            home: Section::Ready(HomeState {
                areas: vec!["Hall".into()],
                devices: vec![
                    device(
                        "lock.front",
                        DeviceKind::Lock,
                        DeviceState::Jammed,
                        Some(80),
                    ),
                    device("light.hall", DeviceKind::Light, DeviceState::On, None),
                    device(
                        "sensor.door",
                        DeviceKind::Sensor,
                        DeviceState::Idle,
                        Some(5),
                    ),
                ],
            }),
        };
        let blocks = home_blocks(&tx, &view);
        assert!(matches!(
            &blocks[0],
            Block::Hero {
                health: Health::Degraded,
                ..
            }
        ));
        let Block::Cards { cards, .. } = &blocks[1] else {
            panic!("the attention cards come second: {blocks:?}");
        };
        assert_eq!(cards.len(), 2);
        let Block::Table { rows, .. } = &blocks[2] else {
            panic!("then the devices");
        };
        assert_eq!(rows.len(), 3);
        // The lock is read-only, and says why.
        assert_eq!(rows[0][6], Cell::text(tx.t("home.read_only_sensitive")));
    }

    #[test]
    fn not_configured_says_so_with_a_hint() {
        let i18n = I18n::load().unwrap();
        let blocks = home_blocks(
            &texts(&i18n),
            &HomeView {
                name: None,
                home: Section::NotConfigured,
            },
        );
        assert!(
            matches!(&blocks[0], Block::Notice { code: Some(code), .. } if code.contains("home-assistant"))
        );
    }
}
