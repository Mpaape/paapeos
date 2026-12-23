//! The adapter against a local TLS WebSocket server that answers as the
//! API does, and against ones that refuse, stall or flood.

use super::*;
use crate::registry::build;
use futures::{SinkExt, StreamExt};
use paapeos_core::config::Config;
use paapeos_core::service::Capability;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_rustls::rustls;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;

const ANSWERS: &str = include_str!("../../tests/fixtures/truenas/answers.json");
const KEY: &str = "1-exampleexampleexample";

/// How the server behaves.
#[derive(Clone, Default)]
struct Nas {
    /// The `response_type` of the sign-in; `SUCCESS` when empty.
    login: &'static str,
    /// Methods the user has no role for.
    refused: &'static [&'static str],
    /// A method answered with more than the longest message read.
    oversized: &'static str,
    /// A method never answered.
    silent: &'static str,
}

/// A running server, its certificate and the key file of the adapter.
struct Server {
    port: u16,
    dir: PathBuf,
    /// The path of each connection, then each method with its parameters.
    seen: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Server {
    fn url(&self) -> String {
        format!("https://127.0.0.1:{}", self.port)
    }

    fn settings(timeout_seconds: u64) -> HttpSettings {
        HttpSettings {
            timeout_seconds,
            ..HttpSettings::default()
        }
    }

    fn nas(&self) -> Truenas {
        self.nas_with(Some(&self.dir.join("ca.pem")), 5)
    }

    fn nas_with(&self, ca_file: Option<&Path>, timeout: u64) -> Truenas {
        Truenas::new(
            &self.url(),
            "paapeos".to_string(),
            self.dir.join("key"),
            ca_file,
            &Server::settings(timeout),
        )
        .unwrap()
    }

    fn methods(&self) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.iter().map(|(method, _)| method.clone()).collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn serve(nas: Nas) -> Server {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let certified = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    let dir = std::env::temp_dir().join(format!(
        "paapeos-truenas-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ca.pem"), certified.cert.pem()).unwrap();
    std::fs::write(dir.join("key"), format!("{KEY}\n")).unwrap();
    let key = rustls_pki_types::PrivateKeyDer::Pkcs8(certified.signing_key.serialize_der().into());
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certified.cert.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            tokio::spawn(converse(nas.clone(), acceptor.clone(), tcp, record.clone()));
        }
    });
    Server { port, dir, seen }
}

#[allow(clippy::result_large_err)] // the signature the library asks for
async fn converse(
    nas: Nas,
    acceptor: tokio_rustls::TlsAcceptor,
    tcp: tokio::net::TcpStream,
    seen: Arc<Mutex<Vec<(String, Value)>>>,
) {
    let Ok(tls) = acceptor.accept(tcp).await else {
        return;
    };
    let path = seen.clone();
    let note = move |request: &Request, response: Response| {
        let asked = request.uri().path().to_string();
        path.lock().unwrap().push((asked, Value::Null));
        Ok(response)
    };
    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(tls, note).await else {
        return;
    };
    let answers: Value = serde_json::from_str(ANSWERS).unwrap();
    while let Some(Ok(message)) = socket.next().await {
        let Message::Text(text) = message else {
            continue;
        };
        let request: Value = serde_json::from_str(&text).unwrap();
        let method = request["method"].as_str().unwrap().to_string();
        seen.lock()
            .unwrap()
            .push((method.clone(), request["params"].clone()));
        if method == nas.silent {
            continue;
        }
        let answer = if method == "auth.login_ex" {
            let kind = if nas.login.is_empty() {
                "SUCCESS"
            } else {
                nas.login
            };
            json!({"result": {"response_type": kind}})
        } else if nas.refused.contains(&method.as_str()) {
            json!({"error": {
                "code": -32001,
                "message": "Method call error",
                "data": {"error": 13, "errname": "EACCES", "reason": "[EACCES] Not authorized"}
            }})
        } else if method == nas.oversized {
            json!({"result": "x".repeat(rpc::MAX_MESSAGE)})
        } else {
            json!({"result": answers[&method]})
        };
        let mut answer = answer;
        answer["jsonrpc"] = json!("2.0");
        answer["id"] = request["id"].clone();
        // Events and pings arrive between answers.
        let event = json!({
            "jsonrpc": "2.0",
            "method": "collection_update",
            "params": {"collection": "alert.list", "msg": "changed"}
        });
        let stale = json!({"jsonrpc": "2.0", "id": 9999, "result": null});
        for message in [
            Message::text(event.to_string()),
            Message::Ping(Vec::new().into()),
            Message::text(stale.to_string()),
            Message::text(answer.to_string()),
        ] {
            if socket.send(message).await.is_err() {
                return;
            }
        }
    }
}

#[tokio::test]
async fn reads_the_machine_pools_disks_temperatures_and_alerts() {
    let server = serve(Nas::default()).await;
    let nas = server.nas();

    let machines = nas.machines().await.unwrap();
    assert_eq!(machines.len(), 1);
    assert_eq!(machines[0].name, "nas");
    assert_eq!(machines[0].instance, format!("127.0.0.1:{}", server.port));
    assert!(machines[0].up);
    assert_eq!(machines[0].memory_total_bytes, Some(34_359_738_368));
    assert_eq!(machines[0].cpu_percent, None);
    assert_eq!(nas.filesystems().await.unwrap(), Vec::new());

    let pools = nas.pools().await.unwrap();
    let states: Vec<(&str, &str)> = pools
        .iter()
        .map(|p| (p.name.as_str(), p.state.as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("apps", "online"),
            ("cold", "faulted"),
            ("tank", "degraded")
        ]
    );
    assert_eq!(pools[0].machine, "nas");
    assert_eq!(pools[0].size_bytes, Some(996_000_000_000));
    assert_eq!(pools[0].free_bytes, Some(900_000_000_000));
    assert_eq!(pools[1].size_bytes, None);

    let disks = nas.disks().await.unwrap();
    let devices: Vec<&str> = disks.iter().map(|d| d.device.as_str()).collect();
    assert_eq!(devices, ["nvme0n1", "sda", "sdb"]);
    assert_eq!(disks[0].temperature_celsius, Some(41.0));
    assert_eq!(disks[0].model, None);
    assert_eq!(disks[1].temperature_celsius, Some(34.0));
    assert_eq!(disks[1].model.as_deref(), Some("Example HDD 4TB"));
    assert_eq!(disks[1].capacity_bytes, Some(4_000_787_030_016));
    assert_eq!(disks[2].temperature_celsius, None);
    assert!(disks.iter().all(|d| d.smart_passed.is_none()));

    let alerts = nas.alerts().await.unwrap();
    let names: Vec<(&str, &str)> = alerts
        .iter()
        .map(|a| (a.name.as_str(), a.severity.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("VolumeStatus", "critical"),
            ("ZpoolCapacityWarning", "warning")
        ],
        "no notice below a warning and nothing dismissed"
    );
    assert_eq!(
        alerts[0].summary,
        "Pool tank state is DEGRADED: One or more devices has been removed. \
         The following devices are not healthy: Disk Example HDD 4TB EXAMPLE2 is REMOVED"
    );
    assert_eq!(alerts[1].summary, "Space usage for pool \"tank\" is 81%.");
    assert_eq!(alerts[0].since, time::rfc3339(1_790_000_100));
    assert_eq!(alerts[0].labels["level"], "CRITICAL");

    let seen = server.seen.lock().unwrap();
    assert_eq!(seen[0].0, "/api/current");
    assert_eq!(seen[1].0, "auth.login_ex");
    assert_eq!(
        seen[1].1,
        json!([{"mechanism": "API_KEY_PLAIN", "username": "paapeos", "api_key": KEY}])
    );
    let temperatures = seen.iter().find(|(m, _)| m == "disk.temperatures");
    assert_eq!(temperatures.unwrap().1, json!([[], false]));
}

#[tokio::test]
async fn a_refused_sign_in_says_why_and_asks_nothing_else() {
    for (answer, why) in [
        ("AUTH_ERR", "was refused"),
        ("EXPIRED", "expired"),
        ("OTP_REQUIRED", "one-time code"),
        ("DENIED", "may not sign in"),
    ] {
        let server = serve(Nas {
            login: answer,
            ..Nas::default()
        })
        .await;
        let error = server.nas().alerts().await.unwrap_err();
        assert!(
            matches!(error, ProviderError::Unauthorized(_)),
            "{answer}: {error:?}"
        );
        assert!(error.message().contains(why), "{answer}: {error}");
        assert!(!error.message().contains(KEY));
        assert_eq!(server.methods(), ["/api/current", "auth.login_ex"]);
    }
    let server = serve(Nas {
        login: "SOMETHING_NEW",
        ..Nas::default()
    })
    .await;
    let error = server.nas().machines().await.unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
}

#[tokio::test]
async fn a_missing_role_fails_only_its_own_part() {
    let server = serve(Nas {
        refused: &["system.info", "disk.temperatures", "alert.list"],
        ..Nas::default()
    })
    .await;
    let nas = server.nas();
    let error = nas.machines().await.unwrap_err();
    assert!(matches!(error, ProviderError::Unauthorized(_)));
    assert!(error.message().contains("READONLY_ADMIN"), "{error}");
    let error = nas.alerts().await.unwrap_err();
    assert!(error.message().contains("ALERT_LIST_READ"), "{error}");
    // Without the host name the address names the machine.
    assert_eq!(nas.pools().await.unwrap()[0].machine, "127.0.0.1");
    let disks = nas.disks().await.unwrap();
    assert_eq!(disks.len(), 3);
    assert!(disks.iter().all(|d| d.temperature_celsius.is_none()));

    let server = serve(Nas {
        refused: &["pool.query", "disk.query"],
        ..Nas::default()
    })
    .await;
    let nas = server.nas();
    let error = nas.pools().await.unwrap_err();
    assert!(error.message().contains("POOL_READ"), "{error}");
    let error = nas.disks().await.unwrap_err();
    assert!(error.message().contains("DISK_READ"), "{error}");
    assert_eq!(nas.machines().await.unwrap()[0].name, "nas");
}

#[tokio::test]
async fn an_oversized_message_is_refused() {
    let server = serve(Nas {
        oversized: "alert.list",
        ..Nas::default()
    })
    .await;
    let error = server.nas().alerts().await.unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
    assert!(error.message().contains("longer than"), "{error}");
}

#[tokio::test]
async fn a_nas_that_stops_answering_times_out() {
    let server = serve(Nas {
        silent: "pool.query",
        ..Nas::default()
    })
    .await;
    let nas = server.nas_with(Some(&server.dir.join("ca.pem")), 1);
    let error = nas.pools().await.unwrap_err();
    assert!(matches!(error, ProviderError::Timeout(_)), "{error:?}");
    // Only that part: the others came over the same connection.
    assert_eq!(nas.machines().await.unwrap()[0].name, "nas");
    assert_eq!(nas.disks().await.unwrap().len(), 3);
}

#[tokio::test]
async fn parts_read_at_once_are_one_sign_in_and_later_another() {
    let server = serve(Nas::default()).await;
    let mut nas = server.nas();
    nas.kept_for = Duration::from_millis(500);
    let signed_in = || {
        let methods = server.methods();
        methods.iter().filter(|m| *m == "auth.login_ex").count()
    };
    let (machines, pools, disks, alerts) =
        tokio::join!(nas.machines(), nas.pools(), nas.disks(), nas.alerts());
    assert_eq!(machines.unwrap().len(), 1);
    assert_eq!(pools.unwrap().len(), 3);
    assert_eq!(disks.unwrap().len(), 3);
    assert_eq!(alerts.unwrap().len(), 2);
    assert_eq!(signed_in(), 1);
    assert_eq!(server.methods().len(), 7, "a connection, a sign-in, five");
    tokio::time::sleep(nas.kept_for).await;
    nas.pools().await.unwrap();
    assert_eq!(signed_in(), 2);
    assert_eq!(server.nas().kept_for, KEPT_FOR);
}

#[tokio::test]
async fn a_refused_sign_in_is_not_tried_again_by_each_part() {
    let server = serve(Nas {
        login: "AUTH_ERR",
        ..Nas::default()
    })
    .await;
    let nas = server.nas();
    let (machines, pools, disks, alerts) =
        tokio::join!(nas.machines(), nas.pools(), nas.disks(), nas.alerts());
    for error in [
        machines.unwrap_err(),
        pools.unwrap_err(),
        disks.unwrap_err(),
        alerts.unwrap_err(),
    ] {
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error:?}");
    }
    assert_eq!(server.methods(), ["/api/current", "auth.login_ex"]);
}

#[tokio::test]
async fn a_reader_that_gives_up_leaves_the_others_their_turn() {
    let server = serve(Nas {
        silent: "alert.list",
        ..Nas::default()
    })
    .await;
    let nas = server.nas_with(Some(&server.dir.join("ca.pem")), 1);
    let hasty = tokio::time::timeout(Duration::from_millis(300), nas.pools());
    let (hasty, patient) = tokio::join!(hasty, nas.pools());
    assert!(hasty.is_err());
    assert_eq!(patient.unwrap().len(), 3);
}

#[tokio::test]
async fn disks_are_shown_without_temperatures_that_never_come() {
    let server = serve(Nas {
        silent: "disk.temperatures",
        ..Nas::default()
    })
    .await;
    let nas = server.nas_with(Some(&server.dir.join("ca.pem")), 1);
    let disks = nas.disks().await.unwrap();
    assert_eq!(disks.len(), 3);
    assert!(disks.iter().all(|disk| disk.temperature_celsius.is_none()));
}

#[tokio::test]
async fn an_unknown_certificate_or_an_empty_key_stops_before_the_sign_in() {
    let server = serve(Nas::default()).await;
    let error = server.nas_with(None, 5).alerts().await.unwrap_err();
    assert!(matches!(error, ProviderError::Unreachable(_)), "{error:?}");
    std::fs::write(server.dir.join("key"), "\n").unwrap();
    let error = server.nas().alerts().await.unwrap_err();
    assert!(error.message().contains("key file is empty"), "{error}");
    assert!(server.methods().is_empty());
}

#[tokio::test]
async fn the_registry_refuses_plain_http_before_any_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let built = |url: String, options: &str| {
        let raw = format!(
            "[[services]]\nid = \"nas\"\nadapter = \"truenas\"\nurl = \"{url}\"\n\
             token_file = \"/run/k\"\n[services.options]\n{options}\n"
        );
        let config = Config::from_toml(&raw).unwrap();
        build(&config.services, &HttpSettings::default())
    };
    let user = "username = \"paapeos\"";
    let error = built(format!("http://127.0.0.1:{port}"), user)
        .err()
        .expect("refused");
    assert!(error.contains("services \"nas\""), "{error}");
    assert!(error.contains("https://"), "{error}");
    let connected = tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept());
    assert!(connected.await.is_err(), "nothing connected");

    let https = format!("https://127.0.0.1:{port}");
    let error = built(https.clone(), "").err().expect("refused");
    assert!(error.contains("options.username"), "{error}");
    let (providers, services) = built(https, user).expect("builds");
    assert_eq!(
        services[0].capabilities,
        [Capability::Machines, Capability::Alerts]
    );
    assert_eq!(providers.machines.len(), 1);
    assert_eq!(providers.alerts.len(), 1);
}

#[test]
fn places_are_filled_from_the_arguments_and_html_is_taken_out() {
    let filled = |template: &str, args: Value| fill(template, &args);
    assert_eq!(filled("%s and %d", json!(["a", 2])), "a and 2");
    assert_eq!(filled("pool %r", json!("tank")), "pool tank");
    assert_eq!(filled("100%% of %(x)s", json!({"x": "it"})), "100% of it");
    // No value: the place stays as written.
    assert_eq!(filled("%(gone)s at 5%", json!({})), "%(gone)s at 5%");
    assert_eq!(filled("ab%", Value::Null), "ab%");
    assert_eq!(
        plain("a<br>b <ul><li>c</li></ul> 1 < 2 > 0"),
        "a b c 1 < 2 > 0"
    );
}
