//! The shell's private loopback origin. Android's custom protocol callback
//! does not include HTTP request bodies, so the shell uses normal HTTP.

use axum::body::{to_bytes, Body};
use axum::extract::State;
use axum::response::Response;
use axum::Router;
use http::header::{HOST, ORIGIN, REFERER};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Uri};
use paapeos_client::Url;
use paapeos_desktop::proxy::{admit, Incoming, Proxy, Texts, DEFAULT_LIMIT, SHELL_WEBVIEW};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// What forwards to `server`, for a page drawn from `local`, trusting the
/// authorities in `ca` too.
///
/// # Errors
/// The bundle holds no valid certificate, or the HTTP client cannot start.
pub fn upstream(server: Url, local: Url, ca: Option<Vec<u8>>) -> Result<Proxy, String> {
    let here = paapeos_desktop::config::is_loopback(&server);
    let proxy = Proxy::new(server, local, ca, Duration::from_secs(30))?;
    Ok(if here {
        proxy.without_system_proxy()
    } else {
        proxy
    })
}

/// Whether a request may reach the shell's proxy.
#[must_use]
pub fn admits(local: &Url, method: &Method, uri: &Uri, headers: &HeaderMap) -> bool {
    let Some(host) = local.host_str() else {
        return false;
    };
    let Some(port) = local.port() else {
        return false;
    };
    let authority = format!("{host}:{port}");
    let mut addressed = headers.get_all(HOST).iter();
    if !addressed
        .next()
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case(&authority))
        || addressed.next().is_some()
        || uri
            .authority()
            .is_some_and(|value| !value.as_str().eq_ignore_ascii_case(&authority))
        || uri.scheme_str().is_some_and(|value| value != "http")
    {
        return false;
    }
    if headers
        .get_all("sec-fetch-site")
        .iter()
        .any(|value| !matches!(value.to_str(), Ok("none" | "same-origin")))
    {
        return false;
    }
    if [ORIGIN, REFERER].iter().any(|name| {
        headers
            .get_all(name)
            .iter()
            .any(|value| value.to_str().is_err())
    }) {
        return false;
    }
    let pairs = headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.to_string(), value.to_owned()))
        })
        .collect::<Vec<_>>();
    let path = uri
        .path_and_query()
        .map_or("/", http::uri::PathAndQuery::as_str);
    let address = format!("{}{path}", local.origin().ascii_serialization());
    admit(SHELL_WEBVIEW, method.as_str(), &address, &pairs, local).is_ok()
}

struct Shared {
    local: Url,
    proxy: Proxy,
    reported: AtomicBool,
    refused: Box<dyn Fn() + Send + Sync>,
}

/// A loopback listener owned by a single shell session. The random host is
/// a capability, kept in the shell's webview and never sent to another site.
/// Dropping the bridge withdraws its credential and closes the listener.
pub struct Bridge {
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Bridge {
    /// Starts a loopback server, with a fresh 128-bit host name for this
    /// shell, that says with `texts` what it could not forward. `refused` is
    /// told when the server refuses a request (`401`).
    ///
    /// # Errors
    /// The listener, randomness or upstream HTTP client could not be created.
    pub async fn start(
        server: Url,
        credential: Option<String>,
        ca: Option<Vec<u8>>,
        texts: Texts,
        refused: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        if !matches!(server.scheme(), "http" | "https")
            || server.host_str().is_none()
            || !server.username().is_empty()
            || server.password().is_some()
            || server.query().is_some()
            || server.fragment().is_some()
            || (server.scheme() == "http" && !paapeos_desktop::config::is_loopback(&server))
        {
            return Err("use an HTTPS server address without credentials".to_string());
        }
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "cannot open the local shell listener")?;
        let port = listener
            .local_addr()
            .map_err(|_| "cannot read the local listener address")?
            .port();
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(|_| "cannot create a private shell origin")?;
        let name: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let local = Url::parse(&format!("http://{name}.localhost:{port}/"))
            .map_err(|_| "cannot create the shell origin")?;
        let proxy = upstream(server, local.clone(), ca)?.with_texts(texts);
        proxy.set_credential(credential);
        let shared = Arc::new(Shared {
            local,
            proxy,
            reported: AtomicBool::new(false),
            refused: Box::new(refused),
        });
        let router = Router::new().fallback(forward).with_state(shared.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self { shared, task })
    }

    /// The shell's origin, private to this bridge.
    #[must_use]
    pub fn local(&self) -> &Url {
        &self.shared.local
    }

    /// Allows another notice of a refusal after an upstream identity check.
    pub fn reset_refusal_notice(&self) {
        self.shared.reported.store(false, Ordering::SeqCst);
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.proxy.set_credential(None);
        self.task.abort();
    }
}

async fn forward(State(shared): State<Arc<Shared>>, request: Request<Body>) -> Response {
    if !admits(
        &shared.local,
        request.method(),
        request.uri(),
        request.headers(),
    ) {
        return rejected(StatusCode::FORBIDDEN);
    }
    let (parts, body) = request.into_parts();
    let Ok(Ok(body)) =
        tokio::time::timeout(Duration::from_secs(30), to_bytes(body, DEFAULT_LIMIT)).await
    else {
        return rejected(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let answer = shared
        .proxy
        .forward(Incoming::from_http(Request::from_parts(
            parts,
            body.to_vec(),
        )))
        .await;
    if answer.refused && !shared.reported.swap(true, Ordering::SeqCst) {
        (shared.refused)();
    }
    let mut response = Response::new(Body::from(answer.body));
    *response.status_mut() = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
    for (name, value) in answer.headers {
        if name.starts_with("access-control-")
            || matches!(
                name.as_str(),
                "referrer-policy" | "cache-control" | "cross-origin-resource-policy"
            )
        {
            continue;
        }
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::from_str(&value)) {
            response.headers_mut().append(name, value);
        }
    }
    protect(&mut response);
    response
}

fn protect(response: &mut Response) {
    // No other site is told the shell's private address. Not `no-referrer`: a
    // page under it sends its forms with the origin `null`, which `admits`
    // refuses.
    response
        .headers_mut()
        .insert("referrer-policy", HeaderValue::from_static("same-origin"));
    response
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
}

fn rejected(status: StatusCode) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    protect(&mut response);
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::header::{HOST, ORIGIN, REFERER};
    use paapeos_core::presentation::i18n::{I18n, Lang};

    #[test]
    fn only_the_private_host_and_its_origin_can_forward_requests() {
        let local = Url::parse("http://test-only-0123456789.localhost:45678/").unwrap();
        let uri = "/api/v1/commands".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            HOST,
            "test-only-0123456789.localhost:45678".parse().unwrap(),
        );
        assert!(admits(&local, &Method::GET, &uri, &headers));
        assert!(!admits(&local, &Method::POST, &uri, &headers));
        headers.insert(
            ORIGIN,
            "http://test-only-0123456789.localhost:45678"
                .parse()
                .unwrap(),
        );
        assert!(admits(&local, &Method::POST, &uri, &headers));
        headers.insert(ORIGIN, "null".parse().unwrap());
        assert!(!admits(&local, &Method::POST, &uri, &headers));
        headers.remove(ORIGIN);
        headers.insert(REFERER, "https://service.example.org/".parse().unwrap());
        assert!(!admits(&local, &Method::GET, &uri, &headers));
        headers.remove(REFERER);
        headers.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(!admits(&local, &Method::GET, &uri, &headers));
        headers.remove("sec-fetch-site");
        headers.insert(HOST, "127.0.0.1:45678".parse().unwrap());
        assert!(!admits(&local, &Method::GET, &uri, &headers));
    }

    #[tokio::test]
    async fn the_loopback_bridge_sends_the_body_and_never_accepts_the_service_origin() {
        use std::sync::Mutex;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let captured = seen.clone();
        let upstream = Router::new().fallback(move |headers: HeaderMap, body: String| {
            let captured = captured.clone();
            async move {
                captured.lock().unwrap().push((
                    headers
                        .get("authorization")
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned(),
                    body,
                ));
                Response::builder()
                    .status(200)
                    .header("content-type", "text/plain")
                    .header("set-cookie", "never=forward")
                    .header("referrer-policy", "unsafe-url")
                    .body(Body::from("ok"))
                    .unwrap()
            }
        });
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let upstream_url =
            Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, upstream).await.unwrap();
        });
        let bridge = Bridge::start(
            upstream_url,
            Some("synthetic-credential".into()),
            None,
            Texts::new(&I18n::load().unwrap(), Lang::En),
            || {},
        )
        .await
        .unwrap();
        let local = bridge.local();
        let port = local.port().unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .resolve(
                local.host_str().unwrap(),
                std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            )
            .build()
            .unwrap();
        let url = local.join("api/v1/commands").unwrap();
        let denied = client
            .post(url.clone())
            .header("origin", "https://service.example.org")
            .body("bad")
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 403);
        let denied = client
            .get(format!("http://127.0.0.1:{port}/api/v1/whoami"))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 403);
        let answer = client
            .post(url)
            .header("origin", local.origin().ascii_serialization())
            .header("sec-fetch-site", "same-origin")
            .body("real body")
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 200);
        assert!(answer.headers().get("set-cookie").is_none());
        // Under `no-referrer` the forms of the page would come from `null`.
        assert_eq!(answer.headers()["referrer-policy"], "same-origin");
        assert_eq!(answer.text().await.unwrap(), "ok");
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [("Bearer synthetic-credential".into(), "real body".into())]
        );
        drop(bridge);
        task.abort();
    }
}
