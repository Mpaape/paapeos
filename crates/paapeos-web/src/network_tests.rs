//! The network services over HTTP and MCP: who may read and act, what a
//! refusal looks like, and that query logs reach nobody they should not.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::Providers;
use paapeos_core::network::access::{ConfigFormat, Endpoint};
use paapeos_core::network::{
    AccessPath, DnsFilter, Enrolment, FilterStatus, ListKind, LocalRecord, NameCount, NameRule,
    Peer, Protection, QueryEntry, Source,
};
use paapeos_core::ports::{AuditLog, ProviderResult};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
/// What a device browsed, in the fake filter's query log only.
const BROWSED: &str = "very-private.example.org";
const DEVICE: &str = "192.0.2.44";

/// A filter in memory, for these tests only.
#[derive(Default)]
struct Filter {
    paused: Mutex<Option<u64>>,
}

#[paapeos_core::async_trait]
impl DnsFilter for Filter {
    async fn status(&self) -> ProviderResult<FilterStatus> {
        let paused = *self.paused.lock().unwrap();
        Ok(FilterStatus {
            protection: if paused.is_some() {
                Protection::Paused
            } else {
                Protection::On
            },
            resumes_in_seconds: paused,
            queries: 100,
            blocked: 20,
        })
    }
    async fn top_blocked(&self, _count: usize) -> ProviderResult<Vec<NameCount>> {
        Ok(vec![NameCount {
            name: "ads.example.org".into(),
            count: 20,
        }])
    }
    async fn records(&self) -> ProviderResult<Vec<LocalRecord>> {
        Ok(Vec::new())
    }
    async fn rules(&self) -> ProviderResult<Vec<NameRule>> {
        Ok(Vec::new())
    }
    async fn pause(&self, duration: Duration) -> ProviderResult<()> {
        *self.paused.lock().unwrap() = Some(duration.as_secs());
        Ok(())
    }
    async fn resume(&self) -> ProviderResult<()> {
        *self.paused.lock().unwrap() = None;
        Ok(())
    }
    async fn add_record(&self, _record: &LocalRecord) -> ProviderResult<()> {
        Ok(())
    }
    async fn remove_record(&self, _record: &LocalRecord) -> ProviderResult<()> {
        Ok(())
    }
    async fn set_rule(&self, _name: &str, _list: Option<ListKind>) -> ProviderResult<()> {
        Ok(())
    }
    async fn queries(&self, _limit: usize) -> ProviderResult<Vec<QueryEntry>> {
        Ok(vec![QueryEntry {
            at: Some(1_800_000_000),
            client: DEVICE.into(),
            name: BROWSED.into(),
            blocked: false,
        }])
    }
}

const PRIVATE_KEY: &str = "WG-PRIVATE-KEY-SHOWN-ONCE";

/// A mesh in memory, for these tests only.
struct Mesh;

#[paapeos_core::async_trait]
impl AccessPath for Mesh {
    fn kind(&self) -> paapeos_core::network::AccessKind {
        paapeos_core::network::AccessKind::Mesh
    }
    async fn peers(&self) -> ProviderResult<Vec<Peer>> {
        Ok(vec![Peer {
            id: "12".into(),
            name: "ana-laptop".into(),
            owner: Some("ana".into()),
            addresses: vec!["100.64.0.1".into()],
            online: Some(true),
            last_seen: Some(1_800_000_000),
            enabled: true,
            key_expiry: None,
            routes: None,
        }])
    }
    async fn endpoint(&self) -> ProviderResult<Option<Endpoint>> {
        Ok(Some(Endpoint {
            host: "vpn.example.org".into(),
            addresses: vec!["100.80.0.1".parse().unwrap()],
        }))
    }
    async fn enrol(&self, device: &str) -> ProviderResult<Enrolment> {
        Ok(Enrolment {
            device: device.into(),
            peer: Some("13".into()),
            format: ConfigFormat::WireguardFile,
            config: format!("[Interface]\nPrivateKey = {PRIVATE_KEY}\n"),
            expires: None,
        })
    }
    async fn revoke(&self, _peer: &str) -> ProviderResult<()> {
        Ok(())
    }
}

/// A firewall in memory, for these tests only.
struct Edge;

#[paapeos_core::async_trait]
impl paapeos_core::network::Firewall for Edge {
    async fn zones(&self) -> ProviderResult<Vec<paapeos_core::network::firewall::Zone>> {
        Ok(vec![paapeos_core::network::firewall::Zone {
            id: "wan".into(),
            name: "WAN".into(),
            outside: true,
        }])
    }
    async fn rules(&self) -> ProviderResult<Vec<paapeos_core::network::firewall::FirewallRule>> {
        Ok(Vec::new())
    }
    async fn forwards(&self) -> ProviderResult<Vec<paapeos_core::network::firewall::PortForward>> {
        Ok(vec![paapeos_core::network::firewall::PortForward {
            id: "f1".into(),
            enabled: true,
            zone: "wan".into(),
            protocol: "tcp".into(),
            source: "any".into(),
            port: "443".into(),
            target: "192.0.2.10".into(),
            target_port: String::new(),
            description: "web".into(),
        }])
    }
    async fn certificates(
        &self,
    ) -> ProviderResult<Vec<paapeos_core::network::firewall::Certificate>> {
        Ok(vec![paapeos_core::network::firewall::Certificate {
            name: "Web GUI".into(),
            subject: "fw.example.org".into(),
            expires: paapeos_core::model::time::now_unix() + 86_400,
            in_use: Some(true),
        }])
    }
}

struct Lab {
    router: Router,
    store: Arc<MemoryStore>,
}

fn lab(query_log: bool) -> Lab {
    lab_with(query_log, false)
}

fn lab_with(query_log: bool, remote_access: bool) -> Lab {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        filters: vec![Source::new(
            "dns",
            "Home DNS",
            Arc::new(Filter::default()) as Arc<dyn DnsFilter>,
        )],
        access: vec![Source::new(
            "vpn",
            "Family mesh",
            Arc::new(Mesh) as Arc<dyn AccessPath>,
        )],
        firewalls: vec![Source::new(
            "edge",
            "Edge firewall",
            Arc::new(Edge) as Arc<dyn paapeos_core::network::Firewall>,
        )],
        ..Providers::default()
    };
    let network = paapeos_core::config::Network {
        query_log,
        remote_access,
        ..paapeos_core::config::Network::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_network(network)
        .with_audit(store.clone());
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    Lab { router, store }
}

async fn call(
    lab: &Lab,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &Value,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let response = lab
        .router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn pause(confirm: bool) -> Value {
    json!({ "action": { "action": "pause_filtering", "source": "dns", "minutes": 10 }, "confirm": confirm })
}

#[tokio::test]
async fn a_viewer_reads_and_only_a_confirming_operator_acts() {
    let lab = lab(false);
    let (status, body) = call(&lab, "GET", "/api/v1/network", Some(VIEWER), &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json_of(&body)["filters"][0]["status"]["data"]["protection"],
        "on"
    );
    let (status, body) = call(
        &lab,
        "GET",
        "/api/v1/network/filters/dns",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json_of(&body)["top_blocked"]["data"][0]["name"],
        "ads.example.org"
    );
    let (status, _) = call(
        &lab,
        "GET",
        "/api/v1/network/filters/nope",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(&lab, "POST", "/api/v1/network/actions", None, &pause(true)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = call(
        &lab,
        "POST",
        "/api/v1/network/actions",
        Some(VIEWER),
        &pause(true),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(json_of(&body)["event"]["outcome"]["result"], "refused");
    let (status, body) = call(
        &lab,
        "POST",
        "/api/v1/network/actions",
        Some(OPERATOR),
        &pause(false),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(json_of(&body)["event"]["outcome"]["detail"]
        .as_str()
        .unwrap()
        .contains("not confirmed"));
    let (status, body) = call(
        &lab,
        "POST",
        "/api/v1/network/actions",
        Some(OPERATOR),
        &pause(true),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = call(&lab, "GET", "/api/v1/network", Some(VIEWER), &Value::Null).await;
    assert_eq!(
        json_of(&body)["filters"][0]["status"]["data"]["protection"],
        "paused",
        "the module is read again after a change"
    );
    let events = lab.store.recent(10).await.unwrap();
    assert_eq!(events.len(), 4, "two refusals, then requested and done");
    let (status, _) = call(
        &lab,
        "POST",
        "/api/v1/network/actions",
        Some(OPERATOR),
        &json!({ "action": { "action": "open_port", "source": "dns" }, "confirm": true }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an unknown action is not read"
    );
}

#[tokio::test]
async fn the_query_log_is_off_by_default_and_never_reaches_agents() {
    let off = lab(false);
    let (status, _) = call(
        &off,
        "GET",
        "/api/v1/network/filters/dns/queries",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let lab = lab(true);
    let (status, _) = call(
        &lab,
        "GET",
        "/api/v1/network/filters/dns/queries",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(
        &lab,
        "GET",
        "/api/v1/network/filters/dns/queries?limit=5",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains(BROWSED),
        "an operator who turned it on sees it"
    );

    // Nowhere else: the context for agents, the MCP tools, the audit log.
    let (_, context) = call(
        &lab,
        "GET",
        "/context.md?detail=full",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    assert!(
        context.contains("Home DNS") || context.contains("dns"),
        "{context}"
    );
    let mut seen = vec![context];
    for (tool, arguments) in [
        ("lab_context", json!({ "detail": "full" })),
        ("network", json!({})),
        ("network_filter", json!({ "id": "dns" })),
    ] {
        let (_, answer) = call(
            &lab,
            "POST",
            "/mcp",
            Some(OPERATOR),
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": tool, "arguments": arguments } }),
        )
        .await;
        assert!(answer.contains("\"result\""), "{tool}: {answer}");
        seen.push(answer);
    }
    let audit = serde_json::to_string(&lab.store.recent(50).await.unwrap()).unwrap();
    assert!(audit.contains("network.queries.read"));
    seen.push(audit);
    for text in seen {
        assert!(!text.contains(BROWSED), "a browsed name leaked: {text}");
        assert!(!text.contains(DEVICE), "a device leaked: {text}");
    }
}

#[tokio::test]
async fn an_agent_acts_through_mcp_only_with_confirm() {
    let lab = lab(false);
    let act = |confirm: bool| {
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "network_act", "arguments": {
                    "action": { "action": "list_name", "source": "dns", "name": "ads.example.org", "list": "allow" },
                    "confirm": confirm } } })
    };
    let (_, answer) = call(&lab, "POST", "/mcp", Some(OPERATOR), &act(false)).await;
    let answer = json_of(&answer);
    assert_eq!(answer["result"]["isError"], true);
    let (_, answer) = call(&lab, "POST", "/mcp", Some(OPERATOR), &act(true)).await;
    let answer = json_of(&answer);
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    assert_eq!(
        answer["result"]["structuredContent"]["event"]["action"],
        "network.name.list"
    );
}

#[tokio::test]
async fn every_front_end_opens_a_filter_and_runs_its_commands() {
    let lab = lab(false);
    let (status, body) = call(
        &lab,
        "GET",
        "/api/v1/ui/network",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Everything is being filtered"), "{body}");
    assert!(!body.contains("pause_filtering"), "no button for a viewer");
    let (_, body) = call(
        &lab,
        "GET",
        "/api/v1/ui/network",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    assert!(body.contains("pause_filtering"), "a button for an operator");

    let open = json!({ "kind": "network_filter", "source": "dns" });
    let (status, body) = call(&lab, "POST", "/api/v1/ui/open", Some(VIEWER), &open).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("Most blocked names"));
    let missing = json!({ "kind": "network_filter", "source": "nope" });
    let (status, _) = call(&lab, "POST", "/api/v1/ui/open", Some(VIEWER), &missing).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let pause = json!({ "command": { "action": "network",
        "act": { "action": "pause_filtering", "source": "dns", "minutes": 15 } } });
    let (status, body) = call(&lab, "POST", "/api/v1/commands", Some(VIEWER), &pause).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(&lab, "POST", "/api/v1/commands", Some(OPERATOR), &pause).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["target"]["module"], "network");
    let (_, body) = call(
        &lab,
        "GET",
        "/api/v1/ui/network",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert!(body.contains("Filtering is paused on Home DNS"), "{body}");

    let form = json!({ "command": { "action": "network_form", "source": "dns", "form": "add_record" },
        "fields": { "name": "nas.example.org" } });
    let (status, _) = call(&lab, "POST", "/api/v1/commands", Some(OPERATOR), &form).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the address is missing"
    );
    let form = json!({ "command": { "action": "network_form", "source": "dns", "form": "add_record" },
        "fields": { "name": "nas.example.org", "answer": "192.0.2.10" } });
    let (status, body) = call(&lab, "POST", "/api/v1/commands", Some(OPERATOR), &form).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json_of(&body)["target"]["kind"], "network_filter");
}

fn enrol_body() -> Value {
    json!({ "action": { "action": "enrol_device", "source": "vpn", "device": "tablet" }, "confirm": true })
}

#[tokio::test]
async fn a_device_is_let_in_only_when_the_owner_allows_it_and_its_key_is_shown_once() {
    let off = lab(false);
    let (status, body) = call(
        &off,
        "POST",
        "/api/v1/network/actions",
        Some(OPERATOR),
        &enrol_body(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("remote_access"));
    assert!(!body.contains(PRIVATE_KEY));
    let (_, page) = call(
        &off,
        "POST",
        "/api/v1/ui/open",
        Some(OPERATOR),
        &json!({ "kind": "network_access", "source": "vpn" }),
    )
    .await;
    assert!(
        page.contains("remote_access = true"),
        "the place says how to turn it on"
    );
    assert!(!page.contains("enrol_device"), "and offers no form");

    let lab = lab_with(false, true);
    let (status, body) = call(
        &lab,
        "POST",
        "/api/v1/network/actions",
        Some(VIEWER),
        &enrol_body(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!body.contains(PRIVATE_KEY));
    let (status, body) = call(
        &lab,
        "POST",
        "/api/v1/network/actions",
        Some(OPERATOR),
        &enrol_body(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(json_of(&body)["enrolment"]["config"]
        .as_str()
        .unwrap()
        .contains(PRIVATE_KEY));

    // Through a screen's form: one secret block, to draw once.
    let form = json!({ "command": { "action": "network_form", "source": "vpn", "form": "enrol_device" },
        "fields": { "device": "phone" } });
    let (status, body) = call(&lab, "POST", "/api/v1/commands", Some(OPERATOR), &form).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer = json_of(&body);
    assert_eq!(answer["screen"]["blocks"][0]["type"], "secret");
    assert_eq!(answer["screen"]["blocks"][0]["qr"], true);

    // An agent cannot enrol: the key would enter its context.
    let (_, answer) = call(&lab, "POST", "/mcp", Some(OPERATOR), &json!({ "jsonrpc": "2.0", "id": 3,
        "method": "tools/call", "params": { "name": "network_act", "arguments": {
            "action": { "action": "enrol_device", "source": "vpn", "device": "agent-made" }, "confirm": true } } })).await;
    assert_eq!(json_of(&answer)["result"]["isError"], true);
    assert!(!answer.contains(PRIVATE_KEY));

    // Nor does the catalog: an operation would keep the key.
    let arguments = json!({ "arguments": {
        "action": { "action": "enrol_device", "source": "vpn", "device": "agent-made" }, "confirm": true } });
    let (status, answer) = call(
        &lab,
        "POST",
        "/api/v1/actions/network_act",
        Some(OPERATOR),
        &arguments,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert!(!answer.contains(PRIVATE_KEY));

    // Nowhere else afterwards.
    let audit = serde_json::to_string(&lab.store.recent(50).await.unwrap()).unwrap();
    assert!(audit.contains("network.access.enrol"));
    assert!(
        !audit.contains("agent-made"),
        "the agent's attempt never reached the use case"
    );
    let (_, context) = call(
        &lab,
        "GET",
        "/context.md?detail=full",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    let (_, network) = call(&lab, "GET", "/api/v1/network", Some(OPERATOR), &Value::Null).await;
    for text in [audit, context, network] {
        assert!(!text.contains(PRIVATE_KEY), "the key was kept: {text}");
    }
}

#[tokio::test]
async fn the_network_screen_counts_devices_and_says_why_a_way_in_cannot_work() {
    let lab = lab(false);
    let (_, body) = call(&lab, "GET", "/api/v1/network", Some(VIEWER), &Value::Null).await;
    let access = &json_of(&body)["access"][0];
    assert_eq!(access["probe"]["data"]["works"], false);
    assert_eq!(access["probe"]["data"]["issues"][0]["issue"], "shared_nat");
    let (_, screen) = call(
        &lab,
        "GET",
        "/api/v1/ui/network",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert!(screen.contains("Devices connected"), "{screen}");
    assert!(screen.contains("shared NAT"));
    let (status, place) = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(OPERATOR),
        &json!({ "kind": "network_access", "source": "vpn" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(place.contains("1 device connected"), "{place}");
    assert!(
        place.contains("revoke_peer"),
        "an operator can take a device out"
    );
    let (status, body) = call(&lab, "POST", "/api/v1/network/actions", Some(OPERATOR),
        &json!({ "action": { "action": "revoke_peer", "source": "vpn", "peer": "12" }, "confirm": true })).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "revoking needs no remote access: {body}"
    );
    let (status, _) = call(
        &lab,
        "GET",
        "/api/v1/network/access/nope",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_firewall_is_shown_in_plain_words_and_never_changed() {
    let lab = lab(false);
    let (_, body) = call(
        &lab,
        "GET",
        "/api/v1/network/firewalls/edge",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    let view = json_of(&body);
    assert_eq!(view["exposure"]["data"][0]["to"], "192.0.2.10");
    assert_eq!(view["leases"]["state"], "not_configured");
    let (_, screen) = call(
        &lab,
        "GET",
        "/api/v1/ui/network",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    assert!(screen.contains("Edge firewall"), "{screen}");
    let (status, place) = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(OPERATOR),
        &json!({ "kind": "network_firewall", "source": "edge" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        place.contains("Anyone on the internet can reach 192.0.2.10 on TCP port 443, through WAN."),
        "{place}"
    );
    assert!(place.contains("does not change it"));
    assert!(place.contains("ends soon"));
    assert!(
        !place.contains("\"command\""),
        "no button or form on a firewall: {place}"
    );
    let (_, context) = call(&lab, "GET", "/context.md", Some(VIEWER), &Value::Null).await;
    assert!(
        context.contains("open to the outside on WAN: tcp 443 from any to 192.0.2.10"),
        "{context}"
    );
    assert!(context.contains("certificate Web GUI (fw.example.org) ends"));
    let (status, _) = call(
        &lab,
        "GET",
        "/api/v1/network/firewalls/nope",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
