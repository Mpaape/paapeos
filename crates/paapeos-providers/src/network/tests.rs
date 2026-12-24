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
    /// The body as text, for the forms that are not JSON.
    raw: String,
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
        raw: String::from_utf8_lossy(&body).into_owned(),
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

/// A file of its own for each call: tests run at once, and two that wrote
/// the same file truncated it under each other's reads.
fn password_file(files: &tempfile::TempDir, name: &str, password: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = files
        .path()
        .join(format!("paapeos-network-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}-{call}"));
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

async fn adguard(files: &tempfile::TempDir, rules: &[&str]) -> (AdGuardHome, Arc<Fake>) {
    let (url, fake) = serve(adguard_answer, rules).await;
    let login = Login {
        username: "ana".into(),
        password_file: password_file(files, "adguard", "secret"),
    };
    (
        AdGuardHome::new(reqwest::Client::new(), &url, Some(login)),
        fake,
    )
}

#[tokio::test]
async fn adguard_reads_a_pause_its_counts_and_its_lists() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (filter, _) = adguard(
        &files,
        &["||ads.example.org^", "@@||ok.example.org^", "/regex/"],
    )
    .await;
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (filter, fake) = adguard(&files, &["# mine", "||ads.example.org^", "/regex/"]).await;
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (filter, fake) = adguard(&files, &[]).await;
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (url, _) = serve(adguard_answer, &[]).await;
    let login = Login {
        username: "ana".into(),
        password_file: password_file(&files, "adguard-wrong", "nope"),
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

async fn pihole(files: &tempfile::TempDir, password: &str) -> (PiHole, Arc<Fake>) {
    let (url, fake) = serve(pihole_answer, &[]).await;
    let file = password_file(files, &format!("pihole-{password}"), password);
    (PiHole::new(reqwest::Client::new(), &url, Some(file)), fake)
}

#[tokio::test]
async fn pihole_signs_in_reads_and_always_signs_out() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (filter, fake) = pihole(&files, "app-password").await;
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (filter, fake) = pihole(&files, "app-password").await;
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    let (filter, fake) = pihole(&files, "wrong").await;
    assert!(matches!(
        filter.status().await,
        Err(ProviderError::Unauthorized(_))
    ));
    assert_eq!(fake.paths(), vec!["POST /api/auth"]);
}

/// Pi-hole 2026.12.0 counts the passwords it is checking within a second and
/// answers 429 to the fourth, right or wrong.
#[tokio::test]
async fn pihole_read_five_ways_at_once_signs_in_one_at_a_time() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CHECKING: AtomicUsize = AtomicUsize::new(0);
    async fn sign_in() -> Response {
        let checking = CHECKING.fetch_add(1, Ordering::SeqCst) + 1;
        tokio::time::sleep(Duration::from_millis(30)).await;
        CHECKING.fetch_sub(1, Ordering::SeqCst);
        if checking > 3 {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        }
        axum::Json(json!({"session": {"valid": true, "sid": "sid-1"}})).into_response()
    }
    let (_, fake) = serve(pihole_answer, &[]).await;
    let app = axum::Router::new()
        .route("/api/auth", axum::routing::post(sign_in).delete(handle))
        .fallback(handle)
        .with_state(fake);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let file = password_file(&files, "pihole-at-once", "app-password");
    let filter = PiHole::new(reqwest::Client::new(), &url, Some(file));
    let (status, top, records, rules, leases) = tokio::join!(
        filter.status(),
        filter.top_blocked(10),
        filter.records(),
        filter.rules(),
        filter.leases()
    );
    assert!(status.is_ok(), "{status:?}");
    assert!(top.is_ok(), "{top:?}");
    assert!(records.is_ok(), "{records:?}");
    assert!(rules.is_ok(), "{rules:?}");
    assert!(leases.is_ok(), "{leases:?}");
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use super::headscale::Headscale;
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(headscale_answer, &[]).await;
    let mesh = Headscale::new(
        reqwest::Client::new(),
        &url,
        Some("https://vpn.example.org"),
        Some("family".into()),
        password_file(&files, "headscale", "hs-api-key"),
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
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use super::headscale::Headscale;
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(headscale_answer, &[]).await;
    let mesh = Headscale::new(
        reqwest::Client::new(),
        &url,
        None,
        None,
        password_file(&files, "headscale-2", "hs-api-key"),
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
        // The same for a client that is not there.
        ("DELETE", path) if path.starts_with("/api/client/") => {
            (StatusCode::OK, json!({"success": true}))
        }
        _ => (StatusCode::NOT_FOUND, Value::Null),
    }
}

#[tokio::test]
async fn wg_easy_lists_enrols_with_a_configuration_and_revokes() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use super::wg_easy::{Login, WgEasy};
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(wg_easy_answer, &[]).await;
    let tunnel = WgEasy::new(
        reqwest::Client::new(),
        &url,
        Some("192.0.2.80:51820".into()),
        Login {
            username: "admin".into(),
            password_file: password_file(&files, "wg", "wg-password"),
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
    assert!(fake.paths().contains(&"DELETE /api/client/1".to_string()));
    assert!(matches!(
        tunnel.revoke("99").await,
        Err(ProviderError::NotFound(_))
    ));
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

// OPNsense 26.7, as docs.opnsense.org/development/api describes its core API.
fn opnsense_answer(_fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
    // "key:secret" in base64.
    if seen.auth.as_deref() != Some("Basic a2V5OnNlY3JldA==") {
        return (
            StatusCode::UNAUTHORIZED,
            json!({"status": 401, "message": "Authentication Failed"}),
        );
    }
    if seen.method != "GET" {
        return (StatusCode::METHOD_NOT_ALLOWED, Value::Null);
    }
    match seen.path.as_str() {
        "/api/firewall/filter/get_interface_list" => (
            StatusCode::OK,
            json!({"floating": {"label": "Floating", "items": [{"value": "", "label": "Any"}]},
                   "groups": {"label": "Groups", "items": []},
                   "interfaces": {"label": "Interfaces", "items": [
                       {"value": "wan", "label": "WAN", "type": "interface"},
                       {"value": "lan", "label": "LAN", "type": "interface"}]}}),
        ),
        "/api/firewall/filter/search_rule" => (
            StatusCode::OK,
            json!({"total": 3, "rowCount": 3, "current": 1, "rows": [
                {"uuid": "r1", "enabled": "1", "action": "pass", "interface": "wan", "direction": "in",
                 "protocol": "TCP", "source_net": "any", "source_not": "0", "destination_net": "192.0.2.10",
                 "destination_not": "0", "destination_port": "443", "description": "web"},
                {"uuid": "r2", "enabled": "1", "action": "pass", "interface": "lan", "direction": "in",
                 "protocol": "any", "source_net": "lan", "source_not": "0", "destination_net": "any",
                 "destination_not": "0", "destination_port": "", "description": "LAN out"},
                {"uuid": "r3", "enabled": "0", "action": "pass", "interface": "wan", "direction": "in",
                 "protocol": "TCP", "source_net": "any", "destination_net": "192.0.2.11",
                 "destination_port": "22", "description": "old ssh"}]}),
        ),
        "/api/firewall/d_nat/search_rule" => (
            StatusCode::OK,
            json!({"rows": [{"uuid": "f1", "disabled": "0", "interface": "wan", "protocol": "udp",
                   "source.network": "any", "destination.port": "51820", "target": "192.0.2.61",
                   "local-port": "51820", "descr": "WireGuard"}]}),
        ),
        "/api/kea/leases4/search" => (
            StatusCode::OK,
            json!({"total": 1, "rows": [{"address": "192.0.2.30", "hwaddr": "00:11:22:33:44:77",
                   "hostname": "printer", "expire": 1_800_000_000u64, "state": 0}]}),
        ),
        "/api/trust/cert/search" => (
            StatusCode::OK,
            json!({"rows": [
                {"descr": "Web GUI", "commonname": "fw.example.org", "valid_to": "1800000000", "in_use": "1"},
                {"descr": "No dates", "commonname": "x"}]}),
        ),
        _ => (
            StatusCode::NOT_FOUND,
            json!({"errorMessage": "Endpoint not found"}),
        ),
    }
}

#[tokio::test]
async fn opnsense_reads_rules_forwards_leases_and_certificates_and_says_what_is_open() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use super::opnsense::OpnSense;
    use paapeos_core::network::firewall::{exposure, RuleAction};
    use paapeos_core::network::Firewall;
    let (url, fake) = serve(opnsense_answer, &[]).await;
    let file = password_file(&files, "opnsense", "");
    std::fs::write(&file, "key=key\nsecret=secret\n").unwrap();
    let firewall = OpnSense::new(reqwest::Client::new(), &url, file, vec!["wan".into()]);
    let zones = firewall.zones().await.unwrap();
    assert_eq!(zones.len(), 2, "the floating entry is not a zone");
    assert!(zones[0].outside && !zones[1].outside);
    let rules = firewall.rules().await.unwrap();
    assert_eq!(rules[0].action, RuleAction::Pass);
    assert!(!rules[2].enabled);
    let forwards = firewall.forwards().await.unwrap();
    assert_eq!(forwards[0].target_port, "51820");
    let open = exposure(&zones, &rules, &forwards);
    assert_eq!(
        open.len(),
        2,
        "the forward and the web rule; not the LAN rule nor the old one"
    );
    assert_eq!(open[1].to, "192.0.2.10");
    assert_eq!(
        firewall.leases().await.unwrap()[0].host.as_deref(),
        Some("printer")
    );
    let certificates = firewall.certificates().await.unwrap();
    assert_eq!(
        certificates.len(),
        1,
        "a certificate without dates is left out"
    );
    assert_eq!(certificates[0].expires, 1_800_000_000);
    assert!(
        fake.seen().iter().all(|seen| seen.method == "GET"),
        "it only reads"
    );
}

#[tokio::test]
async fn an_older_opnsense_has_no_forwards_and_a_wrong_key_is_unauthorized() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use super::opnsense::{credentials, OpnSense};
    use paapeos_core::network::Firewall;
    fn older(fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
        if seen.path == "/api/firewall/d_nat/search_rule" {
            return (StatusCode::NOT_FOUND, Value::Null);
        }
        opnsense_answer(fake, seen)
    }
    let (url, _) = serve(older, &[]).await;
    let file = password_file(&files, "opnsense-old", "key:secret");
    let firewall = OpnSense::new(reqwest::Client::new(), &url, file, vec!["wan".into()]);
    assert!(matches!(
        firewall.forwards().await,
        Err(ProviderError::Unsupported(_))
    ));
    let wrong = OpnSense::new(
        reqwest::Client::new(),
        &url,
        password_file(&files, "opnsense-wrong", "key:nope"),
        Vec::new(),
    );
    assert!(matches!(
        wrong.rules().await,
        Err(ProviderError::Unauthorized(_))
    ));
    assert!(credentials("nothing here").is_err());
}

// The Tailscale API v2, as its OpenAPI description (`?outputOpenapiSchema=true`)
// and tailscale.com/kb/1215/oauth-clients describe it.
const TS_DEVICES: &str = "/tailnet/-/devices?fields=all";

fn tailscale_devices() -> Value {
    json!({"devices": [
        {"addresses": ["100.87.74.78", "fd7a:115c:a1e0:ac82:4843:ca90:697d:c36e"],
         "id": "92960230385", "nodeId": "n292kg92CNTRL", "user": "ana@example.org",
         "name": "laptop.tailfe8c.ts.net", "hostname": "laptop", "clientVersion": "v1.90.0",
         "updateAvailable": false, "os": "linux", "created": "2026-01-01T05:23:30Z",
         "connectedToControl": true, "keyExpiryDisabled": false,
         "expires": "2027-06-30T04:44:05Z", "authorized": true, "isExternal": false,
         "machineKey": "", "nodeKey": "nodekey:01234567890abcdef", "blocksIncomingConnections": false,
         "enabledRoutes": [], "advertisedRoutes": [], "tags": [], "tailnetLockError": "",
         "tailnetLockKey": "", "sshEnabled": false, "isEphemeral": false,
         "clientConnectivity": {"endpoints": ["192.0.2.30:41641"], "mappingVariesByDestIP": false,
             "latency": {"Dallas": {"latencyMs": 60.4}}, "clientSupports": {"hairPinning": null, "ipv6": false,
             "pcp": false, "pmp": false, "udp": true, "upnp": false}}},
        {"addresses": ["100.87.74.79"], "id": "92960230386", "nodeId": "n393kg93CNTRL",
         "user": "ana@example.org", "name": "router.tailfe8c.ts.net", "hostname": "router",
         "os": "linux", "connectedToControl": true, "keyExpiryDisabled": true,
         "expires": "0001-01-01T00:00:00Z", "authorized": true,
         "advertisedRoutes": ["192.0.2.0/24", "198.51.100.0/24", "0.0.0.0/0", "::/0"],
         "enabledRoutes": ["192.0.2.0/24", "0.0.0.0/0", "::/0"], "tags": ["tag:router"]},
        {"addresses": ["100.87.74.80"], "id": "92960230387", "nodeId": "n494kg94CNTRL",
         "user": "bia@example.org", "name": "old-phone.tailfe8c.ts.net", "hostname": "old-phone",
         "os": "android", "connectedToControl": false, "lastSeen": "2026-02-01T10:00:00Z",
         "keyExpiryDisabled": false, "expires": "2026-03-01T00:00:00Z", "authorized": true,
         "advertisedRoutes": [], "enabledRoutes": [], "tags": []},
        {"addresses": ["100.87.74.81"], "id": "92960230388", "nodeId": "n595kg95CNTRL",
         "user": "bia@example.org", "name": "new-tv.tailfe8c.ts.net", "hostname": "new-tv",
         "os": "linux", "connectedToControl": false, "keyExpiryDisabled": false,
         "expires": "2027-06-30T04:44:05Z", "authorized": false, "tags": []}
    ]})
}

fn tailscale_keys() -> Value {
    json!({"keys": [
        {"id": "kAuth1CNTRL", "keyType": "auth", "expirySeconds": 7_776_000,
         "created": "2026-10-01T00:00:00Z", "expires": "2026-12-30T00:00:00Z",
         "capabilities": {"devices": {"create": {"reusable": false, "ephemeral": false,
             "preauthorized": true, "tags": ["tag:router"]}}},
         "description": "router", "userId": "uAna1CNTRL"},
        {"id": "kApi1CNTRL", "keyType": "api", "expirySeconds": 7_776_000,
         "created": "2026-01-01T00:00:00Z", "expires": "2026-04-01T00:00:00Z",
         "scopes": ["all:read"], "description": "", "userId": "uAna1CNTRL"},
        {"id": "kOld1CNTRL"}
    ]})
}

fn tailscale_answer(_fake: &Fake, seen: &Seen) -> (StatusCode, Value) {
    if seen.method == "POST" && seen.path == "/oauth/token" {
        return if seen.raw.contains("client_id=kClient1CNTRL")
            && seen.raw.contains("client_secret=tskey-client-SECRET")
        {
            (
                StatusCode::OK,
                json!({"access_token": "tskey-api-FROM-OAUTH", "token_type": "Bearer",
                       "expires_in": 3600, "scope": "devices:core:read"}),
            )
        } else {
            (
                StatusCode::UNAUTHORIZED,
                json!({"message": "invalid client"}),
            )
        };
    }
    if !matches!(
        seen.auth.as_deref(),
        Some("Bearer tskey-api-READ" | "Bearer tskey-api-FROM-OAUTH")
    ) {
        return (
            StatusCode::UNAUTHORIZED,
            json!({"message": "API token invalid"}),
        );
    }
    match (seen.method.as_str(), seen.path.as_str()) {
        ("GET", TS_DEVICES) => (StatusCode::OK, tailscale_devices()),
        ("GET", "/tailnet/-/keys") => (StatusCode::OK, tailscale_keys()),
        ("GET", "/tailnet/-/keys/kOld1CNTRL") => (
            StatusCode::OK,
            json!({"id": "kOld1CNTRL", "key": "", "keyType": "auth",
                   "created": "2025-01-01T00:00:00Z", "expires": "2025-04-01T00:00:00Z",
                   "invalid": true}),
        ),
        // A tailnet the token does not belong to.
        ("GET", path) if path.starts_with("/tailnet/T9999CNTRL/") => (
            StatusCode::NOT_FOUND,
            json!({"message": "tailnet not found"}),
        ),
        // An answer cut short by a proxy.
        ("GET", path) if path.starts_with("/tailnet/Tbroken/") => {
            (StatusCode::OK, json!("{\"devices\": [{\"nodeId\": "))
        }
        // An answer far longer than any tailnet's.
        ("GET", path) if path.starts_with("/tailnet/Thuge/") => (
            StatusCode::OK,
            Value::String(" ".repeat(super::tailscale::DEVICES_MAX + 1)),
        ),
        _ => (StatusCode::NOT_FOUND, json!({"message": "not found"})),
    }
}

fn tailscale_with(
    files: &tempfile::TempDir,
    url: &str,
    tailnet: Option<&str>,
    token: &str,
) -> super::tailscale::Tailscale {
    super::tailscale::Tailscale::new(
        reqwest::Client::new(),
        Some(url),
        tailnet.map(str::to_string),
        super::tailscale::Credential {
            token_file: password_file(files, "tailscale", token),
            oauth_client_id: None,
        },
    )
}

#[tokio::test]
async fn tailscale_reads_who_is_in_what_they_offer_and_when_keys_end() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use paapeos_core::network::access::{KeyExpiry, KeyKind};
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(tailscale_answer, &[]).await;
    let tailnet = tailscale_with(&files, &url, None, "tskey-api-READ");
    assert!(tailnet.read_only());
    let peers = tailnet.peers().await.unwrap();
    assert_eq!(fake.paths(), vec![format!("GET {TS_DEVICES}")]);
    assert_eq!(peers.len(), 4);

    let laptop = &peers[0];
    assert_eq!(laptop.id, "n292kg92CNTRL", "the preferred id, nodeId");
    assert_eq!(laptop.name, "laptop");
    assert_eq!(laptop.owner.as_deref(), Some("ana@example.org"));
    assert_eq!(laptop.addresses.len(), 2);
    assert_eq!(laptop.online, Some(true));
    assert_eq!(laptop.key_expiry, Some(KeyExpiry::At { at: 1_814_330_645 }));
    assert!(laptop.enabled);
    assert_eq!(laptop.routes.as_deref(), Some(&[][..]), "offers nothing");

    let router = &peers[1];
    assert_eq!(router.owner.as_deref(), Some("tag:router"), "a tag owns it");
    assert_eq!(router.key_expiry, Some(KeyExpiry::Never));
    let routes = router.routes.as_ref().unwrap();
    assert_eq!(routes.len(), 4);
    assert!(routes
        .iter()
        .any(|r| r.prefix == "192.0.2.0/24" && r.approved));
    assert!(
        routes
            .iter()
            .any(|r| r.prefix == "198.51.100.0/24" && !r.approved),
        "advertised and waiting for approval"
    );
    assert!(routes.iter().filter(|r| r.is_exit()).all(|r| r.approved));

    let old = &peers[2];
    assert_eq!(old.online, Some(false));
    assert!(old.last_seen.is_some());
    assert!(!old.enabled, "its key ended");

    let tv = &peers[3];
    assert!(!tv.enabled, "not approved by an administrator yet");
    assert!(tv.routes.is_none(), "the answer did not say what it offers");

    let keys = tailnet.keys().await.unwrap();
    assert_eq!(keys.len(), 3);
    assert_eq!(keys[0].kind, KeyKind::Auth);
    assert_eq!(keys[0].description.as_deref(), Some("router"));
    assert_eq!(keys[0].expires, Some(1_798_588_800));
    assert_eq!(keys[1].kind, KeyKind::Api);
    assert_eq!(keys[1].description, None, "an empty description is none");
    assert_eq!(keys[2].id, "kOld1CNTRL");
    assert_eq!(
        keys[2].expires,
        Some(1_743_465_600),
        "read again on its own"
    );
    assert!(fake
        .paths()
        .contains(&"GET /tailnet/-/keys/kOld1CNTRL".to_string()));
    assert!(fake
        .seen()
        .iter()
        .all(|seen| seen.auth.as_deref() == Some("Bearer tskey-api-READ")));
}

#[tokio::test]
async fn tailscale_never_enrols_nor_revokes() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(tailscale_answer, &[]).await;
    let tailnet = tailscale_with(&files, &url, None, "tskey-api-READ");
    assert!(matches!(
        tailnet.enrol("tablet").await,
        Err(ProviderError::Unsupported(_))
    ));
    assert!(matches!(
        tailnet.revoke("n292kg92CNTRL").await,
        Err(ProviderError::Unsupported(_))
    ));
    assert!(fake.seen().is_empty(), "nothing was asked");
}

#[tokio::test]
async fn tailscale_signs_in_with_an_oauth_client_and_keeps_its_token() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use paapeos_core::network::AccessPath;
    let (url, fake) = serve(tailscale_answer, &[]).await;
    let tailnet = super::tailscale::Tailscale::new(
        reqwest::Client::new(),
        Some(&url),
        None,
        super::tailscale::Credential {
            token_file: password_file(&files, "tailscale-oauth", "tskey-client-SECRET"),
            oauth_client_id: Some("kClient1CNTRL".into()),
        },
    );
    assert_eq!(tailnet.peers().await.unwrap().len(), 4);
    assert_eq!(tailnet.peers().await.unwrap().len(), 4);
    assert_eq!(
        fake.paths(),
        vec![
            "POST /oauth/token".to_string(),
            format!("GET {TS_DEVICES}"),
            format!("GET {TS_DEVICES}"),
        ],
        "one token for both reads"
    );
    assert!(fake.seen()[1..]
        .iter()
        .all(|seen| seen.auth.as_deref() == Some("Bearer tskey-api-FROM-OAUTH")));

    let (url, _) = serve(tailscale_answer, &[]).await;
    let wrong = super::tailscale::Tailscale::new(
        reqwest::Client::new(),
        Some(&url),
        None,
        super::tailscale::Credential {
            token_file: password_file(&files, "tailscale-oauth-2", "tskey-client-WRONG"),
            oauth_client_id: Some("kClient1CNTRL".into()),
        },
    );
    assert!(matches!(
        wrong.peers().await,
        Err(ProviderError::Unauthorized(_))
    ));
}

#[tokio::test]
async fn tailscale_says_what_went_wrong_and_never_makes_a_list_up() {
    let files = tempfile::TempDir::with_prefix("paapeos-network-").unwrap();
    use paapeos_core::network::AccessPath;
    let (url, _) = serve(tailscale_answer, &[]).await;
    let wrong = tailscale_with(&files, &url, None, "tskey-api-WRONG");
    assert!(matches!(
        wrong.peers().await,
        Err(ProviderError::Unauthorized(_))
    ));
    assert!(matches!(
        wrong.keys().await,
        Err(ProviderError::Unauthorized(_))
    ));
    let elsewhere = tailscale_with(&files, &url, Some("T9999CNTRL"), "tskey-api-READ");
    assert!(matches!(
        elsewhere.peers().await,
        Err(ProviderError::NotFound(_))
    ));
    let broken = tailscale_with(&files, &url, Some("Tbroken"), "tskey-api-READ");
    assert!(matches!(
        broken.peers().await,
        Err(ProviderError::Invalid(_))
    ));
    let huge = tailscale_with(&files, &url, Some("Thuge"), "tskey-api-READ");
    match huge.peers().await {
        Err(ProviderError::Invalid(message)) => assert!(message.contains("longer than")),
        other => panic!("a body too long was read: {other:?}"),
    }
    // A body without the list is an error, never an empty tailnet.
    assert!(super::tailscale::parse_devices(&json!({"message": "x"}), 0).is_err());
    assert!(super::tailscale::parse_token(&json!({"token_type": "Bearer"})).is_err());
}

#[test]
fn a_tailscale_device_without_the_fields_says_it_does_not_know() {
    // With `fields=default` the API gives no state, no expiry, no routes.
    let body = json!({"devices": [{"addresses": ["100.64.0.1"], "id": "1", "nodeId": "nA1CNTRL",
        "user": "ana@example.org", "name": "box.tailfe8c.ts.net", "hostname": "box",
        "clientVersion": "v1.90.0", "updateAvailable": false, "os": "linux"}]});
    let peers = super::tailscale::parse_devices(&body, 0).unwrap();
    assert_eq!(peers[0].online, None);
    assert_eq!(peers[0].key_expiry, None);
    assert_eq!(peers[0].routes, None);
    assert!(peers[0].enabled, "nothing says it cannot come in");
}

#[tokio::test]
async fn tailscale_fails_like_every_adapter() {
    use crate::fake::{check_failures, Reply};
    use paapeos_core::network::AccessPath;
    let routes = || {
        vec![
            (
                "GET /tailnet/-/devices",
                Reply::json(tailscale_devices().to_string()),
            ),
            (
                "GET /tailnet/-/keys",
                Reply::json(json!({"keys": []}).to_string()),
            ),
        ]
    };
    let read = |client, url: String, token| async move {
        let tailnet = super::tailscale::Tailscale::new(
            client,
            Some(&url),
            None,
            super::tailscale::Credential {
                token_file: token,
                oauth_client_id: None,
            },
        );
        let peers = tailnet.peers().await?;
        let keys = tailnet.keys().await?;
        Ok((peers.len(), keys.len()))
    };
    check_failures(routes, 0, super::tailscale::DEVICES_MAX, read).await;
    check_failures(routes, 1, super::tailscale::KEYS_MAX, read).await;
}
