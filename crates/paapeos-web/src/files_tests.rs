//! Files over HTTP and MCP (ADR 36): a person reads their own folders and
//! the shared ones; another person, an operator and nobody read none of
//! them, and someone else's answers exactly as one that does not exist.
//! Content is served typed from its bytes, streamed, with one Range, and
//! never as a page that runs a script.

use super::*;
use axum::body::Body;
use axum::http::Request;
use futures::StreamExt;
use paapeos_app::Providers;
use paapeos_core::files::{
    Chunk, Entry, FileLibrary, FileSource, Holder, Listing, RelPath, CHUNK_MAX,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_providers::files_contract;
use paapeos_providers::folder::Folder;
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tower::ServiceExt;

const ANA: &str = "paapeos_ana-token-0123456789abcdef01";
const BRUNO: &str = "paapeos_bruno-token-0123456789abcdef";
const ROOT: &str = "paapeos_root-token-0123456789abcdef0";

/// A source that fails every read past its first piece: a server that
/// goes away in the middle of a download.
struct Falls(Folder);

#[paapeos_core::async_trait]
impl FileLibrary for Falls {
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry> {
        self.0.item(path).await
    }
    async fn list(&self, path: &RelPath, offset: usize, limit: usize) -> ProviderResult<Listing> {
        self.0.list(path, offset, limit).await
    }
    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk> {
        if offset >= CHUNK_MAX as u64 {
            return Err(ProviderError::Unreachable("falls: gone".into()));
        }
        self.0.read(path, offset, length).await
    }
}

struct Lab {
    router: Router,
    dir: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn lab(name: &str) -> Lab {
    let dir = std::env::temp_dir().join(format!("paapeos-web-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ana = dir.join("ana");
    files_contract::write_tree(&ana, &dir.join("outside")).unwrap();
    std::fs::write(ana.join("docs/logo.svg"), "<svg onload='alert(1)'/>").unwrap();
    std::fs::write(ana.join("docs/fake.png"), "<html><script>alert(1)</script>").unwrap();
    let family = dir.join("family");
    std::fs::create_dir_all(family.join("recipes")).unwrap();
    std::fs::write(family.join("recipes/bread notes.txt"), "flour, water").unwrap();
    let bruno = dir.join("bruno");
    std::fs::create_dir_all(&bruno).unwrap();
    std::fs::write(bruno.join("plan.txt"), "bruno's own").unwrap();

    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"ana\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"bruno\"\nrole = \"member\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"root\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
        auth::hash_token(ANA),
        auth::hash_token(BRUNO),
        auth::hash_token(ROOT)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let source = |service: &str, holder: Holder, library: Arc<dyn FileLibrary>| FileSource {
        service: service.into(),
        name: service.to_uppercase(),
        holder,
        library,
    };
    let providers = Providers {
        files: vec![
            source(
                "ana-files",
                Holder::Person("ana".into()),
                Arc::new(Folder::new(ana.clone())),
            ),
            source(
                "bruno-files",
                Holder::Person("bruno".into()),
                Arc::new(Folder::new(bruno)),
            ),
            source(
                "family",
                Holder::Shared(vec!["ana".into(), "bruno".into()]),
                Arc::new(Folder::new(family)),
            ),
            source(
                "ana-falls",
                Holder::Person("ana".into()),
                Arc::new(Falls(Folder::new(ana))),
            ),
        ],
        ..Providers::default()
    };
    let service =
        Service::new(providers, Vec::new(), Duration::from_secs(5)).with_audit(store.clone());
    let config = Config::from_toml(
        "[[sections]]\nid = \"files\"\nicon = \"folder\"\norder = 40\naudience = \"member\"\nnames = { en = \"Files\", es = \"Archivos\", pt = \"Arquivos\" }\n",
    )
    .unwrap();
    let sections = paapeos_core::sections::SectionCatalog::new(config.sections.clone()).unwrap();
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config,
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store,
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections,
        version: "test",
    });
    Lab { router, dir }
}

async fn send(lab: &Lab, path: &str, token: &str, range: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder()
        .uri(path)
        .header("authorization", format!("Bearer {token}"));
    if let Some(range) = range {
        request = request.header("range", range);
    }
    lab.router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn get(lab: &Lab, path: &str, token: &str) -> (StatusCode, Vec<u8>, HeaderMap) {
    let response = send(lab, path, token, None).await;
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes.to_vec(), headers)
}

async fn json_of(lab: &Lab, path: &str, token: &str) -> (StatusCode, Value) {
    let (status, bytes, _) = get(lab, path, token).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn mcp(lab: &Lab, token: &str, tool: &str, arguments: &Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments } });
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn each_person_reads_their_own_and_the_shared_folders_only() {
    let lab = lab("roots");
    let (status, ana) = json_of(&lab, "/api/v1/files", ANA).await;
    assert_eq!(status, StatusCode::OK);
    let services: Vec<&str> = ana["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|root| root["service"].as_str().unwrap())
        .collect();
    assert_eq!(services, ["ana-files", "ana-falls", "family"]);
    let (_, bruno) = json_of(&lab, "/api/v1/files", BRUNO).await;
    assert_eq!(bruno["roots"].as_array().unwrap().len(), 2);
    assert!(!bruno.to_string().contains("ana-files"));
    let (_, root) = json_of(&lab, "/api/v1/files", ROOT).await;
    assert_eq!(root["roots"], json!([]));
    assert_eq!(root["configured"], true);

    let (status, page) = json_of(&lab, "/api/v1/files/ana-files?path=many&offset=200", ANA).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["listing"]["total"], 250);
    assert_eq!(page["listing"]["entries"].as_array().unwrap().len(), 50);
    let (_, shared) = json_of(&lab, "/api/v1/files/search?q=BREAD", BRUNO).await;
    assert_eq!(shared["found"][0]["service"], "family");
}

#[tokio::test]
async fn someone_elses_folder_answers_as_one_that_does_not_exist_everywhere() {
    let lab = lab("theirs");
    let nowhere = get(&lab, "/api/v1/files/nowhere?path=docs", BRUNO).await;
    assert_eq!(nowhere.0, StatusCode::NOT_FOUND);
    for token in [BRUNO, ROOT] {
        for path in [
            "/api/v1/files/ana-files?path=docs",
            "/api/v1/files/ana-files/item?path=docs/notes.txt",
            "/api/v1/files/ana-files/content?path=docs/notes.txt",
        ] {
            let (status, body, _) = get(&lab, path, token).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            assert_eq!(body, nowhere.1, "{path}: the answer tells them apart");
        }
        let (status, page, _) = get(&lab, "/files/ana-files?path=docs", token).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!String::from_utf8_lossy(&page).contains("notes.txt"));
        let (_, found) = json_of(&lab, "/api/v1/files/search?q=notes", token).await;
        assert!(!found.to_string().contains("ana-files"));
        // MCP: the same, for the same callers.
        let roots = mcp(&lab, token, "files_list", &json!({})).await;
        assert!(!roots.to_string().contains("ana-files"));
        let folder = mcp(
            &lab,
            token,
            "files_list",
            &json!({ "source": "ana-files", "path": "docs" }),
        )
        .await;
        assert_eq!(folder["result"]["isError"], true);
        assert!(!folder.to_string().contains("notes.txt"));
        let text = mcp(
            &lab,
            token,
            "files_read_text",
            &json!({ "source": "ana-files", "path": "docs/notes.txt" }),
        )
        .await;
        assert!(!text.to_string().contains("hello files"));
    }
    // The person themselves, on every front end.
    let (status, page, _) = get(&lab, "/files/ana-files?path=docs", ANA).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&page).contains("notes.txt"));
    let text = mcp(
        &lab,
        ANA,
        "files_read_text",
        &json!({ "source": "ana-files", "path": "docs/notes.txt" }),
    )
    .await;
    assert_eq!(
        text["result"]["structuredContent"]["text"],
        files_contract::NOTES
    );
    let page = mcp(
        &lab,
        ANA,
        "files_read_text",
        &json!({ "source": "ana-files", "path": "docs/page.html" }),
    )
    .await;
    assert_eq!(page["result"]["isError"], true);
}

#[tokio::test]
async fn hostile_paths_are_refused_and_never_leave_the_root() {
    let lab = lab("paths");
    for path in ["..", "../bruno", "docs/../../outside", "/etc", "a\\b"] {
        let url = format!(
            "/api/v1/files/ana-files?path={}",
            crate::routes::query_value(path)
        );
        let (status, _) = json_of(&lab, &url, ANA).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
    for path in ["escape/secret.txt", "docs/escape.txt"] {
        let url = format!("/api/v1/files/ana-files/content?path={path}");
        let (status, body, _) = get(&lab, &url, ANA).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(!String::from_utf8_lossy(&body).contains("outside the root"));
    }
    // Unusual names supported by the host filesystem are listed and served,
    // and the download's name is encoded safely in its header.
    let (_, weird) = json_of(&lab, "/api/v1/files/ana-files?path=weird", ANA).await;
    assert_eq!(weird["listing"]["entries"].as_array().unwrap().len(), 3);
    #[cfg(windows)]
    let encoded = ["it%27s%20&%20that%3B.txt", "%27quoted%27%20name.txt"];
    #[cfg(not(windows))]
    let encoded = ["line%0Abreak.txt", "%22quoted%22%20%27name%27.txt"];
    let encoded = [
        encoded[0],
        encoded[1],
        "a%C3%A7%C3%A3o%20%E6%97%A5%E6%9C%AC%20%F0%9F%8E%89.txt",
    ];
    for (name, encoded) in files_contract::WEIRD.into_iter().zip(encoded) {
        let url = format!(
            "/api/v1/files/ana-files/content?path={}",
            crate::routes::query_value(&format!("weird/{name}"))
        );
        let (status, body, headers) = get(&lab, &url, ANA).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, name.as_bytes());
        let disposition = headers["content-disposition"].to_str().unwrap();
        assert!(!disposition.contains('\n'));
        assert!(
            disposition.contains(&format!("filename*=UTF-8''{encoded}")),
            "{disposition}"
        );
    }
    let disposition = paapeos_core::files::content_disposition("line\nbreak.txt", false);
    assert!(!disposition.contains('\n'));
    assert!(disposition.contains("filename*=UTF-8''line%0Abreak.txt"));
}

#[tokio::test]
async fn content_is_typed_from_its_bytes_and_never_runs_a_script() {
    let lab = lab("types");
    let content = |path: &str| format!("/api/v1/files/ana-files/content?path={path}");
    for path in ["docs/page.html", "docs/logo.svg", "docs/fake.png"] {
        let (status, _, headers) = get(&lab, &content(path), ANA).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            headers["content-type"], "application/octet-stream",
            "{path}"
        );
        assert!(headers["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment;"));
        assert_eq!(headers["x-content-type-options"], "nosniff");
        let policy = headers["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("default-src 'none'") && policy.contains("sandbox"));
    }
    let (_, _, photo) = get(&lab, &content("photos/beach.jpg"), ANA).await;
    assert_eq!(photo["content-type"], "image/jpeg");
    assert!(photo["content-disposition"]
        .to_str()
        .unwrap()
        .starts_with("inline;"));
    let (_, _, pdf) = get(&lab, &content("docs/report.pdf"), ANA).await;
    assert_eq!(pdf["content-type"], "application/pdf");
    let (_, _, saved) = get(
        &lab,
        &format!("{}&download=1", content("photos/beach.jpg")),
        ANA,
    )
    .await;
    assert_eq!(saved["content-type"], "application/octet-stream");
    let (_, item) = json_of(
        &lab,
        "/api/v1/files/ana-files/item?path=docs/notes.txt",
        ANA,
    )
    .await;
    assert_eq!(item["content"]["inline"], true);
    assert_eq!(item["content"]["kind"], "text");
}

#[tokio::test]
async fn ranges_valid_and_invalid() {
    let lab = lab("ranges");
    let url = "/api/v1/files/ana-files/content?path=docs/notes.txt";
    let size = files_contract::NOTES.len();
    let response = send(&lab, url, ANA, Some("bytes=6-10")).await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers()["content-range"],
        format!("bytes 6-10/{size}").as_str()
    );
    assert_eq!(response.headers()["content-length"], "5");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&body[..], b"files");
    let tail = send(&lab, url, ANA, Some("bytes=-5")).await;
    assert_eq!(tail.status(), StatusCode::PARTIAL_CONTENT);
    let beyond = send(&lab, url, ANA, Some("bytes=999-")).await;
    assert_eq!(beyond.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        beyond.headers()["content-range"],
        format!("bytes */{size}").as_str()
    );
    for ignored in ["bytes=5-1", "bytes=0-1,4-5", "pages=1-2", "bytes=x-"] {
        let whole = send(&lab, url, ANA, Some(ignored)).await;
        assert_eq!(whole.status(), StatusCode::OK, "{ignored}");
        let body = axum::body::to_bytes(whole.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.len(), size);
    }
}

#[tokio::test]
async fn a_large_file_is_streamed_a_piece_at_a_time() {
    let lab = lab("large");
    let response = send(
        &lab,
        "/api/v1/files/ana-files/content?path=docs/big.bin",
        ANA,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-length"],
        files_contract::BIG.to_string().as_str()
    );
    let mut stream = response.into_body().into_data_stream();
    let mut received = 0usize;
    let mut pieces = 0;
    while let Some(piece) = stream.next().await {
        let piece = piece.unwrap();
        // Never more than one piece in memory: the file is not read whole.
        assert!(piece.len() <= CHUNK_MAX);
        for (i, byte) in piece.iter().enumerate() {
            assert_eq!(*byte, files_contract::big_byte(received + i));
        }
        received += piece.len();
        pieces += 1;
    }
    assert_eq!(received, files_contract::BIG);
    assert!(pieces >= 4);
}

#[tokio::test]
async fn a_source_that_falls_mid_download_cuts_the_answer() {
    let lab = lab("falls");
    let response = send(
        &lab,
        "/api/v1/files/ana-falls/content?path=docs/big.bin",
        ANA,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let whole = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    assert!(whole.is_err(), "a cut download read as complete");
}

#[tokio::test]
async fn the_section_and_its_places_lead_to_the_files() {
    let lab = lab("section");
    let (status, screen) = json_of(&lab, "/api/v1/files/ui", ANA).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(screen["blocks"][0]["command"]["action"], "open");
    assert_eq!(screen["blocks"][1]["type"], "cards");
    // Without installed apps the section says its apps could not be read;
    // what it shows of its own leads all the same.
    let (status, page, _) = get(&lab, "/sections/files", ANA).await;
    assert_ne!(status, StatusCode::NOT_FOUND);
    let page = String::from_utf8_lossy(&page);
    assert!(page.contains("/files/ana-files?path="), "{page}");
    // A place opened by any front end.
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/ui/open")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {ANA}"))
        .body(Body::from(
            json!({ "kind": "folder", "source": "family", "path": "recipes" }).to_string(),
        ))
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(String::from_utf8_lossy(&bytes).contains("bread notes.txt"));
}
