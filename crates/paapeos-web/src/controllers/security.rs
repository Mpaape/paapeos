//! The Security module's routes (ADR 33): its JSON, and the house's
//! authority as a device installs it. The use cases build everything; the
//! two actions go through the catalog (`POST /api/v1/actions/{id}`).

use crate::auth::Caller;
use crate::reach::Arrival;
use crate::reach_view::{self, After};
use crate::{page, Shared};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_core::exposure::certs::{apple_profile, der_of, System};
use paapeos_core::model::Module;
use serde_json::json;

fn not_found(message: &str) -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": message }))).into_response()
}

/// `GET /api/v1/security`: every service compared, the house's
/// certificates, and what to look at.
pub(crate) async fn api(State(state): State<Shared>) -> Response {
    Json(&*state.service.security().await).into_response()
}

/// `GET /api/v1/security/services/{id}`: one service, compared.
pub(crate) async fn api_service(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.service.security().await.reach.service(&id) {
        Some(service) => Json(service).into_response(),
        None => not_found("no service has that id"),
    }
}

/// `GET /api/v1/trust`: the house's authority, public data only: its
/// subject, fingerprint, end and certificate. Public, so a device that
/// does not trust the house yet can fetch it; the fingerprint is compared
/// through another channel.
pub(crate) async fn api_trust(State(state): State<Shared>) -> Response {
    match state.service.house_authority().await {
        Some(authority) => Json(json!({
            "subject": authority.subject,
            "fingerprint": authority.fingerprint,
            "not_after": authority.not_after,
            "pem": authority.pem,
        }))
        .into_response(),
        None => not_found("no internal authority is known"),
    }
}

/// `GET /trust/house.crt`: the authority in PEM, to download.
pub(crate) async fn certificate(State(state): State<Shared>) -> Response {
    match state.service.house_authority().await {
        Some(authority) => (
            [
                (header::CONTENT_TYPE, "application/x-x509-ca-cert"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"paapeos-ca.crt\"",
                ),
            ],
            authority.pem,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `GET /trust/house.mobileconfig`: a configuration profile for iPhone,
/// iPad and Mac, signed when a certificate is configured for it (ADR 55).
pub(crate) async fn profile(State(state): State<Shared>) -> Response {
    let Some(authority) = state.service.house_authority().await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(der) = der_of(&authority.pem) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "application/x-apple-aspen-config"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"paapeos.mobileconfig\"",
            ),
        ],
        state
            .service
            .signed_profile(apple_profile(&state.server.title, &der))
            .await,
    )
        .into_response()
}

/// The system the browser names in its `User-Agent`.
fn system(headers: &HeaderMap) -> Option<System> {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .and_then(System::from_user_agent)
}

/// `GET /trust`: the server's certificate. One button and the steps for the
/// reader's system; the fingerprint to compare, as text and as a QR code to
/// read with a device already signed in (ADR 33); then the other systems.
/// Asked for in clear, the page of [`crate::reach`] answers instead when the
/// server has an https address; without one, this one has no fingerprint.
pub(crate) async fn trust_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Extension(arrived): Extension<Arrival>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Security));
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let system = system(&headers);
    let house = super::device::base_url(&state, &headers);
    let guide = state.service.trust_guide(&tx, system, Some(&house)).await;
    let home = crate::home_of(&state, &caller);
    let then = match caller.principal {
        Some(_) => After::GoOn(&home),
        None => After::SignIn,
    };
    let in_clear = arrived == Arrival::Http;
    page(reach_view::trust(
        &cx,
        &guide,
        system.is_some(),
        &then,
        in_clear,
    ))
}
