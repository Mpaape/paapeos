use super::*;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::exposure::reach::SignInBy;
use paapeos_core::exposure::House;
use paapeos_core::forward_auth::AskedAt;
use std::sync::{Arc, Mutex};

/// What a real Caddy 2.11 runs with the owner's Caddyfile of
/// `.github/live/reach/caddy.sh`, the hashes of passwords left out.
fn recorded() -> Value {
    serde_json::from_str(include_str!("../../../tests/fixtures/caddy/config.json")).unwrap()
}

fn front() -> Front {
    Front {
        addresses: vec!["192.0.2.10:443".into()],
        sees_clients: Some(true),
    }
}

fn routes(config: &Value) -> Vec<Route> {
    let machine = "192.0.2.10".parse().ok();
    sites(config)
        .iter()
        .map(|site| site.route(&front(), machine))
        .collect()
}

fn net(text: &str) -> Network {
    Network::parse(text).unwrap()
}

fn target(config: &Value, service: &str, host: &str, reach: Reach) -> Target {
    let mut routes = routes(config);
    routes.retain(|route| route.hosts.iter().any(|h| h == host));
    Target {
        service: service.into(),
        url: Some(format!("http://{host}")),
        reach,
        house: House {
            domains: Vec::new(),
            networks: vec![net("192.0.2.0/24")],
        },
        vpn: vec![net("100.64.0.0/10")],
        routes,
        namespaces: Vec::new(),
    }
}

const WIKI: &str = "wiki.home.example.org";

/// One server with `routes`.
fn server(routes: Value) -> Value {
    json!({ "apps": { "http": { "servers": { "web": { "listen": [":443"], "routes": routes } } } } })
}

fn proxy_to(dial: &str) -> Value {
    json!({ "handler": "reverse_proxy", "upstreams": [{ "dial": dial }] })
}

fn site(host: &str, handle: Value) -> Value {
    json!({ "match": [{ "host": [host] }], "handle": handle, "terminal": true })
}

/// Why no reach is applied to the site of `host`.
fn refused(config: &Value, host: &str) -> Option<Refusal> {
    let target = target(config, "wiki", host, Reach::House);
    changes(config, &target, Some(&target.allowed()))
        .unwrap()
        .err()
}

#[test]
fn sites_become_routes_with_what_is_in_front_of_them() {
    let routes = routes(&recorded());
    let named = |name: &str| {
        let of = |r: &&Route| r.name == name;
        routes.iter().find(of).unwrap_or_else(|| panic!("{name}"))
    };
    assert_eq!(routes.len(), 9, "neither a redirect nor a fixed answer");
    let wiki = named("srv0/wiki.home.example.org");
    assert_eq!(wiki.hosts, [WIKI]);
    assert_eq!(wiki.backends, ["192.0.2.21:80"]);
    assert_eq!(wiki.addresses, ["192.0.2.10:443"]);
    assert_eq!(
        (wiki.sign_in, wiki.client_address),
        (Some(false), Some(true))
    );
    assert!(wiki.allow_list.is_empty());
    let photos = named("srv0/photos.home.example.org");
    assert_eq!(photos.hosts.len(), 2);
    assert_eq!(photos.sign_in, Some(true));
    // forward_auth: a sign-in, not a place it sends to.
    let tasks = named("srv0/tasks.home.example.org");
    assert_eq!(tasks.sign_in, Some(true));
    assert_eq!(tasks.backends, ["192.0.2.25:80"]);
    // A host inside the site of a wildcard is a site of its own.
    let notes = named("srv0/notes.lab.example.org");
    assert_eq!(notes.backends, ["192.0.2.23:80"]);
    let private = named("srv0/private.home.example.org");
    assert_eq!(private.allow_list, [net("192.0.2.0/24")]);
    // One of its two ways in has no sign-in.
    let half = named("srv0/half.home.example.org");
    assert_eq!(half.backends, ["192.0.2.27:3000", "192.0.2.28:3000"]);
    assert_eq!(half.sign_in, Some(false));
    assert!(named("srv0/files.home.example.org").backends.is_empty());
    // The proxy's own machine, with its address.
    assert_eq!(named("srv1/:8081").backends, ["192.0.2.10:3000"]);
}

/// The address the lines of the settings page had Caddy ask.
const ASKED: &str = "http://paapeos.internal:18090/forward-auth";

/// Recorded by the same script, with a site that asks as those lines say.
fn asking() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/caddy/forward-auth.json"
    ))
    .unwrap()
}

fn site_of<'a>(routes: &'a [Route], host: &str) -> &'a Route {
    let of = |r: &&Route| r.hosts.iter().any(|h| h == host);
    routes.iter().find(of).unwrap_or_else(|| panic!("{host}"))
}

#[test]
fn a_route_says_which_forward_authentication_it_asks() {
    let own = AskedAt::new(&[ASKED.into()], None);
    let read = routes(&asking());
    let diary = site_of(&read, "diary.home.example.org");
    assert_eq!(diary.asks, [vec![ASKED.to_string()]]);
    assert_eq!(own.judge(diary), Some(SignInBy::ThisServer));
    assert_eq!(diary.tls, Some(false));
    let tasks = site_of(&read, "tasks.home.example.org");
    assert_eq!(
        tasks.asks,
        [vec!["http://192.0.2.24:80/verify".to_string()]]
    );
    assert_eq!(own.judge(tasks), Some(SignInBy::Other));
    let photos = site_of(&read, "photos.home.example.org");
    assert_eq!(own.judge(photos), Some(SignInBy::Other));
    assert_eq!(own.judge(site_of(&read, WIKI)), None);
}

/// A site without a host answers before the sites written after it, and only
/// before those.
#[test]
fn a_site_without_a_host_may_take_what_comes_after_it() {
    let paths = json!({ "match": [{ "path": ["/outpost/*"] }], "handle": [proxy_to("192.0.2.26:80")], "terminal": true });
    let wiki = site(WIKI, json!([proxy_to("192.0.2.21:80")]));
    let taken = |config: Value| -> Vec<String> {
        let read = routes(&config);
        let open = read.iter().find(|route| route.hosts.is_empty());
        open.expect("the site without a host").may_take.clone()
    };
    assert_eq!(taken(server(json!([paths, wiki]))), [WIKI]);
    assert!(taken(server(json!([wiki, paths]))).is_empty());
    // The rest of a site, after what it says of one host.
    let rest = json!([{ "handle": [{ "handler": "subroute", "routes": [
        wiki, { "handle": [proxy_to("192.0.2.26:80")] }
    ] }] }]);
    assert!(taken(server(rest)).is_empty());
}

/// Unless Caddy tells the other server the method, the path, the host and
/// the scheme it has itself, a browser can say what the question is about.
#[test]
fn what_is_asked_without_what_caddy_holds_does_not_count() {
    let text = asking().to_string();
    let own = AskedAt::new(&[ASKED.into()], None);
    for (held, told) in [
        (
            r#""X-Forwarded-Method":["{http.request.method}"]"#,
            r#""X-Other":["x"]"#,
        ),
        (
            r#""X-Forwarded-Uri":["{http.request.uri}"]"#,
            r#""X-Forwarded-Uri":["/"]"#,
        ),
    ] {
        assert!(text.contains(held), "{held}");
        let changed: Value = serde_json::from_str(&text.replace(held, told)).unwrap();
        let read = routes(&changed);
        let diary = site_of(&read, "diary.home.example.org");
        assert!(diary.asks.iter().all(Vec::is_empty), "{held}: {diary:?}");
        assert_ne!(own.judge(diary), Some(SignInBy::ThisServer), "{held}");
    }
}

#[test]
fn a_destination_is_written_as_a_host_and_a_port() {
    let machine = "192.0.2.10".parse().ok();
    for (dial, wanted) in [
        ("Wiki:3000", Some("wiki:3000")),
        ("tcp/192.0.2.5:80", Some("192.0.2.5:80")),
        ("[2001:db8::5]:80", Some("[2001:db8::5]:80")),
        ("127.0.0.1:80", Some("192.0.2.10:80")),
        (":80", Some("192.0.2.10:80")),
        ("unix//run/app.sock", None),
        ("wiki:3000-3002", None),
        ("{http.request.host}:80", None),
    ] {
        assert_eq!(backend(dial, machine).as_deref(), wanted, "{dial}");
    }
    assert_eq!(backend(":80", None).as_deref(), Some("localhost:80"));
}

#[test]
fn an_allow_list_is_read_only_when_it_holds() {
    let house = json!(["192.0.2.0/24"]);
    let refuse = json!({ "handler": "static_response", "status_code": 403 });
    let list = |first: Value| {
        let handle = json!([{ "handler": "subroute", "routes": [
            first, { "handle": [proxy_to("wiki:80")] },
        ] }]);
        routes(&server(json!([site(WIKI, handle)])))[0]
            .allow_list
            .clone()
    };
    let outside = |set: Value, handler: &Value| json!({ "match": [set], "handle": [handler] });
    let plain = json!({ "not": [{ "remote_ip": { "ranges": house } }] });
    for handler in [
        refuse.clone(),
        json!({ "handler": "static_response", "status_code": "403" }),
        json!({ "handler": "static_response", "abort": true }),
        json!({ "handler": "error", "status_code": 403 }),
        json!({ "handler": "subroute", "routes": [{ "handle": [refuse] }] }),
    ] {
        let read = list(outside(plain.clone(), &handler));
        assert_eq!(read, [net("192.0.2.0/24")], "{handler}");
    }
    // `client_ip` is who connects as long as no proxy in front is trusted.
    let client = json!({ "not": [{ "client_ip": { "ranges": house } }] });
    assert_eq!(list(outside(client.clone(), &refuse)).len(), 1);
    let mut trusting = server(json!([site(WIKI, json!([proxy_to("wiki:80")]))]));
    trusting["apps"]["http"]["servers"]["web"]["trusted_proxies"] = json!({ "source": "static" });
    trusting["apps"]["http"]["servers"]["web"]["routes"][0]["match"][0]["client_ip"] =
        json!({ "ranges": house });
    assert!(routes(&trusting)[0].allow_list.is_empty());
    for (set, handler) in [
        // Only a part of the site, or not a refusal, or not read whole.
        (
            json!({ "not": plain["not"], "path": ["/admin/*"] }),
            &refuse,
        ),
        (
            json!({ "not": [{ "remote_ip": { "ranges": house }, "path": ["/a"] }] }),
            &refuse,
        ),
        (plain.clone(), &json!({ "handler": "headers" })),
        (
            json!({ "not": [{ "remote_ip": { "ranges": ["192.0.2.0/24", "{env.LAN}"] } }] }),
            &refuse,
        ),
    ] {
        assert!(list(outside(set.clone(), handler)).is_empty(), "{set}");
    }
    // Written the other way round: only the house's requests are sent on.
    let inside = json!([{ "handler": "subroute", "routes": [
        { "match": [{ "remote_ip": { "ranges": house } }], "handle": [proxy_to("wiki:80")] },
        { "handle": [refuse] },
    ] }]);
    let read = routes(&server(json!([site(WIKI, inside)])));
    assert_eq!(read[0].allow_list, [net("192.0.2.0/24")]);
}

#[test]
fn a_sign_in_that_may_not_cover_everything_is_not_known() {
    let sign_in = |handlers: Value| routes(&server(json!([site(WIKI, handlers)])))[0].sign_in;
    let basic = json!({ "handler": "authentication", "providers": { "http_basic": {} } });
    let to = proxy_to("wiki:80");
    assert_eq!(sign_in(json!([basic, to])), Some(true));
    let partly = json!({ "handler": "subroute", "routes": [
        { "match": [{ "path": ["/admin/*"] }], "handle": [basic] },
    ] });
    assert_eq!(sign_in(json!([partly, to])), None);
    // A plugin's handler, and a proxy whose good answers go elsewhere.
    assert_eq!(sign_in(json!([{ "handler": "crowdsec" }, to])), None);
    let mut other = proxy_to("other:80");
    other["handle_response"] = json!([{ "routes": [{ "handle": [to] }] }]);
    assert_eq!(sign_in(json!([other])), Some(false));
    // Only a plugin: something answers, and that is all that is known.
    assert_eq!(sign_in(json!([{ "handler": "crowdsec" }])), None);
}

#[test]
fn what_one_handler_cannot_stand_in_front_of_is_refused() {
    let config = recorded();
    assert_eq!(refused(&config, WIKI), None);
    assert_eq!(refused(&config, "notes.lab.example.org"), None);
    assert_eq!(refused(&config, "files.home.example.org"), None);
    let half = refused(&config, "half.home.example.org");
    assert!(matches!(half, Some(Refusal::Shared { .. })), "{half:?}");
    assert_eq!(
        refused(&config, "nobody.example.org"),
        Some(Refusal::NotFound)
    );

    let to = |dial: &str| json!([proxy_to(dial)]);
    let shared = |routes: Value, host: &str| {
        let refusal = refused(&server(routes), host);
        assert!(
            matches!(refusal, Some(Refusal::Shared { .. })),
            "{refusal:?}"
        );
    };
    // Every name of a zone; the same service under another name; a site
    // that answers first; two sites for one name.
    shared(json!([site("*.example.org", to("a:80"))]), "*.example.org");
    shared(
        json!([site(WIKI, to("a:80")), site("w.example.org", to("a:80"))]),
        WIKI,
    );
    shared(
        json!([
            site("*.home.example.org", to("b:80")),
            site(WIKI, to("a:80"))
        ]),
        WIKI,
    );
    shared(
        json!([site(WIKI, to("a:80")), site(WIKI, to("b:80"))]),
        WIKI,
    );
    // A name with a service of its own inside the site: the handler would
    // stand in front of that one too.
    let inside = json!([{ "handler": "subroute", "routes": [
        { "match": [{ "host": ["b.example.org"] }], "handle": to("b:80"), "group": "g" },
        { "handle": to("a:80"), "group": "g" },
    ] }]);
    let mut both = site(WIKI, inside);
    both["match"][0]["host"] = json!([WIKI, "b.example.org"]);
    shared(json!([both]), WIKI);
    // After it, a wildcard takes only what is left.
    let after = json!([
        site(WIKI, to("a:80")),
        site("*.home.example.org", to("b:80"))
    ]);
    assert_eq!(refused(&server(after), WIKI), None);
    // A server whose name does not fit in an address as it is.
    let mut odd = server(json!([site(WIKI, to("a:80"))]));
    let web = odd["apps"]["http"]["servers"]["web"].take();
    odd["apps"]["http"]["servers"] = json!({ "my/web": web });
    assert!(matches!(
        refused(&odd, WIKI),
        Some(Refusal::ProxyNotSupported { .. })
    ));
    // The owner's own, under the name paapeOS would use.
    let mut theirs = config.clone();
    theirs["apps"]["http"]["servers"]["srv0"]["routes"][0]["handle"][0]["@id"] =
        json!("paapeos-reach-wiki");
    assert!(matches!(
        refused(&theirs, WIKI),
        Some(Refusal::NotOurs { .. })
    ));
}

#[test]
fn a_change_names_its_place_and_nothing_else_is_taken_for_one() {
    let place = Place {
        id: "paapeos-reach-wiki".into(),
        route: format!("{SERVERS}/srv0/routes/2"),
        hosts: vec![WIKI.into(), "w.example.org".into()],
    };
    assert_eq!(Place::parse(&place.to_string()), Some(place));
    for wrong in [
        "Handler other at /apps/http/servers/srv0/routes/0 ()",
        "Handler paapeos-reach-../stop at /apps/http/servers/srv0/routes/0 ()",
        "Handler paapeos-reach-wiki at /admin ()",
        "Handler paapeos-reach-wiki at /apps/http/servers/../../admin ()",
        "File paapeos-reach-wiki.toml",
    ] {
        assert_eq!(Place::parse(wrong), None, "{wrong}");
    }
}

/// Caddy's admin API over a configuration in memory.
#[derive(Clone)]
struct Fake {
    config: Arc<Mutex<Value>>,
    /// What the configuration becomes right after it is next read.
    next: Arc<Mutex<Option<Value>>>,
    /// Whether answers carry an `Etag`.
    etags: bool,
}

fn etag(config: &Value) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    config.to_string().hash(&mut hasher);
    format!("\"/config/ {:x}\"", hasher.finish())
}

async fn answer(
    State(fake): State<Fake>,
    method: axum::http::Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    let mut config = fake.config.lock().unwrap();
    if method == "GET" && uri.path() == "/config/" {
        let mut response = axum::Json(config.clone()).into_response();
        if fake.etags {
            let value = etag(&config).parse().unwrap();
            response.headers_mut().insert("etag", value);
        }
        if let Some(next) = fake.next.lock().unwrap().take() {
            *config = next;
        }
        return response;
    }
    let wanted = headers.get("if-match").map(|v| v.to_str().unwrap());
    assert!(wanted.is_some(), "a write without If-Match");
    if wanted != Some(etag(&config).as_str()) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    let path = match uri.path().strip_prefix("/id/") {
        Some(id) => match find(&config, id, "") {
            Some((path, _)) => path,
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        None => uri.path().strip_prefix("/config").unwrap().to_string(),
    };
    let (list, index) = path.rsplit_once('/').unwrap();
    let index: usize = index.parse().unwrap();
    let list = config.pointer_mut(list).unwrap().as_array_mut().unwrap();
    match method.as_str() {
        "PUT" => list.insert(index, serde_json::from_str(&body).unwrap()),
        "PATCH" => list[index] = serde_json::from_str(&body).unwrap(),
        "DELETE" => drop(list.remove(index)),
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
    StatusCode::OK.into_response()
}

async fn proxy(etags: bool) -> (Caddy, Fake) {
    let fake = Fake {
        config: Arc::new(Mutex::new(recorded())),
        next: Arc::default(),
        etags,
    };
    let app = axum::Router::new()
        .fallback(answer)
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let proxy = Caddy::new(Client::new(), &url, Login::default(), front());
    (proxy, fake)
}

async fn plan(proxy: &Caddy, reach: Reach) -> Plan {
    let mut target = target(&recorded(), "wiki", WIKI, reach);
    target.routes = proxy.published().await.unwrap().routes;
    target.routes.retain(|route| route.hosts == [WIKI]);
    proxy.plan(&target).await.unwrap()
}

/// `config` with another site before all of them.
fn moved(config: &Value) -> Value {
    let mut config = config.clone();
    let routes = &mut config["apps"]["http"]["servers"]["srv0"]["routes"];
    let new = site("new.example.org", json!([proxy_to("new:80")]));
    routes.as_array_mut().unwrap().insert(0, new);
    config
}

#[tokio::test]
async fn a_reach_is_applied_widened_and_undone() {
    let (proxy, fake) = proxy(true).await;
    let now = || fake.config.lock().unwrap().clone();
    let house = plan(&proxy, Reach::House).await;
    assert_eq!((house.changes.len(), &house.refusal), (1, &None));
    assert!(house.until_reload);
    assert!(house.changes[0].before.is_none());
    assert!(house.changes[0].object.ends_with("(wiki.home.example.org)"));
    assert_eq!(house.cut_off, ["addresses outside 192.0.2.0/24"]);
    assert_eq!(now(), recorded(), "a plan writes nothing");
    proxy.apply(&house).await.unwrap();
    let only_house = now();
    let read = routes(&only_house);
    let wiki = read.iter().find(|r| r.hosts == [WIKI]).unwrap();
    assert_eq!(wiki.allow_list, [net("192.0.2.0/24")]);
    assert_eq!(wiki.sign_in, Some(false));
    assert!(plan(&proxy, Reach::House).await.changes.is_empty());

    let vpn = plan(&proxy, Reach::Vpn).await;
    assert!(vpn.changes[0].before.is_some());
    proxy.apply(&vpn).await.unwrap();
    assert_ne!(now(), only_house);
    proxy.undo(&vpn).await.unwrap();
    assert_eq!(now(), only_house);

    // Everyone again is the owner's configuration, and does not depend on
    // what paapeOS holds in memory there.
    let internet = plan(&proxy, Reach::Internet).await;
    assert!(internet.changes[0].after.is_none());
    assert!(!internet.until_reload);
    proxy.apply(&internet).await.unwrap();
    assert_eq!(now(), recorded());
    proxy.undo(&internet).await.unwrap();
    assert_eq!(now(), only_house);
    // Undone wherever it is by then.
    *fake.config.lock().unwrap() = moved(&only_house);
    proxy.undo(&house).await.unwrap();
    assert_eq!(now(), moved(&recorded()));
    proxy.undo(&house).await.unwrap();
}

#[tokio::test]
async fn a_configuration_that_changed_is_not_written_to() {
    let (proxy, fake) = proxy(true).await;
    let now = || fake.config.lock().unwrap().clone();
    let house = plan(&proxy, Reach::House).await;
    // Between the last look and the write: the Etag no longer matches.
    *fake.next.lock().unwrap() = Some(moved(&recorded()));
    let error = proxy.apply(&house).await.unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(now(), moved(&recorded()));
    // Between the plan and the write: another site is there now.
    let error = proxy.apply(&house).await.unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(now(), moved(&recorded()));

    // An undo looks again instead.
    let house = plan(&proxy, Reach::House).await;
    proxy.apply(&house).await.unwrap();
    let applied = now();
    *fake.next.lock().unwrap() = Some(moved(&applied));
    proxy.undo(&house).await.unwrap();
    assert_eq!(now(), moved(&moved(&recorded())));
}

#[tokio::test]
async fn a_service_that_moved_to_another_site_takes_its_list_along() {
    let (proxy, fake) = proxy(true).await;
    proxy
        .apply(&plan(&proxy, Reach::House).await)
        .await
        .unwrap();
    let mut config = fake.config.lock().unwrap().clone();
    let routes = &mut config["apps"]["http"]["servers"]["srv0"]["routes"];
    for route in routes.as_array_mut().unwrap() {
        if route["match"][0]["host"][0] == WIKI {
            route["match"][0]["host"][0] = json!("before.example.org");
            route["handle"][1] = json!({ "handler": "static_response" });
        }
    }
    let new = site(WIKI, json!([proxy_to("192.0.2.21:80")]));
    routes.as_array_mut().unwrap().push(new);
    *fake.config.lock().unwrap() = config.clone();
    let house = plan(&proxy, Reach::House).await;
    assert_eq!(house.changes.len(), 2, "{house:?}");
    proxy.apply(&house).await.unwrap();
    assert!(plan(&proxy, Reach::House).await.changes.is_empty());
    proxy.undo(&house).await.unwrap();
    assert_eq!(*fake.config.lock().unwrap(), config);
}

#[tokio::test]
async fn what_it_needs_to_write_safely_is_asked_for_first() {
    let (proxy, fake) = proxy(false).await;
    let target = target(&recorded(), "wiki", WIKI, Reach::House);
    let error = proxy.plan(&target).await.unwrap_err();
    assert!(matches!(error, ProviderError::Unsupported(_)), "{error}");
    let refused = |target: Target| {
        let proxy = &proxy;
        async move { proxy.plan(&target).await.unwrap().refusal }
    };
    let mut unknown = target.clone();
    unknown.routes[0].client_address = None;
    assert!(matches!(
        refused(unknown).await,
        Some(Refusal::ClientAddressNotKnown { .. })
    ));
    let mut nowhere = target.clone();
    nowhere.house.networks.clear();
    assert_eq!(refused(nowhere).await, Some(Refusal::NoHouseNetworks));
    // An answer that is no configuration is an error, not "no routes".
    *fake.config.lock().unwrap() = json!({ "error": "no" });
    assert!(proxy.published().await.is_err());
    *fake.config.lock().unwrap() = Value::Null;
    assert!(proxy.published().await.unwrap().routes.is_empty());
}

#[test]
fn the_machine_is_the_apis_or_where_the_proxy_answers() {
    let caddy = |url: &str, addresses: &[&str]| {
        let front = Front {
            addresses: addresses.iter().map(ToString::to_string).collect(),
            sees_clients: None,
        };
        Caddy::new(Client::new(), url, Login::default(), front)
    };
    let local = caddy("http://127.0.0.1:2019", &[]);
    assert_eq!((local.machine, local.front.addresses.len()), (None, 0));
    let known = caddy("http://127.0.0.1:2019", &["192.0.2.10:443"]);
    assert_eq!(known.machine, "192.0.2.10".parse().ok());
    let remote = caddy("http://192.0.2.10:2019/", &[]);
    assert_eq!(remote.front.addresses, ["192.0.2.10"]);
}

/// The host alone leads to a program only when some way in takes every page.
#[test]
fn a_site_of_some_pages_is_no_front_door() {
    let inside = |routes: Value| json!([{ "handler": "subroute", "routes": routes }]);
    let some = json!({ "match": [{ "path": ["/api/*"] }], "handle": [proxy_to("192.0.2.30:80")] });
    let every = json!({ "match": [{ "path": ["/*"] }], "handle": [proxy_to("192.0.2.30:81")] });
    let rest = json!({ "handle": [proxy_to("192.0.2.30:81")] });
    let near = json!({ "match": [{ "remote_ip": { "ranges": ["192.0.2.0/24"] } }],
        "handle": [proxy_to("192.0.2.30:81")] });
    for (handle, partial) in [
        (json!([proxy_to("192.0.2.30:80")]), false),
        (inside(json!([some])), true),
        (inside(json!([some, rest])), false),
        (inside(json!([every])), false),
        (inside(json!([near])), false),
    ] {
        let config = server(json!([site(WIKI, handle.clone())]));
        assert_eq!(routes(&config)[0].partial, partial, "{handle}");
    }
    let own = json!({ "match": [{ "host": [WIKI], "path": ["/api/*"] }],
        "handle": [proxy_to("192.0.2.30:80")] });
    assert!(routes(&server(json!([own])))[0].partial);
}
