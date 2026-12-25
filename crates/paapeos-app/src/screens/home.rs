//! The smart home's screen (ADR 26): one sentence on how the house is,
//! what needs a person (a lock that jammed, an alarm that went off, a
//! device the server lost, a low battery), then every device by area.
//!
//! A device the caller may act on has one button that does the obvious
//! thing (turn on what is off, lock what is unlocked, run a scene); what
//! opens or guards the house asks first (ADR 32). The button runs the
//! catalog's `home_act`, which checks and audits it like the API, the
//! command line and MCP do; dimming and temperatures stay there.

use super::Texts;
use paapeos_core::home::{ActionKind, Device, DeviceKind, DeviceState, HomeView};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Command, Fact, Screen, Status, Tone,
};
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

/// The one action a button does on `device`: the opposite of its state, or
/// running a scene; `None` when the caller may do none of it.
#[must_use]
pub fn toggle(device: &Device) -> Option<ActionKind> {
    let wanted = match device.state {
        _ if device.kind == DeviceKind::Scene => ActionKind::RunScene,
        DeviceState::On | DeviceState::Open | DeviceState::Armed | DeviceState::Triggered => {
            ActionKind::Off
        }
        DeviceState::Locked => ActionKind::Off,
        _ => ActionKind::On,
    };
    device.actions.contains(&wanted).then_some(wanted)
}

/// What the button says for `action` on a device of `kind`: lock and unlock
/// a lock, arm and disarm an alarm, open and close a cover, run a scene,
/// turn anything else on or off.
fn button_key(kind: DeviceKind, action: ActionKind) -> &'static str {
    match (kind, action) {
        (_, ActionKind::RunScene) => "home.button.run",
        (DeviceKind::Lock, ActionKind::On) => "home.button.lock",
        (DeviceKind::Lock, _) => "home.button.unlock",
        (DeviceKind::Alarm, ActionKind::On) => "home.button.arm",
        (DeviceKind::Alarm, _) => "home.button.disarm",
        (DeviceKind::Blind | DeviceKind::Opening, ActionKind::On) => "home.button.open",
        (DeviceKind::Blind | DeviceKind::Opening, _) => "home.button.close",
        (_, ActionKind::On) => "home.button.on",
        _ => "home.button.off",
    }
}

/// The button of `device`, asking first when it opens or guards the house
/// (and then sending the confirmation the use case needs).
fn button(tx: &Texts, device: &Device, action: ActionKind) -> Cell {
    let label = tx.t(button_key(device.kind, action));
    let sensitive = device.is_sensitive();
    let mut arguments = serde_json::json!({ "device": device.id, "action": action.slug() });
    if sensitive {
        arguments["confirm"] = serde_json::Value::Bool(true);
    }
    let mut command = Command::call("home_act", arguments);
    if sensitive {
        command = command.confirmed(
            tx.t("home.confirm")
                .replace("{action}", &label)
                .replace("{device}", &device.name),
        );
    }
    Cell::Command { label, command }
}

fn actions_text(tx: &Texts, device: &Device) -> Cell {
    if let Some(action) = toggle(device) {
        return button(tx, device, action);
    }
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
    let server = title.clone();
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
                        limit: None,
                        usual: None,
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
    // A button of a panel that asks for a code may do nothing: say why.
    blocks.extend(
        devices
            .iter()
            .filter(|device| device.needs_code && toggle(device).is_some())
            .map(|device| Block::Notice {
                title: String::new(),
                tone: Tone::Empty,
                text: tx
                    .t("home.needs_code")
                    .replace("{server}", &server)
                    .replace("{device}", &device.name),
                detail: None,
                code: None,
            }),
    );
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
            needs_code: false,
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

    #[test]
    fn a_panel_that_asks_for_a_code_is_told_under_the_devices() {
        let i18n = I18n::load().unwrap();
        let tx = texts(&i18n);
        let mut panel = device("Hall alarm", DeviceKind::Alarm, DeviceState::Disarmed, None);
        panel.needs_code = true;
        let notices = |panel: &Device| {
            let view = HomeView {
                name: Some("House".into()),
                home: Section::Ready(HomeState {
                    areas: vec!["Hall".into()],
                    devices: vec![panel.clone()],
                }),
            };
            let blocks = home_blocks(&tx, &view);
            let table = blocks
                .iter()
                .position(|block| matches!(block, Block::Table { .. }))
                .unwrap();
            blocks[table + 1..]
                .iter()
                .filter_map(|block| match block {
                    Block::Notice { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        // No button for this reader: nothing to explain.
        assert!(notices(&panel).is_empty());
        panel.actions = DeviceKind::Alarm.fitting().to_vec();
        assert_eq!(
            notices(&panel),
            ["Hall alarm asks for a code, which paapeOS never sends: its buttons work only once House has a default code for it."]
        );
        panel.needs_code = false;
        assert!(notices(&panel).is_empty());
    }

    #[test]
    fn a_button_does_the_obvious_thing_and_asks_before_opening_the_house() {
        let i18n = I18n::load().unwrap();
        let tx = texts(&i18n);
        let with = |mut device: Device| {
            device.actions = device.kind.fitting().to_vec();
            device
        };
        let light = with(device(
            "light.hall",
            DeviceKind::Light,
            DeviceState::On,
            None,
        ));
        let lock = with(device(
            "lock.front",
            DeviceKind::Lock,
            DeviceState::Locked,
            None,
        ));
        let scene = with(device(
            "scene.movie",
            DeviceKind::Scene,
            DeviceState::Idle,
            None,
        ));
        assert_eq!(toggle(&light), Some(ActionKind::Off));
        assert_eq!(toggle(&lock), Some(ActionKind::Off));
        assert_eq!(toggle(&scene), Some(ActionKind::RunScene));
        // Nothing the caller may do: no button.
        let mut plain = light.clone();
        plain.actions.clear();
        assert_eq!(toggle(&plain), None);

        let Cell::Command { label, command } = actions_text(&tx, &light) else {
            panic!("a button")
        };
        assert_eq!(label, "Turn off");
        let Command::Call {
            action,
            arguments,
            confirm,
            ..
        } = command
        else {
            panic!("a call")
        };
        assert_eq!(action, "home_act");
        assert_eq!(arguments["action"], "off");
        assert!(confirm.is_none() && arguments.get("confirm").is_none());

        let Cell::Command { label, command } = actions_text(&tx, &lock) else {
            panic!("a button")
        };
        assert_eq!(label, "Unlock");
        let Command::Call {
            arguments, confirm, ..
        } = command
        else {
            panic!("a call")
        };
        assert_eq!(arguments["confirm"], true);
        assert!(confirm.unwrap().contains("lock.front"));
    }
}
