use super::*;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A registry of `names`, two names a page, each with a tag `1`; it keeps
/// what it was asked.
#[derive(Clone)]
struct Fake {
    names: Arc<Vec<String>>,
    asked: Arc<Mutex<Vec<String>>>,
}

async fn catalog(
    State(fake): State<Fake>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let after = query.get("last").cloned().unwrap_or_default();
    let rest: Vec<&String> = fake.names.iter().filter(|name| **name > after).collect();
    let page: Vec<&String> = rest.iter().take(2).copied().collect();
    let mut headers = HeaderMap::new();
    if rest.len() > page.len() {
        let next = format!("</v2/_catalog?last={}&n=2>; rel=\"next\"", page[1]);
        headers.insert("link", next.parse().unwrap());
    }
    (
        headers,
        axum::Json(serde_json::json!({ "repositories": page })),
    )
        .into_response()
}

async fn rest(State(fake): State<Fake>, Path(path): Path<String>) -> Response {
    fake.asked.lock().unwrap().push(path.clone());
    let Some(name) = path.strip_suffix("/tags/list") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // As the registry answers for a name whose last tag was deleted.
    if name == "lab/empty" {
        return StatusCode::NOT_FOUND.into_response();
    }
    axum::Json(serde_json::json!({ "name": name, "tags": ["1", "-bad"] })).into_response()
}

async fn start(names: &[&str]) -> (String, Fake) {
    let fake = Fake {
        names: Arc::new(names.iter().map(ToString::to_string).collect()),
        asked: Arc::default(),
    };
    let app = axum::Router::new()
        .route("/v2/_catalog", get(catalog))
        .route("/v2/{*path}", get(rest))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, fake)
}

fn at(url: &str, options: &str) -> Result<RegistryPackages, String> {
    let raw = format!(
        "[[services]]\nid = \"nas\"\nadapter = \"oci\"\nurl = \"{url}\"\n[services.options]\n{options}"
    );
    let config = paapeos_core::config::Config::from_toml(&raw).expect("a valid file");
    RegistryPackages::new(&config.services[0], &HttpSettings::default())
}

#[tokio::test]
async fn it_is_read_a_page_of_names_at_a_time() {
    let (url, fake) = start(&["lab/api", "lab/empty", "lab/site", "lab/~x/../y"]).await;
    let registry = at(&url, "").unwrap();
    let first = registry.list(PackageKind::Image, None).await.unwrap();
    let next = first.next.clone().expect("there is more");
    assert_eq!(next, "lab/empty");
    let second = registry
        .list(PackageKind::Image, Some(&next))
        .await
        .unwrap();
    let held: Vec<String> = [&first, &second]
        .iter()
        .flat_map(|page| page.held.iter().map(|one| one.package.to_string()))
        .collect();
    assert_eq!(held, ["image:nas/lab/api@1", "image:nas/lab/site@1"]);
    // Two tags that are none and one name, which is not asked for.
    assert_eq!((first.left_out, second.left_out), (1, 2));
    assert_eq!(second.next, None);
    let asked = fake.asked.lock().unwrap().clone();
    assert!(asked.iter().all(|path| !path.contains("..")), "{asked:?}");
}

#[tokio::test]
async fn a_name_that_is_given_and_is_not_there_is_said() {
    let (url, _) = start(&["lab/site"]).await;
    let named = at(&url, "images = [\"lab/site\"]").unwrap();
    let page = named.list(PackageKind::Image, None).await.unwrap();
    assert_eq!((page.held.len(), page.left_out, page.next), (1, 1, None));
    let gone = at(&url, "images = [\"lab/empty\"]").unwrap();
    let error = gone.list(PackageKind::Image, None).await.unwrap_err();
    assert_eq!(error.kind(), "not_found");
    assert!(error.message().contains("lab/empty"), "{error}");
    let deb = named.list(PackageKind::Deb, None).await.unwrap_err();
    assert_eq!(deb.kind(), "unsupported");
}

#[test]
fn a_cloud_without_a_list_needs_the_names() {
    assert!(at("https://ghcr.io", "").is_err());
    let cloud = at("https://ghcr.io", "images = [\"example/site\"]").unwrap();
    assert_eq!(cloud.image_host().as_deref(), Some("ghcr.io"));
    assert!(at("https://registry.example.org/images", "").is_err());
}
