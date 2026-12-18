//! A local HTTP server for the failure tests of the adapters: each route
//! answers a fixed reply, which can come late, with an error status, with a
//! body that is not JSON or with one too large; every request is kept.
//!
//! Only built for tests. It listens on `127.0.0.1` on a free port, so no
//! test needs a network.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One answer of the fake server.
#[derive(Clone)]
pub(crate) struct Reply {
    status: u16,
    body: Vec<u8>,
    delay: Option<Duration>,
}

impl Reply {
    /// `200` with this text as a JSON body.
    pub(crate) fn json(body: impl Into<String>) -> Reply {
        Reply {
            status: 200,
            body: body.into().into_bytes(),
            delay: None,
        }
    }

    /// `200` with the fixture `tests/fixtures/<adapter>/<name>`.
    pub(crate) fn fixture(adapter: &str, name: &str) -> Reply {
        let path = format!(
            "{}/tests/fixtures/{adapter}/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        Reply::json(std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
    }

    /// An error status with a short JSON body.
    pub(crate) fn status(status: u16) -> Reply {
        Reply {
            status,
            body: br#"{"error":"refused"}"#.to_vec(),
            delay: None,
        }
    }

    /// `200` with a valid JSON list of a little more than `bytes` bytes.
    pub(crate) fn oversized(bytes: usize) -> Reply {
        let item = br#""xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","#;
        let mut body = Vec::with_capacity(bytes + item.len() + 8);
        body.push(b'[');
        while body.len() <= bytes {
            body.extend_from_slice(item);
        }
        body.extend_from_slice(br#""x"]"#);
        Reply {
            status: 200,
            body,
            delay: None,
        }
    }

    /// The same answer, sent after `delay`.
    pub(crate) fn after(self, delay: Duration) -> Reply {
        Reply {
            delay: Some(delay),
            ..self
        }
    }
}

type Routes = Arc<Vec<(String, Reply)>>;
/// The path of every request received.
type Log = Arc<Mutex<Vec<String>>>;

/// A running fake server; its token directory goes when it is dropped.
pub(crate) struct Fake {
    /// `http://127.0.0.1:<port>`.
    pub url: String,
    seen: Log,
    dir: PathBuf,
}

static DIRS: AtomicU64 = AtomicU64::new(0);

impl Fake {
    /// A server that answers each route, a `"METHOD /path"` key, with its
    /// reply; anything else is a `404`.
    pub(crate) async fn start(routes: Vec<(&str, Reply)>) -> Fake {
        let routes: Routes = Arc::new(
            routes
                .into_iter()
                .map(|(key, reply)| (key.to_string(), reply))
                .collect(),
        );
        let seen: Log = Arc::default();
        let app = axum::Router::new()
            .fallback(handle)
            .with_state((routes, seen.clone()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port");
        let address = listener.local_addr().expect("an address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        let dir = std::env::temp_dir().join(format!(
            "paapeos-fake-{}-{}",
            std::process::id(),
            DIRS.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        Fake {
            url: format!("http://{address}"),
            seen,
            dir,
        }
    }

    /// A credential file holding `token` and a newline, as people write them.
    pub(crate) fn token(&self, token: &str) -> PathBuf {
        let path = self.dir.join("token");
        std::fs::write(&path, format!("{token}\n")).expect("the token file");
        path
    }

    /// A path where no file is.
    pub(crate) fn missing_token(&self) -> PathBuf {
        self.dir.join("missing")
    }

    /// The path of every request received so far.
    pub(crate) fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("not poisoned").clone()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn handle(
    axum::extract::State((routes, seen)): axum::extract::State<(Routes, Log)>,
    request: Request<Body>,
) -> Response {
    let key = format!("{} {}", request.method(), request.uri().path());
    seen.lock()
        .expect("not poisoned")
        .push(request.uri().path().to_string());
    let Some((_, reply)) = routes.iter().find(|(route, _)| *route == key) else {
        return (StatusCode::NOT_FOUND, "404 page not found").into_response();
    };
    if let Some(delay) = reply.delay {
        tokio::time::sleep(delay).await;
    }
    let mut headers = HeaderMap::new();
    headers.insert("content-type", "application/json".parse().expect("a value"));
    (
        StatusCode::from_u16(reply.status).expect("a valid status"),
        headers,
        reply.body.clone(),
    )
        .into_response()
}

/// A client with a short time limit, so a test of a late answer is quick.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_millis(500))
        .build()
        .expect("a client")
}

/// Checks how an adapter fails, the same way for every adapter. `routes`
/// answers a whole reading; `at` is the route that is broken in each case;
/// `max` is the adapter's longest answer; `read` reads once with a client,
/// the server's address and a credential file.
///
/// A refused credential is `unauthorized`; an answer that is not JSON is
/// `invalid`; a late answer is `timeout`; an answer longer than `max` is
/// refused without being read whole; and without a credential file nothing
/// is asked at all.
pub(crate) async fn check_failures<T, F, Fut>(
    routes: impl Fn() -> Vec<(&'static str, Reply)>,
    at: usize,
    max: usize,
    read: F,
) where
    T: std::fmt::Debug,
    F: Fn(reqwest::Client, String, PathBuf) -> Fut,
    Fut: std::future::Future<Output = paapeos_core::ports::ProviderResult<T>>,
{
    let broken = |reply: Reply| {
        let mut routes = routes();
        routes[at].1 = reply;
        routes
    };
    let fake = Fake::start(routes()).await;
    let token = fake.token("k3y");
    read(client(), fake.url.clone(), token)
        .await
        .expect("the whole reading, before any case breaks it");

    let cases = [
        (Reply::status(401), "unauthorized", None),
        (Reply::json("<html>login</html>"), "invalid", None),
        (
            Reply::json("[]").after(Duration::from_secs(3)),
            "timeout",
            None,
        ),
        (Reply::oversized(max), "invalid", Some("longer than")),
    ];
    for (reply, kind, says) in cases {
        let fake = Fake::start(broken(reply)).await;
        let token = fake.token("k3y");
        let error = read(client(), fake.url.clone(), token)
            .await
            .expect_err(kind);
        assert_eq!(error.kind(), kind, "{error}");
        if let Some(says) = says {
            assert!(error.message().contains(says), "{error}");
        }
        assert!(!error.message().contains("k3y"), "{error}");
    }

    let fake = Fake::start(routes()).await;
    let error = read(client(), fake.url.clone(), fake.missing_token())
        .await
        .expect_err("no credential file");
    assert_eq!(error.kind(), "invalid", "{error}");
    assert!(
        fake.seen().is_empty(),
        "nothing is asked without a credential"
    );
}
