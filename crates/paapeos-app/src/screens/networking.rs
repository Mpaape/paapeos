//! The Networking screen: declared TCP port checks and network health
//! checks probed by paapeOS itself, interface throughput from monitoring
//! systems, and speed test results.

use super::{speed, when, Texts};
use paapeos_core::api::{BuiltinSpeedTest, NetSource, Networking};
use paapeos_core::model::{
    Bandwidth, Health, Module, NetHealthStatus, PortStatus, SpeedTestResult, SpeedTests,
};
use paapeos_core::presentation::ui::{Block, Cell, Column, Command, Screen, Target, Tone};
use paapeos_core::service::Capability;
use paapeos_core::Section;

const PORTS_HINT: &str =
    "[[networking.ports]]\nname = \"NAS SMB\"\nhost = \"192.0.2.20\"\nport = 445";
const HEALTH_HINT: &str = "[[networking.health]]\nname = \"Gateway\"\nurl = \"http://192.0.2.1/\"";
const EMPTY_HINT: &str = "[[networking.ports]]\nname = \"NAS SMB\"\nhost = \"192.0.2.20\"\nport = 445\n\n[[networking.health]]\nname = \"Gateway\"\nurl = \"http://192.0.2.1/\"";
/// Interfaces a bandwidth table shows, busiest first.
const BANDWIDTH_ROWS: usize = 30;

/// The networking screen.
#[must_use]
pub fn screen(tx: &Texts, data: &Networking) -> Screen {
    let nothing = matches!(data.ports, Section::NotConfigured)
        && matches!(data.health, Section::NotConfigured)
        && data.bandwidth.is_empty()
        && data.speed_tests.is_empty()
        && !data.builtin_speedtest.status.enabled
        && data.builtin_speedtest.results.is_empty();
    if nothing {
        return tx.screen(
            Module::Networking,
            vec![tx.not_configured(String::new(), EMPTY_HINT.to_string())],
        );
    }
    let mut blocks = Vec::new();
    if !matches!(data.ports, Section::NotConfigured) {
        blocks.push(ports_block(tx, &data.ports));
    }
    if !matches!(data.health, Section::NotConfigured) {
        blocks.push(health_block(tx, &data.health));
    }
    for source in &data.bandwidth {
        blocks.push(bandwidth_block(tx, source));
    }
    blocks.extend(builtin_speedtest_blocks(tx, &data.builtin_speedtest));
    for source in &data.speed_tests {
        blocks.push(speed_tests_block(tx, source));
    }
    let again = Target::Network {
        tab: paapeos_core::shell::launcher::NetworkTab::Connection,
    };
    let blocks = tx.settle_failures(blocks, "networking.off_what", again);
    tx.screen(Module::Networking, blocks)
}

fn ms(value: Option<u64>) -> Cell {
    match value {
        Some(value) => Cell::text(format!("{value} ms")),
        None => Cell::Empty,
    }
}

fn state(tx: &Texts, up: bool, open_key: &str, closed_key: &str) -> Cell {
    let (health, key) = if up {
        (paapeos_core::model::Health::Up, open_key)
    } else {
        (paapeos_core::model::Health::Down, closed_key)
    };
    Cell::Status {
        health,
        label: tx.t(key),
    }
}

fn target(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn ports_block(tx: &Texts, section: &Section<Vec<PortStatus>>) -> Block {
    tx.section(
        tx.t("networking.ports"),
        section,
        PORTS_HINT.to_string(),
        |title, ports| {
            if ports.is_empty() {
                return tx.empty(title);
            }
            let open = ports.iter().filter(|port| port.open).count();
            let note = format!(
                "{} {} {} {}",
                open,
                tx.t("networking.of"),
                ports.len(),
                tx.t("networking.open_note")
            );
            Block::Table {
                title,
                note: Some(note),
                columns: vec![
                    Column::text(tx.t("networking.name")),
                    Column::text(tx.t("networking.target")),
                    Column::text(tx.t("networking.state")),
                    Column::text(tx.t("networking.latency")),
                    Column::text(tx.t("networking.detail")),
                ],
                rows: ports
                    .iter()
                    .map(|port| {
                        vec![
                            Cell::text(port.name.as_str()),
                            Cell::text(target(&port.host, port.port)),
                            state(
                                tx,
                                port.open,
                                "networking.state_open",
                                "networking.state_closed",
                            ),
                            ms(port.latency_ms),
                            Cell::optional(port.detail.as_deref()),
                        ]
                    })
                    .collect(),
            }
        },
    )
}

fn health_block(tx: &Texts, section: &Section<Vec<NetHealthStatus>>) -> Block {
    tx.section(
        tx.t("networking.health"),
        section,
        HEALTH_HINT.to_string(),
        |title, checks| {
            if checks.is_empty() {
                return tx.empty(title);
            }
            let up = checks.iter().filter(|check| check.up).count();
            let note = format!(
                "{} {} {} {}",
                up,
                tx.t("networking.of"),
                checks.len(),
                tx.t("networking.up_note")
            );
            Block::Table {
                title,
                note: Some(note),
                columns: vec![
                    Column::text(tx.t("networking.name")),
                    Column::text(tx.t("networking.target")),
                    Column::text(tx.t("networking.state")),
                    Column::text(tx.t("networking.latency")),
                    Column::text(tx.t("networking.detail")),
                ],
                rows: checks
                    .iter()
                    .map(|check| {
                        vec![
                            Cell::text(check.name.as_str()),
                            Cell::text(check.target.as_str()),
                            state(tx, check.up, "networking.state_up", "networking.state_down"),
                            ms(check.latency_ms),
                            Cell::optional(check.detail.as_deref()),
                        ]
                    })
                    .collect(),
            }
        },
    )
}

fn rate_cell(tx: &Texts, rate: Option<u64>) -> Cell {
    match rate {
        Some(rate) => Cell::text(speed(tx, rate)),
        None => Cell::Empty,
    }
}

fn bandwidth_block(tx: &Texts, source: &NetSource<Bandwidth>) -> Block {
    tx.section(
        format!("{} \u{2014} {}", source.name, tx.t("networking.bandwidth")),
        &source.data,
        tx.hint_for(Capability::Bandwidth),
        |title, bandwidth| {
            if bandwidth.interfaces.is_empty() {
                return tx.note(title, Tone::Empty, "networking.no_interfaces");
            }
            let mut interfaces: Vec<_> = bandwidth.interfaces.iter().collect();
            interfaces.sort_by(|a, b| {
                let total = |item: &&paapeos_core::model::BandwidthInterface| {
                    item.receive_bytes_per_second
                        .unwrap_or(0)
                        .saturating_add(item.transmit_bytes_per_second.unwrap_or(0))
                };
                total(b)
                    .cmp(&total(a))
                    .then_with(|| a.machine.cmp(&b.machine))
                    .then_with(|| a.interface.cmp(&b.interface))
            });
            let shown = interfaces.len().min(BANDWIDTH_ROWS);
            let mut note = format!(
                "\u{2193} {} \u{00b7} \u{2191} {}",
                bandwidth
                    .receive_bytes_per_second
                    .map_or_else(|| "—".into(), |value| speed(tx, value)),
                bandwidth
                    .transmit_bytes_per_second
                    .map_or_else(|| "—".into(), |value| speed(tx, value))
            );
            if interfaces.len() > shown {
                note.push_str(&format!(
                    " \u{00b7} {} {} {}",
                    shown,
                    tx.t("networking.shown_of"),
                    interfaces.len()
                ));
            }
            Block::Table {
                title,
                note: Some(note),
                columns: vec![
                    Column::text(tx.t("networking.machine")),
                    Column::text(tx.t("networking.interface")),
                    Column::text(tx.t("networking.download")),
                    Column::text(tx.t("networking.upload")),
                    Column::text(tx.t("networking.link")),
                ],
                rows: interfaces
                    .iter()
                    .take(shown)
                    .map(|interface| {
                        let link = match interface.up {
                            Some(true) => {
                                state(tx, true, "networking.state_up", "networking.state_down")
                            }
                            Some(false) => {
                                state(tx, false, "networking.state_up", "networking.state_down")
                            }
                            None => Cell::Empty,
                        };
                        vec![
                            Cell::text(interface.machine.as_str()),
                            Cell::text(interface.interface.as_str()),
                            rate_cell(tx, interface.receive_bytes_per_second),
                            rate_cell(tx, interface.transmit_bytes_per_second),
                            link,
                        ]
                    })
                    .collect(),
            }
        },
    )
}

fn mbps(bits: Option<u64>) -> Cell {
    match bits {
        Some(bits) => {
            #[allow(clippy::cast_precision_loss)]
            let mbps = bits as f64 / 1_000_000.0;
            Cell::text(format!("{mbps:.1} Mbps"))
        }
        None => Cell::Empty,
    }
}

fn number(value: Option<f64>, unit: &str) -> Cell {
    match value {
        Some(value) => Cell::text(format!("{value:.1} {unit}")),
        None => Cell::Empty,
    }
}

fn result_row(result: &SpeedTestResult) -> Vec<Cell> {
    let server = match (result.server.as_deref(), result.isp.as_deref()) {
        (Some(server), Some(isp)) => Some(format!("{server} ({isp})")),
        (Some(server), None) => Some(server.to_string()),
        (None, Some(isp)) => Some(isp.to_string()),
        (None, None) => None,
    };
    let status = if let Some(error) = &result.error {
        Cell::Warning {
            text: error.clone(),
        }
    } else {
        match result.status.as_deref() {
            Some(status) => Cell::Status {
                health: if status == "completed" {
                    Health::Up
                } else {
                    Health::Degraded
                },
                label: status.to_string(),
            },
            None => Cell::Empty,
        }
    };
    vec![
        when(result.at.as_ref()),
        mbps(result.download_bits_per_second),
        mbps(result.upload_bits_per_second),
        number(result.ping_ms, "ms"),
        number(result.jitter_ms, "ms"),
        Cell::optional(server.as_deref()),
        status,
    ]
}

fn results_table(
    tx: &Texts,
    title: String,
    note: Option<String>,
    results: &[SpeedTestResult],
) -> Block {
    Block::Table {
        title,
        note,
        columns: vec![
            Column::text(tx.t("networking.when")),
            Column::text(tx.t("networking.download")),
            Column::text(tx.t("networking.upload")),
            Column::text(tx.t("networking.ping")),
            Column::text(tx.t("networking.jitter")),
            Column::text(tx.t("networking.server")),
            Column::text(tx.t("networking.status")),
        ],
        rows: results.iter().map(result_row).collect(),
    }
}

fn speed_tests_block(tx: &Texts, source: &NetSource<SpeedTests>) -> Block {
    tx.section(
        format!(
            "{} \u{2014} {}",
            source.name,
            tx.t("networking.speed_tests")
        ),
        &source.data,
        tx.hint_for(Capability::SpeedTests),
        |title, tests| {
            if tests.results.is_empty() {
                return tx.note(title, Tone::Empty, "networking.no_speed_tests");
            }
            let note = format!("{} {}", tests.total, tx.t("networking.results_in_all"));
            results_table(tx, title, Some(note), &tests.results)
        },
    )
}

fn unix_time(value: Option<u64>) -> Cell {
    match value {
        Some(seconds) => {
            let text = paapeos_core::model::time::rfc3339(seconds);
            when(Some(&text))
        }
        None => Cell::Empty,
    }
}

fn builtin_speedtest_blocks(tx: &Texts, data: &BuiltinSpeedTest) -> Vec<Block> {
    let status = &data.status;
    if !status.enabled && data.results.is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let may_run = status.enabled
        && !status.running
        && status.history_error.is_none()
        && tx.caller.is_some_and(|caller| caller.role.may_act());
    let mut columns = vec![
        Column::text(tx.t("networking.state")),
        Column::text(tx.t("networking.last_run")),
        Column::text(tx.t("networking.next_run")),
        Column::text(tx.t("networking.interval")),
        Column::text(tx.t("networking.results")),
    ];
    if may_run {
        columns.push(Column::text(""));
    }
    let state = if status.running {
        Cell::Status {
            health: Health::Up,
            label: tx.t("networking.speedtest_running"),
        }
    } else if status.enabled {
        Cell::Status {
            health: Health::Up,
            label: tx.t("networking.speedtest_enabled"),
        }
    } else {
        Cell::Status {
            health: Health::Unknown,
            label: tx.t("networking.speedtest_disabled"),
        }
    };
    let mut row = vec![
        state,
        unix_time(status.last_run_unix),
        unix_time(status.next_run_unix),
        Cell::text(format!("{} min", status.interval_minutes)),
        Cell::text(data.results.len().to_string()),
    ];
    if may_run {
        row.push(Cell::Command {
            label: tx.t("networking.run_now"),
            command: Command::call("networking_speedtest", serde_json::json!({}))
                .confirmed(tx.t("networking.speedtest_confirm")),
        });
    }
    let note = status.history_error.clone().or_else(|| {
        data.results
            .is_empty()
            .then(|| tx.t("networking.no_speed_tests"))
    });
    blocks.push(Block::Table {
        title: tx.t("networking.builtin_speed_test"),
        note,
        columns,
        rows: vec![row],
    });
    if !data.results.is_empty() {
        blocks.push(results_table(
            tx,
            tx.t("networking.builtin_speed_history"),
            Some(tx.count(
                "networking.results_kept",
                u64::try_from(data.results.len()).unwrap_or(u64::MAX),
            )),
            &data.results,
        ));
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::{NetSource, Networking};
    use paapeos_core::model::{
        BandwidthInterface, NetHealthStatus, PortStatus, SpeedTestResult, SpeedTests,
    };
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::presentation::ui::Tone;

    fn with<R>(lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    #[test]
    fn an_empty_networking_screen_says_how_to_configure_it() {
        with(Lang::En, |tx| {
            let screen = screen(tx, &Networking::default());
            assert_eq!(screen.module, Module::Networking);
            assert!(matches!(
                screen.blocks.first(),
                Some(Block::Notice { tone: Tone::NotConfigured, code: Some(code), .. })
                    if code.contains("[[networking.ports]]") && code.contains("[[networking.health]]")
            ));
        });
    }

    #[test]
    fn networking_shows_ports_health_bandwidth_and_speed_tests() {
        let data = Networking {
            ports: Section::Ready(vec![PortStatus {
                name: "NAS SMB".to_string(),
                host: "192.0.2.20".to_string(),
                port: 445,
                open: true,
                latency_ms: Some(2),
                detail: None,
            }]),
            health: Section::Ready(vec![NetHealthStatus {
                name: "Gateway".to_string(),
                target: "http://192.0.2.1/".to_string(),
                up: false,
                latency_ms: None,
                detail: Some("connection failed".to_string()),
            }]),
            bandwidth: vec![NetSource {
                name: "Prometheus".to_string(),
                data: Section::Ready(Bandwidth {
                    interfaces: vec![BandwidthInterface {
                        machine: "node-00".to_string(),
                        interface: "eth0".to_string(),
                        receive_bytes_per_second: Some(1500),
                        transmit_bytes_per_second: Some(300),
                        up: Some(true),
                    }],
                    receive_bytes_per_second: Some(1500),
                    transmit_bytes_per_second: Some(300),
                }),
            }],
            speed_tests: vec![NetSource {
                name: "Speedtest Tracker".to_string(),
                data: Section::Ready(SpeedTests {
                    results: vec![SpeedTestResult {
                        at: Some("2026-02-03T04:05:06Z".to_string()),
                        download_bits_per_second: Some(940_000_000),
                        upload_bits_per_second: Some(210_000_000),
                        ping_ms: Some(12.5),
                        jitter_ms: Some(1.25),
                        server: Some("Example Fiber".to_string()),
                        isp: Some("Example ISP".to_string()),
                        status: Some("completed".to_string()),
                        bytes_downloaded: None,
                        bytes_uploaded: None,
                        error: None,
                    }],
                    total: 42,
                }),
            }],
            builtin_speedtest: BuiltinSpeedTest::default(),
            read: None,
        };
        with(Lang::En, |tx| {
            let screen = screen(tx, &data);
            let json = serde_json::to_string(&screen).unwrap();
            assert!(json.contains("NAS SMB"), "{json}");
            assert!(json.contains("192.0.2.20:445"), "{json}");
            assert!(json.contains("1 of 1 open"), "{json}");
            assert!(json.contains("0 of 1 up"), "{json}");
            assert!(json.contains("connection failed"), "{json}");
            assert!(json.contains("node-00"), "{json}");
            assert!(json.contains("940.0 Mbps"), "{json}");
            assert!(json.contains("42 results in all"), "{json}");
            assert!(json.contains("Example Fiber (Example ISP)"), "{json}");
        });
    }

    #[test]
    fn a_builtin_speed_test_offers_its_schedule_history_and_button_to_operators() {
        use paapeos_core::model::{Principal, Role, SpeedTestStatus};
        let data = Networking {
            builtin_speedtest: BuiltinSpeedTest {
                status: SpeedTestStatus {
                    enabled: true,
                    running: false,
                    interval_minutes: 60,
                    retention: 100,
                    last_run_unix: Some(1_770_000_000),
                    next_run_unix: Some(1_770_003_600),
                    history_error: None,
                },
                results: vec![SpeedTestResult {
                    at: Some("2026-02-03T04:05:06Z".to_string()),
                    download_bits_per_second: Some(940_000_000),
                    upload_bits_per_second: Some(210_000_000),
                    ping_ms: Some(12.5),
                    jitter_ms: None,
                    server: None,
                    isp: None,
                    status: Some("completed".to_string()),
                    bytes_downloaded: Some(25_000_000),
                    bytes_uploaded: Some(10_000_000),
                    error: None,
                }],
            },
            ..Networking::default()
        };
        let i18n = I18n::load().unwrap();
        let owner = Principal {
            name: "owner".to_string(),
            role: Role::Operator,
        };
        let cx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: Some(&owner),
            asker: &paapeos_core::people::NOBODY,
        };
        let owner_screen = screen(&cx, &data);
        let json = serde_json::to_string(&owner_screen).unwrap();
        assert!(json.contains("Speed test (paapeOS)"), "{json}");
        assert!(json.contains("Speed test history"), "{json}");
        assert!(json.contains("Run now"), "{json}");
        assert!(json.contains("networking_speedtest"), "{json}");
        assert!(json.contains("1 result kept"), "{json}");
        assert!(json.contains("Enabled"), "{json}");
        assert!(!json.contains("\"action\":\"call\",\"id\":\"networking_speedtest\",\"arguments\":{},\"confirm\":null"), "{json}");
        let viewer = Principal {
            name: "guest".to_string(),
            role: Role::Viewer,
        };
        let cx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: Some(&viewer),
            asker: &paapeos_core::people::NOBODY,
        };
        let viewer_screen = screen(&cx, &data);
        let json = serde_json::to_string(&viewer_screen).unwrap();
        assert!(
            !json.contains("Run now"),
            "viewers do not get the button: {json}"
        );
    }
}
