//! The network adapters against fake servers that answer as each
//! product's documentation says (fakes for the tests only).

use super::adguard::{self, AdGuardHome, Login};
use super::pihole::{self, PiHole};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::network::{DnsFilter, ListKind, LocalRecord, Protection};
use paapeos_core::ports::ProviderError;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One request a fake saw: method, path with query, auth headers, body.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    auth: Option<String>,
    sid: Option<String>,
    body: Value,
}

type Answer = fn(&Fake, &Seen) -> (StatusCode, Value);

struct Fake {
    seen: Mutex<Vec<Seen>>,
    rules: Mutex<Vec<String>>,
    answer: Answer,
}

impl Fake {
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
    fn paths(&self) -> Vec<String> {
        self.seen()
            .into_iter()
            .map(|seen| format!("{} {}", seen.method, seen.path))
            .collect()
    }
}

async fn handle(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    };
    let seen = Seen {
        method: method.to_string(),
        path: uri
            .path_and_query()
            .map_or_else(String::new, ToString::to_string),
        auth: header("authorization"),
        sid: header("x-ftl-sid"),
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    };
    fake.seen.lock().unwrap().push(seen.clone());
    let (status, value) = (fake.answer)(&fake, &seen);
    if value.is_null() {
        status.into_response()
    } else if let Value::String(file) = value {
        // A file, as `application/octet-stream`.
        (status, file).into_response()
    } else {
        (status, axum::Json(value)).into_response()
    }
}

async fn serve(answer: Answer, rules: &[&str]) -> (String, Arc<Fake>) {
    let fake = Arc::new(Fake {
        seen: Mutex::new(Vec::new()),
        rules: Mutex::new(rules.iter().map(|rule| (*rule).to_string()).collect()),
        answer,
    });
    let app = axum::Router::new()
        .fallback(handle)
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{address}"), fake)
}

fn password_file(name: &str, password: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("paapeos-network-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, format!("{password}\n")).unwrap();
    path
}

// AdGuard Home, as `openapi/openapi.yaml` (v1.0.2) describes it.
fn adguard_answer(fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
    // "ana:secret" in base64.
    if seen.auth.as_deref() != Some("Basic YW5hOnNlY3JldA==") {
        return (StatusCode::UNAUTHORIZED, Value::Null);
    }
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", "/control/status") => (
            StatusCode::OK,
            json!({"dns_addresses": ["192.0.2.53"], "dns_port": 53, "http_port": 80,
                   "protection_enabled": false, "protection_disabled_duration": 299_500,
                   "running": true, "version": "v1.0.2", "language": "en"}),
        ),
        ("GET", "/control/stats") => (
            StatusCode::OK,
            json!({"time_units": "hours", "num_dns_queries": 400, "num_blocked_filtering": 100,
                   "top_blocked_domains": [{"ads.example.org": 70}, {"t.example.org": 30}],
                   "top_clients": [{"192.0.2.44": 300}]}),
        ),
        ("GET", "/control/rewrite/list") => (
            StatusCode::OK,
            json!([{"domain": "nas.example.org", "answer": "192.0.2.10", "enabled": true},
                   {"domain": "old.example.org", "answer": "192.0.2.11", "enabled": false}]),
        ),
        ("GET", "/control/filtering/status") => (
            StatusCode::OK,
            json!({"enabled": true, "user_rules": *fake.rules.lock().unwrap()}),
        ),
        ("POST", "/control/filtering/set_rules") => {
            let rules = seen.body["rules"]
                .as_array()
                .unwrap()
                .iter()
                .map(|rule| rule.as_str().unwrap().to_string())
                .collect();
            *fake.rules.lock().unwrap() = rules;
            (StatusCode::OK, Value::Null)
        }
        ("POST", "/control/protection" | "/control/rewrite/add" | "/control/rewrite/delete") => {
            (StatusCode::OK, Value::Null)
        }
        ("GET", "/control/dhcp/status") => (
            StatusCode::OK,
            json!({"enabled": true, "interface_name": "eth0",
                   "leases": [{"mac": "00:11:22:33:44:55", "ip": "192.0.2.22", "hostname": "laptop", "expires": "2026-12-18T10:00:00Z"}],
                   "static_leases": [{"mac": "00:11:22:33:44:66", "ip": "192.0.2.23", "hostname": "printer"}]}),
        ),
        ("GET", "/control/querylog?limit=5") => (
            StatusCode::OK,
            json!({"data": [{"client": "192.0.2.44", "client_info": {"name": "", "disallowed": false, "disallowed_rule": "", "whois": {}},
                             "question": {"name": "ads.example.org", "type": "A", "class": "IN"},
                             "reason": "FilteredBlackList", "time": "2026-12-17T10:00:00Z"}]}),
        ),
        _ => (StatusCode::NOT_FOUND, Value::Null),
    }
}

async fn adguard(rules: &[&str]) -> (AdGuardHome, Arc<Fake>) {
    let (url, fake) = serve(adguard_answer, rules).await;
    let login = Login {
        username: "ana".into(),
        password_file: password_file("adguard", "secret"),
    };
    (
        AdGuardHome::new(reqwest::Client::new(), &url, Some(login)),
        fake,
    )
}

#[tokio::test]
async fn adguard_reads_a_pause_its_counts_and_its_lists() {
    let (filter, _) = adguard(&["||ads.example.org^", "@@||ok.example.org^", "/regex/"]).await;
    let status = filter.status().await.unwrap();
    assert_eq!(status.protection, Protection::Paused);
    assert_eq!(status.resumes_in_seconds, Some(300));
    assert_eq!(status.blocked_percent(), 25.0);
    let top = filter.top_blocked(1).await.unwrap();
    assert_eq!(
        (top[0].name.as_str(), top[0].count),
        ("ads.example.org", 70)
    );
    let records = filter.records().await.unwrap();
    assert_eq!(records.len(), 1, "a rewrite that is off is not answered");
    let rules = filter.rules().await.unwrap();
    assert_eq!(rules.len(), 2, "a rule paapeOS did not write is not read");
    assert_eq!(rules[1].list, ListKind::Allow);
    let leases = filter.leases().await.unwrap();
    assert_eq!(leases.len(), 2);
    assert_eq!(leases[0].expires, None, "a static lease never ends");
    assert!(leases[1].expires.is_some());
    let queries = filter.queries(5).await.unwrap();
    assert!(queries[0].blocked);
    assert_eq!(queries[0].client, "192.0.2.44");
}

#[tokio::test]
async fn adguard_pauses_in_milliseconds_and_keeps_the_owners_other_rules() {
    let (filter, fake) = adguard(&["# mine", "||ads.example.org^", "/regex/"]).await;
    filter.pause(Duration::from_secs(600)).await.unwrap();
    filter.resume().await.unwrap();
    filter
        .set_rule("ads.example.org", Some(ListKind::Allow))
        .await
        .unwrap();
    assert_eq!(
        *fake.rules.lock().unwrap(),
        vec!["# mine", "/regex/", "@@||ads.example.org^"]
    );
    filter.set_rule("ads.example.org", None).await.unwrap();
    assert_eq!(*fake.rules.lock().unwrap(), vec!["# mine", "/regex/"]);
    let seen = fake.seen();
    assert_eq!(seen[0].body, json!({"enabled": false, "duration": 600_000}));
    assert_eq!(seen[1].body, json!({"enabled": true}));
}

#[tokio::test]
async fn adguard_removes_only_a_record_it_has() {
    let (filter, fake) = adguard(&[]).await;
    let missing = LocalRecord {
        name: "nas.example.org".into(),
        answer: "192.0.2.99".into(),
    };
    assert!(matches!(
        filter.remove_record(&missing).await,
        Err(ProviderError::NotFound(_))
    ));
    let present = LocalRecord {
        answer: "192.0.2.10".into(),
        ..missing
    };
    filter.remove_record(&present).await.unwrap();
    assert!(fake
        .paths()
        .contains(&"POST /control/rewrite/delete".to_string()));
}

#[tokio::test]
async fn adguard_with_a_wrong_password_is_unauthorized() {
    let (url, _) = serve(adguard_answer, &[]).await;
    let login = Login {
        username: "ana".into(),
        password_file: password_file("adguard-wrong", "nope"),
    };
    let filter = AdGuardHome::new(reqwest::Client::new(), &url, Some(login));
    assert!(matches!(
        filter.status().await,
        Err(ProviderError::Unauthorized(_))
    ));
}

#[test]
fn adguard_rules_are_read_only_in_the_two_forms_it_writes() {
    assert_eq!(
        adguard::read_rule("@@||ok.example.org^").unwrap().list,
        ListKind::Allow
    );
    assert!(adguard::read_rule("||a.example^$important").is_none());
    assert!(adguard::read_rule("||*.example^").is_none());
    assert!(adguard::parse_status(&json!({}), &json!({})).is_err());
}

// Pi-hole 6, as the FTL API specification (6.0, FTL v6.9) describes it.
fn pihole_answer(fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
    if seen.method == "POST" && seen.path == "/api/auth" {
        return if seen.body["password"] == "app-password" {
            (
                StatusCode::OK,
                json!({"session": {"valid": true, "totp": false, "sid": "sid-1", "csrf": "c", "validity": 300}}),
            )
        } else {
            (
                StatusCode::UNAUTHORIZED,
                json!({"session": {"valid": false, "sid": null}}),
            )
        };
    }
    if seen.sid.as_deref() != Some("sid-1") {
        return (
            StatusCode::UNAUTHORIZED,
            json!({"error": {"key": "unauthorized"}}),
        );
    }
    let _ = fake;
    match (seen.method.as_str(), seen.path.as_str()) {
        ("DELETE", "/api/auth") => (StatusCode::NO_CONTENT, Value::Null),
        ("GET", "/api/dns/blocking") => (
            StatusCode::OK,
            json!({"blocking": "enabled", "timer": null, "took": 0.001}),
        ),
        ("GET", "/api/stats/summary") => (
            StatusCode::OK,
            json!({"queries": {"total": 1000, "blocked": 345, "percent_blocked": 34.5}, "clients": {"active": 3}}),
        ),
        ("GET", "/api/stats/top_domains?blocked=true&count=10") => (
            StatusCode::OK,
            json!({"domains": [{"domain": "ads.example.org", "count": 80}], "total_queries": 1000, "blocked_queries": 345}),
        ),
        ("GET", "/api/config/dns/hosts") => (
            StatusCode::OK,
            json!({"config": {"dns": {"hosts": ["192.0.2.10 nas.example.org nas", "192.0.2.12 tv.example.org"]}}}),
        ),
        ("GET", "/api/domains") => (
            StatusCode::OK,
            json!({"domains": [
                {"domain": "ads.example.org", "type": "deny", "kind": "exact", "enabled": true},
                {"domain": "(^|\\.)x\\.example$", "type": "deny", "kind": "regex", "enabled": true},
                {"domain": "ok.example.org", "type": "allow", "kind": "exact", "enabled": true}]}),
        ),
        ("POST", "/api/dns/blocking") => {
            (StatusCode::OK, json!({"blocking": "disabled", "timer": 60}))
        }
        ("PUT", "/api/config/dns/hosts/192.0.2.10%20nas.example.org") => {
            (StatusCode::CREATED, Value::Null)
        }
        ("DELETE", "/api/config/dns/hosts/192.0.2.10%20nas.example.org") => {
            (StatusCode::NO_CONTENT, Value::Null)
        }
        ("DELETE", "/api/domains/allow/exact/ads.example.org") => (
            StatusCode::NOT_FOUND,
            json!({"error": {"key": "not_found"}}),
        ),
        ("DELETE", "/api/domains/deny/exact/ads.example.org") => {
            (StatusCode::NO_CONTENT, Value::Null)
        }
        ("POST", "/api/domains/allow/exact") => (
            StatusCode::CREATED,
            json!({"processed": {"success": [{"item": "ads.example.org"}], "errors": []}}),
        ),
        ("GET", "/api/config/dhcp/active") => (
            StatusCode::OK,
            json!({"config": {"dhcp": {"active": true}}}),
        ),
        ("GET", "/api/dhcp/leases") => (
            StatusCode::OK,
            json!({"leases": [{"expires": 0, "name": "printer", "hwaddr": "00:11:22:33:44:66", "ip": "192.0.2.23", "clientid": "x"},
                              {"expires": 1_800_000_000u64, "name": "*", "hwaddr": "00:11:22:33:44:55", "ip": "192.0.2.22", "clientid": "y"}]}),
        ),
        _ => (
            StatusCode::NOT_FOUND,
            json!({"error": {"key": "not_found"}}),
        ),
    }
}

async fn pihole(password: &str) -> (PiHole, Arc<Fake>) {
    let (url, fake) = serve(pihole_answer, &[]).await;
    let file = password_file(&format!("pihole-{password}"), password);
    (PiHole::new(reqwest::Client::new(), &url, Some(file)), fake)
}

#[tokio::test]
async fn pihole_signs_in_reads_and_always_signs_out() {
    let (filter, fake) = pihole("app-password").await;
    let status = filter.status().await.unwrap();
    assert_eq!(status.protection, Protection::On);
    assert_eq!((status.queries, status.blocked), (1000, 345));
    let paths = fake.paths();
    assert_eq!(paths.first().unwrap(), "POST /api/auth");
    assert_eq!(
        paths.last().unwrap(),
        "DELETE /api/auth",
        "a seat is given back"
    );
    assert_eq!(filter.top_blocked(10).await.unwrap()[0].count, 80);
    let records = filter.records().await.unwrap();
    assert_eq!(records.len(), 3, "one item can name several hosts");
    let rules = filter.rules().await.unwrap();
    assert_eq!(rules.len(), 2, "regular expressions are not read as names");
    let leases = filter.leases().await.unwrap();
    assert_eq!(leases[0].expires, None, "0 never ends");
    assert_eq!(leases[1].host, None);
}

#[tokio::test]
async fn pihole_changes_through_its_documented_calls() {
    let (filter, fake) = pihole("app-password").await;
    filter.pause(Duration::from_secs(60)).await.unwrap();
    let record = LocalRecord {
        name: "nas.example.org".into(),
        answer: "192.0.2.10".into(),
    };
    filter.add_record(&record).await.unwrap();
    filter.remove_record(&record).await.unwrap();
    filter
        .set_rule("ads.example.org", Some(ListKind::Allow))
        .await
        .unwrap();
    let seen = fake.seen();
    let pause = seen
        .iter()
        .find(|seen| seen.method == "POST" && seen.path == "/api/dns/blocking")
        .unwrap();
    assert_eq!(pause.body, json!({"blocking": false, "timer": 60}));
    let added = seen
        .iter()
        .find(|seen| seen.path == "/api/domains/allow/exact")
        .unwrap();
    assert_eq!(added.body["domain"], "ads.example.org");
    let signed_in = seen.iter().filter(|seen| seen.path == "/api/auth").count();
    assert_eq!(signed_in, 8, "four sessions, each opened and closed");
}

#[tokio::test]
async fn pihole_with_a_wrong_password_is_unauthorized() {
    let (filter, fake) = pihole("wrong").await;
    assert!(matches!(
        filter.status().await,
        Err(ProviderError::Unauthorized(_))
    ));
    assert_eq!(fake.paths(), vec!["POST /api/auth"]);
}

#[test]
fn pihole_queries_say_what_was_blocked() {
    let body = json!({"queries": [
        {"time": 1_581_907_871.5, "domain": "ads.example.org", "status": "GRAVITY", "client": {"ip": "192.0.2.44", "name": null}},
        {"time": 1_581_907_872.0, "domain": "example.org", "status": "FORWARDED", "client": {"ip": "192.0.2.45", "name": "desk"}}]});
    let queries = pihole::parse_queries(&body).unwrap();
    assert!(queries[0].blocked && !queries[1].blocked);
    assert_eq!(queries[1].client, "desk");
    assert!(pihole::parse_status(&json!({"blocking": "failed"}), &json!({})).is_err());
}

// Headscale v0.29.8, as `headscale.swagger.json` describes `/api/v1`.
fn headscale_answer(_fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
    if seen.auth.as_deref() != Some("Bearer hs-api-key") {
        return (
            StatusCode::UNAUTHORIZED,
            json!({"code": 16, "message": "Unauthorized"}),
        );
    }
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", "/api/v1/node") => (
            StatusCode::OK,
            json!({"nodes": [
                {"id": "12", "name": "laptop", "givenName": "ana-laptop", "user": {"id": "3", "name": "ana"},
                 "ipAddresses": ["100.64.0.1", "fd7a:115c:a1e0::1"], "online": true,
                 "lastSeen": "2026-12-17T10:00:00Z", "expiry": "0001-01-01T00:00:00Z"},
                {"id": "13", "name": "old-phone", "givenName": "", "user": {"id": "3", "name": "ana"},
                 "ipAddresses": ["100.64.0.2"], "online": false,
                 "lastSeen": "2026-01-01T10:00:00Z", "expiry": "2026-02-01T00:00:00Z"}]}),
        ),
        ("GET", "/api/v1/user?name=family") => (
            StatusCode::OK,
            json!({"users": [{"id": "7", "name": "family"}]}),
        ),
        ("POST", "/api/v1/preauthkey")
            if seen.body["user"] == "7" && seen.body["reusable"] == false =>
        {
            (
                StatusCode::OK,
                json!({"preAuthKey": {"user": {"id": "7", "name": "family"}, "id": "9", "key": "hskey-ONE-TIME-SECRET",
                   "reusable": false, "ephemeral": false, "used": false}}),
            )
        }
        ("DELETE", "/api/v1/node/12") => (StatusCode::OK, json!({})),
        ("DELETE", _) => (
            StatusCode::NOT_FOUND,
            json!({"code": 5, "message": "node not found"}),
        ),
        _ => (StatusCode::NOT_FOUND, Value::Null),
    }
}

#[tokio::test]
async fn headscale_lists_enrols_with_a_single_use_key_and_revokes() {
    use super::headscale::Headscale;
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(headscale_answer, &[]).await;
    let mesh = Headscale::new(
        reqwest::Client::new(),
        &url,
        Some("https://vpn.example.org"),
        Some("family".into()),
        password_file("headscale", "hs-api-key"),
    );
    let peers = mesh.peers().await.unwrap();
    assert_eq!(peers[0].name, "ana-laptop");
    assert_eq!(peers[0].owner.as_deref(), Some("ana"));
    assert_eq!(peers[0].online, Some(true));
    assert!(peers[0].enabled, "year 1 means it never expires");
    assert_eq!(peers[1].name, "old-phone");
    assert!(!peers[1].enabled, "an expired node cannot come in");
    let enrolment = mesh.enrol("tablet").await.unwrap();
    assert_eq!(
        enrolment.config,
        "tailscale up --login-server https://vpn.example.org --authkey hskey-ONE-TIME-SECRET --hostname tablet"
    );
    assert!(enrolment.expires.is_some());
    let asked = fake
        .seen()
        .into_iter()
        .find(|seen| seen.path == "/api/v1/preauthkey")
        .unwrap();
    assert_eq!(asked.body["ephemeral"], false);
    assert!(asked.body["expiration"].as_str().unwrap().ends_with('Z'));
    mesh.revoke("12").await.unwrap();
    assert!(matches!(
        mesh.revoke("99").await,
        Err(ProviderError::NotFound(_))
    ));
    let endpoint = mesh.endpoint().await.unwrap().unwrap();
    assert_eq!(endpoint.host, "vpn.example.org");
}

#[tokio::test]
async fn headscale_without_a_user_does_not_enrol() {
    use super::headscale::Headscale;
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(headscale_answer, &[]).await;
    let mesh = Headscale::new(
        reqwest::Client::new(),
        &url,
        None,
        None,
        password_file("headscale-2", "hs-api-key"),
    );
    assert!(matches!(
        mesh.enrol("x").await,
        Err(ProviderError::Invalid(_))
    ));
    assert!(fake.seen().is_empty(), "nothing was asked");
}

const WG_CONFIG: &str = "[Interface]\nPrivateKey = WG-PRIVATE-KEY-SECRET\nAddress = 10.8.0.3/24\n\n[Peer]\nPublicKey = abc\nEndpoint = vpn.example.org:51820\n";

// wg-easy v15.5.0, as its server's routes under `src/server/api/client` answer.
fn wg_easy_answer(_fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
    // "admin:wg-password" in base64.
    if seen.auth.as_deref() != Some("Basic YWRtaW46d2ctcGFzc3dvcmQ=") {
        return (StatusCode::UNAUTHORIZED, json!({"statusCode": 401}));
    }
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", "/api/client") => (
            StatusCode::OK,
            json!([
                {"id": 1, "name": "phone", "ipv4Address": "10.8.0.2", "ipv6Address": "fdcc::2", "enabled": true,
                 "publicKey": "pk", "latestHandshakeAt": "2026-12-17T10:00:00.000Z", "transferRx": 1, "transferTx": 2},
                {"id": 2, "name": "laptop", "ipv4Address": "10.8.0.4", "enabled": false, "latestHandshakeAt": null}
            ]),
        ),
        ("POST", "/api/client") if seen.body["name"] == "tablet" => {
            (StatusCode::OK, json!({"success": true, "clientId": 5}))
        }
        ("POST", "/api/client") => (StatusCode::OK, json!({"success": true, "clientId": 6})),
        ("GET", "/api/client/5/configuration") => (StatusCode::OK, json!(WG_CONFIG)),
        ("GET", "/api/client/6/configuration") => (StatusCode::INTERNAL_SERVER_ERROR, Value::Null),
        ("DELETE", "/api/client/1" | "/api/client/6") => (StatusCode::OK, json!({"success": true})),
        _ => (StatusCode::NOT_FOUND, Value::Null),
    }
}

#[tokio::test]
async fn wg_easy_lists_enrols_with_a_configuration_and_revokes() {
    use super::wg_easy::{Login, WgEasy};
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(wg_easy_answer, &[]).await;
    let tunnel = WgEasy::new(
        reqwest::Client::new(),
        &url,
        Some("192.0.2.80:51820".into()),
        Login {
            username: "admin".into(),
            password_file: password_file("wg", "wg-password"),
        },
    );
    let peers = tunnel.peers().await.unwrap();
    assert_eq!(peers[0].id, "1");
    assert_eq!(peers[0].addresses, vec!["10.8.0.2", "fdcc::2"]);
    assert_eq!(peers[1].online, Some(false));
    assert!(!peers[1].enabled);
    let enrolment = tunnel.enrol("tablet").await.unwrap();
    assert_eq!(enrolment.peer.as_deref(), Some("5"));
    assert_eq!(enrolment.config, WG_CONFIG);
    // A configuration that cannot be read leaves no device behind.
    assert!(tunnel.enrol("broken").await.is_err());
    assert!(fake.paths().contains(&"DELETE /api/client/6".to_string()));
    tunnel.revoke("1").await.unwrap();
    let endpoint = tunnel.endpoint().await.unwrap().unwrap();
    assert_eq!(
        endpoint.addresses,
        vec!["192.0.2.80".parse::<std::net::IpAddr>().unwrap()]
    );
}

#[test]
fn hosts_and_ports_are_read_from_urls_and_pairs() {
    use super::host_and_port;
    assert_eq!(
        host_and_port("https://vpn.example.org", 1),
        Some(("vpn.example.org".into(), 443))
    );
    assert_eq!(
        host_and_port("vpn.example.org:51820", 1),
        Some(("vpn.example.org".into(), 51820))
    );
    assert_eq!(
        host_and_port("[2001:db8::1]:5", 1),
        Some(("2001:db8::1".into(), 5))
    );
    assert_eq!(host_and_port("192.0.2.1", 7), Some(("192.0.2.1".into(), 7)));
}
