//! The client decides by feature and refuses a server it cannot work with
//! as `incompatible`, not as a confusing decode error (ADR 21). The
//! servers here are fakes that answer only `/api/v1/version` (and the
//! schema), so each can claim what a newer or older server would.

use axum::routing::get;
use axum::{Json, Router};
use paapeos_client::{Client, ClientConfig, ClientError};
use serde_json::{json, Value};
use std::time::Duration;

async fn fake(version: Value) -> Client {
    let app = Router::new()
        .route("/api/v1/version", get(move || async move { Json(version) }))
        .route(
            "/api/v1/schema",
            get(|| async { Json(json!({ "$defs": {} })) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let config = ClientConfig::new(&format!("http://{address}"))
        .unwrap()
        .system_proxy(false)
        .with_timeout(Duration::from_secs(5));
    Client::new(config).unwrap()
}

#[tokio::test]
async fn a_server_of_another_major_version_is_incompatible() {
    let client = fake(json!({ "name": "paapeos", "version": "2.0.0", "api": 2 })).await;
    let error = client.compatibility().await.unwrap_err();
    assert!(
        matches!(&error, ClientError::Incompatible { server, .. } if server == "2.0.0"),
        "{error:?}"
    );
    assert_eq!(error.kind(), "incompatible");
}

#[tokio::test]
async fn a_server_that_serves_only_newer_clients_is_incompatible() {
    let client = fake(json!({
        "name": "paapeos", "version": "9.1.0", "api": 1, "min_client": "9.0.0", "features": []
    }))
    .await;
    let error = client.compatibility().await.unwrap_err();
    assert!(error.to_string().contains("upgrade the client"), "{error}");
}

#[tokio::test]
async fn an_older_server_is_compatible_but_has_no_features() {
    let client = fake(json!({ "name": "paapeos", "version": "0.9.0" })).await;
    let server = client.compatibility().await.unwrap();
    assert_eq!(server.api, 1);
    // The schema is checked by feature: an older server never gets asked
    // for a route it does not have.
    let error = client.schema().await.unwrap_err();
    assert!(
        matches!(&error, ClientError::Incompatible { reason, .. } if reason.contains("`schema`")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_newer_server_with_unknown_features_is_compatible() {
    let client = fake(json!({
        "name": "paapeos", "version": "0.12.0", "api": 1, "min_client": "0.10.0",
        "features": ["schema", "teleport"], "something_new": true
    }))
    .await;
    assert!(client.require("teleport").await.is_ok());
    assert!(client.schema().await.unwrap()["$defs"].is_object());
}

#[tokio::test]
async fn no_code_is_asked_for_by_a_client_the_server_does_not_serve() {
    use paapeos_client::approval;
    let newer = fake(json!({ "name": "paapeos", "version": "9.1.0", "api": 1, "min_client": "9.0.0", "features": [] })).await;
    let error = approval::ask(&newer, "laptop").await.unwrap_err();
    assert_eq!(error.kind(), "incompatible");
    // One that fits is asked: this fake has no such route.
    let same = fake(json!({ "name": "paapeos", "version": "0.14.0" })).await;
    let error = approval::ask(&same, "laptop").await.unwrap_err();
    assert_eq!(error.kind(), "not_found");
}
