//! `PAAPEOS_LAB_NETWORK=measured`: a server that was told of no cable, and the
//! machines of an invented network that beat as agents do and measure it
//! (ADR 94). What the map shows is what the server made of their times: no
//! place is written here but in the invented network itself.

use super::{kept_token, lab_port, paaped, serve, stopped, toml_path, toml_string, MEMBERS};
use paapeos_client::{Client, ClientConfig};
use paapeos_core::api::pool::{CreateEnrolment, HeartbeatRequest, JoinRequest, SessionRequest};
use paapeos_core::detect::invented::{Device, Layout};
use paapeos_core::detect::report::{
    Announced, Answer, Burst, Kind, Look, NetworkReport, Turn, TurnResult,
};
use paapeos_core::pool::{Arch, Os, Registration, RunnerKind, Sample};
use std::path::Path;
use std::time::Duration;

/// Whether this lab is asked for.
pub fn asked() -> bool {
    std::env::var("PAAPEOS_LAB_NETWORK").is_ok_and(|network| network == "measured")
}

/// What runs where, as an operator writes it in a service.
const SERVICES: [(&str, &str, &str); 6] = [
    ("photos", "Photos", "nas-1"),
    ("backups", "Backups", "nas-1"),
    ("wiki", "Wiki", "node-1"),
    ("git", "Code", "node-1"),
    ("news", "News", "node-2"),
    ("dns", "DNS", "node-3"),
];

/// A router and what is beside a desk on one side; the rack on the other.
fn layout() -> Layout {
    let hop = paapeos_core::detect::fit::HOP;
    let machine = |name, at, answers| Device {
        name,
        at,
        sends: true,
        answers,
        costs: [34.0, 47.0],
        noise: 3.0,
    };
    let layout = Layout {
        places: vec![("hall", None), ("rack", Some(("hall", 2.0 * hop)))],
        devices: vec![
            Device {
                sends: false,
                ..machine("gateway", "hall", true)
            },
            // As a system that answers no echo.
            machine("desk-1", "hall", false),
            machine("nas-1", "rack", true),
            machine("node-1", "rack", true),
            machine("node-2", "rack", true),
            machine("node-3", "rack", true),
        ],
    };
    layout
        .with("printer", "hall")
        .with("television", "hall")
        .with("tablet", "hall")
}

/// What the devices that run nothing announce of themselves.
fn announced(layout: &Layout) -> Vec<(std::net::Ipv4Addr, Announced)> {
    let all = [
        ("printer", "Office printer", Kind::Printer),
        ("television", "Living room", Kind::Media),
        ("tablet", "Tablet", Kind::Phone),
    ];
    all.map(|(of, name, kind)| {
        let one = Announced {
            name: Some(name.to_string()),
            kinds: vec![kind],
        };
        (layout.address(of), one)
    })
    .to_vec()
}

/// What comes of `turn` for the machine `name`.
fn measure(layout: &Layout, name: &str, turn: &Turn) -> TurnResult {
    let times = turn.targets.iter().filter_map(|at| layout.at(*at));
    let burst = |to: &'static str| -> Burst {
        let mut burst = layout.burst(name, to, turn.id);
        if to == "tablet" {
            // Without a cable: slow, and not the same twice.
            burst.answer = Answer::Slow;
            for times in &mut burst.times {
                times.truncate(8);
                times.iter_mut().for_each(|time| *time = *time * 9 + 14_000);
            }
        }
        burst
    };
    TurnResult {
        id: turn.id,
        bursts: times.map(burst).collect(),
        announced: if turn.names {
            announced(layout)
        } else {
            Vec::new()
        },
        failed: None,
    }
}

/// One machine: it joins, and beats until the lab stops.
async fn machine(
    operator: &Client,
    url: &str,
    layout: Layout,
    name: &'static str,
) -> anyhow::Result<()> {
    let enrolment = operator
        .create_enrolment(&CreateEnrolment {
            ttl_seconds: None,
            note: None,
            machine: None,
        })
        .await?;
    let registration = Registration::new(
        name,
        &format!("invented-machine-{name}"),
        Arch::Amd64,
        Os::Linux,
        4,
        16 << 30,
        vec![RunnerKind::Process],
    );
    let joined = Client::new(ClientConfig::new(url)?)?
        .pool_join(&JoinRequest {
            token: enrolment.token,
            registration: registration.clone(),
            credential: None,
        })
        .await?;
    let config = ClientConfig::new(url)?.with_token(&joined.credential);
    let client = Client::new(config.with_timeout(Duration::from_secs(30)))?;
    let session = client
        .pool_session(&SessionRequest { registration })
        .await?;
    let look = Look {
        seat: Some(layout.seat(name)),
        neighbours: layout.neighbours(name),
    };
    tokio::spawn(async move {
        let (mut seq, mut result) = (0, None);
        loop {
            seq += 1;
            let beat = HeartbeatRequest {
                incarnation: session.incarnation,
                sample: Sample {
                    seq,
                    cpu_free_millis: 3000,
                    memory_free_bytes: 8 << 30,
                    ..Sample::default()
                },
                held: Vec::new(),
                packages: None,
                maintenance: None,
                network: Some(NetworkReport {
                    look: Some(look.clone()),
                    result: result.take(),
                }),
            };
            match client.pool_heartbeat(&beat).await {
                Ok(answer) => result = answer.measure.map(|turn| measure(&layout, name, &turn)),
                Err(error) => eprintln!("{name} does not reach the server: {error}"),
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    Ok(())
}

/// The server, with no inventory and no cable, and its machines.
pub async fn open(dir: &Path, upstream: &str, until_stdin_closes: bool) -> anyhow::Result<()> {
    let token = kept_token(dir, "token")?;
    let own = lab_port(dir)?;
    let port = own.number();
    let url = format!("http://127.0.0.1:{port}");
    let mut text = format!(
        "[server]\nlisten = \"127.0.0.1:{port}\"\npublic_url = \"{url}\"\ntitle = \"paapeOS lab\"\nshell = true\n\n\
         [state]\npath = {}\n\n[updates]\nkeep_clients = false\n\n[pool]\nenabled = true\n\n[auth]\nmode = \"token\"\n",
        toml_path(&dir.join("measured.redb"))
    );
    let mut tokens = vec![("operator".to_string(), "operator", token.clone())];
    for (name, _) in MEMBERS {
        let own = kept_token(dir, &format!("token-{name}"))?;
        println!("TOKEN_{}={own}", name.to_uppercase());
        tokens.push((name.to_string(), "member", own));
    }
    for (name, role, token) in tokens {
        let hash = paapeos_web::auth::hash_token(&token);
        text += &format!(
            "\n[[auth.tokens]]\nname = \"{name}\"\nrole = \"{role}\"\nsha256 = \"{hash}\"\n"
        );
    }
    for (id, name, runs_on) in SERVICES {
        let at = toml_string(&format!("{upstream}/web/{id}"));
        text += &format!(
            "\n[[services]]\nid = \"{id}\"\nname = \"{name}\"\nadapter = \"web\"\nurl = {at}\nruns_on = \"{runs_on}\"\n"
        );
    }
    let config = dir.join("measured.toml");
    std::fs::write(&config, text)?;
    let operator = Client::new(
        ClientConfig::new(&url)?
            .with_token(&token)
            .with_timeout(Duration::from_secs(30)),
    )?;
    let _server = serve(dir, &paaped()?, &config, &operator).await?;
    let layout = layout();
    let machines: Vec<&'static str> = layout
        .devices
        .iter()
        .filter(|one| one.sends)
        .map(|one| one.name)
        .collect();
    for name in machines {
        machine(&operator, &url, layout.clone(), name).await?;
    }
    println!("SHELL_URL={url}/shell");
    println!("TOKEN={token}");
    stopped(until_stdin_closes).await;
    Ok(())
}
