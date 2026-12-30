//! Credentials of programs (ADR 22): issued, listed and revoked through
//! `/api/v1/credentials` and the Programs page (`/credentials`), every one
//! by an operator, their own by anyone else in person (ADR 52). The use
//! case decides; these only translate.

use crate::auth::{Caller, Via};
use crate::controllers::actions::CSRF_HEADER;
use crate::controllers::device::{provider_of, Ticked};
use crate::views;
use crate::{page, same_origin, Shared};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::credentials::CredentialError;
use paapeos_core::credentials::{ActorKind, CredentialInfo, IssuedCredential, NewCredential};
use paapeos_core::model::{Principal, Role};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What `GET /api/v1/credentials` answers.
#[derive(Debug, Serialize)]
pub(crate) struct CredentialList {
    credentials: Vec<CredentialInfo>,
}

fn status_of(error: &CredentialError) -> StatusCode {
    match error {
        CredentialError::NotAllowed(_) | CredentialError::NeedsProof => StatusCode::FORBIDDEN,
        CredentialError::TooMany { .. } => StatusCode::TOO_MANY_REQUESTS,
        CredentialError::Invalid(_) => StatusCode::BAD_REQUEST,
        CredentialError::Taken(_) | CredentialError::Full | CredentialError::OwnFull => {
            StatusCode::CONFLICT
        }
        CredentialError::Store(_) | CredentialError::NotAudited(_) => {
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

fn refusal(error: &CredentialError) -> Response {
    let body = Json(json!({ "error": error.to_string() }));
    let mut response = (status_of(error), body).into_response();
    if let CredentialError::TooMany { retry_after } = error {
        let seconds = HeaderValue::from(retry_after.as_secs().max(1));
        response.headers_mut().insert(RETRY_AFTER, seconds);
    }
    response
}

/// Whether a person signed in as themselves asks, not a program.
fn in_person(caller: &Caller) -> bool {
    caller.kind == Some(ActorKind::Person)
}

/// The caller, when it may change something through the API: a browser
/// session must send its CSRF token in `X-CSRF-Token`.
fn acting(caller: &Caller, headers: &HeaderMap) -> Result<Principal, Response> {
    let Some(principal) = caller.principal.clone() else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "sign in with an API token" })),
        )
            .into_response());
    };
    if caller.via == Via::Session {
        let sent = headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !same_origin(headers) || !caller.csrf_matches(sent) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "a browser session must send its CSRF token in X-CSRF-Token"
                })),
            )
                .into_response());
        }
    }
    Ok(principal)
}

/// `GET /api/v1/credentials`.
pub(crate) async fn api_list(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let Some(principal) = caller.principal.as_ref() else {
        return refusal(&CredentialError::NotAllowed("sign in".into()));
    };
    match state.auth.credentials(principal, in_person(&caller)).await {
        Ok(all) => Json(CredentialList {
            credentials: all.iter().map(|record| record.info()).collect(),
        })
        .into_response(),
        Err(error) => refusal(&error),
    }
}

/// `POST /api/v1/credentials`: the token is in the answer, this once.
pub(crate) async fn api_create(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let principal = match acting(&caller, &headers) {
        Ok(principal) => principal,
        Err(response) => return response,
    };
    let request: NewCredential = match paapeos_core::strict::json(&bytes) {
        Ok(request) => request,
        Err(error) => {
            return refusal(&CredentialError::Invalid(format!(
                "the body is not what this route takes: {error}"
            )))
        }
    };
    match state
        .auth
        .issue_credential(
            &principal,
            in_person(&caller),
            caller.session.as_deref(),
            "",
            request,
        )
        .await
    {
        Ok(issued) => (StatusCode::CREATED, Json(issued)).into_response(),
        Err(error) => refusal(&error),
    }
}

/// `DELETE /api/v1/credentials/{id}`.
pub(crate) async fn api_revoke(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let principal = match acting(&caller, &headers) {
        Ok(principal) => principal,
        Err(response) => return response,
    };
    match state
        .auth
        .revoke_credential(&principal, in_person(&caller), &id)
        .await
    {
        Ok(Some(event)) => Json(event).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such credential" })),
        )
            .into_response(),
        Err(error) => refusal(&error),
    }
}

/// The form of the Programs page.
#[derive(Deserialize)]
pub(crate) struct IssueForm {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) role: String,
    #[serde(default)]
    pub(crate) expires_in_days: String,
    #[serde(flatten)]
    pub(crate) reads: Ticked,
    #[serde(default)]
    csrf: String,
    /// The issuer's own token, typed again: needed to give out operator.
    #[serde(default)]
    token: String,
}

/// The revoke button of the Programs page.
#[derive(Deserialize)]
pub(crate) struct RevokeForm {
    #[serde(default)]
    id: String,
    #[serde(default)]
    csrf: String,
}

/// What the Programs page shows besides the list.
pub(crate) enum Outcome<'a> {
    /// Nothing happened.
    None,
    /// A credential was just issued: its token, this once.
    Issued(&'a IssuedCredential),
    /// What was asked was refused or failed.
    Problem(String),
    /// A program that acts was asked for without the issuer's own proof:
    /// what was sent, to send again with it.
    NeedsProof(&'a IssueForm),
}

async fn render_page(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    outcome: Outcome<'_>,
    status: StatusCode,
) -> Response {
    let list = match caller.principal.as_ref() {
        Some(principal) => state.auth.credentials(principal, in_person(caller)).await,
        None => Err(CredentialError::NotAllowed("sign in".into())),
    };
    let cx = state.ctx(headers, caller, None);
    let provider = provider_of(state, caller).await;
    let name = caller
        .principal
        .as_ref()
        .map_or("", |who| who.name.as_str());
    let proofs = views::Proofs {
        given: match &caller.session {
            Some(id) => state.auth.proved_now(id).await,
            None => false,
        },
        password: state.auth.password_confirms(name) == Some(true),
        provider: provider.as_ref(),
    };
    let single_sign_on = state.auth.sso().is_some();
    let markup = views::credentials(&cx, &list, &outcome, single_sign_on, &proofs);
    (status, page(markup)).into_response()
}

/// `GET /credentials`: the Programs page.
pub(crate) async fn page_list(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    render_page(&state, &caller, &headers, Outcome::None, StatusCode::OK).await
}

/// The caller of a form, when the form is genuine: a browser session, from
/// this site, with its CSRF token.
fn form_caller(caller: &Caller, headers: &HeaderMap, csrf: &str) -> Option<Principal> {
    let genuine = caller.via == Via::Session && same_origin(headers) && caller.csrf_matches(csrf);
    caller.principal.clone().filter(|_| genuine)
}

/// `POST /credentials`: issues a credential and shows its token once.
pub(crate) async fn page_issue(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<IssueForm>,
) -> Response {
    let Some(principal) = form_caller(&caller, &headers, &form.csrf) else {
        return crate::controllers::pages::expired(&state, &caller, &headers, "/credentials");
    };
    let expires_in_days = match form.expires_in_days.trim() {
        "" => None,
        days => match days.parse::<u64>() {
            Ok(days) => Some(days),
            Err(_) => {
                let problem = CredentialError::Invalid("the days must be a whole number".into());
                return render_page(
                    &state,
                    &caller,
                    &headers,
                    Outcome::Problem(problem.to_string()),
                    StatusCode::BAD_REQUEST,
                )
                .await;
            }
        },
    };
    let request = NewCredential {
        name: form.name.trim().to_string(),
        kind: ActorKind::parse(&form.kind).unwrap_or(ActorKind::Unknown),
        role: match form.role.as_str() {
            "operator" => Role::Operator,
            "member" => Role::Member,
            _ => Role::Viewer,
        },
        expires_in_days,
        reads: form.reads.reads(),
    };
    match state
        .auth
        .issue_credential(
            &principal,
            in_person(&caller),
            caller.session.as_deref(),
            &form.token,
            request,
        )
        .await
    {
        Err(CredentialError::NeedsProof) => {
            render_page(
                &state,
                &caller,
                &headers,
                Outcome::NeedsProof(&form),
                StatusCode::FORBIDDEN,
            )
            .await
        }
        Err(error @ CredentialError::TooMany { retry_after }) => {
            let cx = state.ctx(&headers, &caller, None);
            let why = views::wait_text(&cx, retry_after);
            render_page(
                &state,
                &caller,
                &headers,
                Outcome::Problem(why),
                status_of(&error),
            )
            .await
        }
        Ok(issued) => {
            render_page(
                &state,
                &caller,
                &headers,
                Outcome::Issued(&issued),
                StatusCode::CREATED,
            )
            .await
        }
        Err(error) => {
            render_page(
                &state,
                &caller,
                &headers,
                Outcome::Problem(error.to_string()),
                status_of(&error),
            )
            .await
        }
    }
}

/// `POST /credentials/revoke`.
pub(crate) async fn page_revoke(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<RevokeForm>,
) -> Response {
    let Some(principal) = form_caller(&caller, &headers, &form.csrf) else {
        return crate::controllers::pages::expired(&state, &caller, &headers, "/credentials");
    };
    match state
        .auth
        .revoke_credential(&principal, in_person(&caller), &form.id)
        .await
    {
        Ok(_) => Redirect::to("/credentials").into_response(),
        Err(error) => {
            render_page(
                &state,
                &caller,
                &headers,
                Outcome::Problem(error.to_string()),
                status_of(&error),
            )
            .await
        }
    }
}
