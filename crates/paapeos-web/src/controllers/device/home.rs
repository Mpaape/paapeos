//! What the home of a signed-in person does about other devices and people
//! (ADR 86): the requests that wait for them and their one answer, the
//! approvals they may still undo, the address a device of theirs opens, and
//! invitations. Browser sessions only: a program's credential answers with
//! `POST /api/v1/device/approve`.
//!
//! Every text comes in the reader's language, so the shell and the page
//! `/device` say the same words and follow the same rules, which are here
//! and in `paapeos_app::device_login`, never in the script.

use super::*;
use crate::controllers::actions::CSRF_HEADER;
use crate::gate_view::known::{self, Words};
use axum::extract::rejection::JsonRejection;
use axum::extract::Path;
use paapeos_app::device_login::InvitationWaiting;
use serde_json::{json, Value};

/// What went wrong, in words, and a short code for a script.
fn refused(status: StatusCode, code: &str, words: &str) -> Response {
    (status, Json(json!({ "error": words, "code": code }))).into_response()
}

/// Whoever may ask here: the holder of a browser session, on a page of this
/// site.
///
/// # Errors
///
/// The answer to anybody else.
fn person_here<'a>(
    caller: &'a Caller,
    headers: &HeaderMap,
) -> Result<(&'a Principal, &'a str), Response> {
    let (Some(principal), Some(session), Via::Session) =
        (&caller.principal, caller.session.as_deref(), caller.via)
    else {
        return Err(refused(
            StatusCode::FORBIDDEN,
            "session",
            "only a person signed in with a browser answers here",
        ));
    };
    if !from_this_site(headers) {
        return Err(refused(
            StatusCode::FORBIDDEN,
            "origin",
            "cross-origin request refused",
        ));
    }
    Ok((principal, session))
}

/// The same for what changes something: with the session's CSRF token.
///
/// # Errors
///
/// As [`person_here`].
fn person_acts<'a>(
    caller: &'a Caller,
    headers: &HeaderMap,
) -> Result<(&'a Principal, &'a str), Response> {
    let person = person_here(caller, headers)?;
    let sent = headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if caller.csrf_matches(sent) {
        Ok(person)
    } else {
        Err(refused(
            StatusCode::FORBIDDEN,
            "csrf",
            "a browser session must send its CSRF token in X-CSRF-Token",
        ))
    }
}

/// How `error` is told.
fn told(cx: &views::Ctx<'_>, error: &DeviceLoginError) -> Response {
    match error {
        DeviceLoginError::Refused(DeviceError::FirstDay(day)) => refused(
            StatusCode::FORBIDDEN,
            "first_day",
            &first_day_words(cx, *day),
        ),
        DeviceLoginError::Refused(DeviceError::NeedsProof) => {
            refused(StatusCode::FORBIDDEN, "proof", cx.t("approve.needs_proof"))
        }
        DeviceLoginError::Refused(DeviceError::TooMany { retry_after }) => refused(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many",
            &views::wait_text(cx, *retry_after),
        ),
        DeviceLoginError::Refused(DeviceError::Full) => refused(
            StatusCode::TOO_MANY_REQUESTS,
            "full",
            cx.t("device.invite_full"),
        ),
        DeviceLoginError::Refused(DeviceError::NotAllowed(_)) => {
            refused(StatusCode::FORBIDDEN, "role", cx.t("device.not_allowed"))
        }
        _ => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            cx.t("device.unavailable"),
        ),
    }
}

/// The QR code of `text` for the script to draw: `side` modules, and the path
/// of the dark ones.
fn code_of(text: &str) -> Option<Value> {
    qr::squares(text).map(|(side, path)| json!({ "side": side, "path": path }))
}

fn gone(cx: &views::Ctx<'_>) -> Response {
    refused(StatusCode::NOT_FOUND, "gone", cx.t("approve.none"))
}

/// The people a request may be approved for: names, and names shown.
pub(super) fn people(state: &Shared) -> Vec<(String, String)> {
    state
        .auth
        .roster()
        .people()
        .map(|person| (person.name.clone(), person.shown().to_string()))
        .collect()
}

/// One request as the shell draws it, approved as `set` says.
fn drawn(
    state: &Shared,
    cx: &views::Ctx<'_>,
    approver: &Principal,
    session: &str,
    waiting: &Waiting,
    set: &Set,
) -> Result<Value, (StatusCode, &'static str)> {
    let access = access_of(state, approver, waiting, set)?;
    let choose = chosen_among(waiting, &access);
    let people = people(state);
    let request = gate_view::Request {
        waiting,
        access: &access,
        approver,
        choose,
        people: &people,
        more: None,
        may_answer: true,
        fingerprint: None,
    };
    let Words {
        meta,
        whom,
        role,
        how,
        phone,
    } = known::words(cx, &request);
    let program = waiting.kind == SessionKind::Device;
    Ok(json!({
        "id": waiting.id,
        "device": waiting.device,
        "from": waiting.from,
        "local": waiting.inside,
        "requested_at": time::rfc3339(waiting.requested_at),
        "expires_at": time::rfc3339(waiting.expires_at),
        "meta": meta,
        "whom": whom,
        "access": role,
        "how": how,
        "phone": phone,
        "user": access.whom.slug(),
        "role": access.role.slug(),
        "today": access.today,
        "answer": if choose { "choose" } else { "type" },
        "choices": waiting.choices.as_ref().filter(|_| choose),
        "digits": waiting.digits,
        // A program shows eight letters where it shows no digits.
        "letters": program,
        // Where the approver confirms who they are first, and comes back.
        "prove": gate_view::proof_first(cx, &request)
            .map(|url| json!({ "url": url, "text": cx.t("auth.prove") })),
        // It opened the address this very session shows.
        "added": waiting.offered_by.as_deref() == Some(session),
        // A program is changed on its page, with what it may read.
        "change": program.then(|| gate_view::request_path(&waiting.id) + "&change=on"),
    }))
}

/// `GET /api/v1/device/requests`: what waits for the caller to answer, the
/// newest first, and the rest of what their home shows of other devices.
pub(crate) async fn requests(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let (principal, session) = match person_here(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    let never = state.auth.never_approves(session).await;
    let waiting = if never {
        Vec::new()
    } else {
        state.auth.requests_for(principal).await
    };
    let requests: Vec<Value> = waiting
        .iter()
        .filter_map(|one| drawn(&state, &cx, principal, session, one, &Set::default()).ok())
        .collect();
    let approvals: Vec<Value> = state
        .auth
        .let_in(principal)
        .await
        .iter()
        // Nobody undoes the approval that let their own device in: that
        // would put out the very device they hold.
        .filter(|one| one.session.as_deref() != Some(session))
        .map(|one| approval(&cx, principal, one, &state.auth.shown_name(&one.name)))
        .collect();
    let invitations: Vec<Value> = if principal.role.may_act() {
        state
            .auth
            .invitations()
            .await
            .iter()
            .map(|one| invitation(&state, &cx, one))
            .collect()
    } else {
        Vec::new()
    };
    Json(json!({
        "more": requests.len().saturating_sub(1),
        "requests": requests,
        "approvals": approvals,
        "invitations": invitations,
        "offer": state.auth.offer_contested(session).map(|contested| json!({ "contested": contested })),
        "devices": state.auth.devices_of(principal).await,
        "first_day": caller.first_day.map(|day| time::rfc3339(day.until())),
    }))
    .into_response()
}

/// The line `key` about somebody let in: who, on what device and as what.
fn words_of(cx: &views::Ctx<'_>, key: &str, shown: &str, device: &str, role: Role) -> String {
    let device = if device.is_empty() {
        cx.t("approve.unknown")
    } else {
        device
    };
    cx.t(key)
        .replace("{device}", device)
        .replace("{role}", &known::role_word(cx, role))
        .replace("{name}", shown)
}

fn approval(cx: &views::Ctx<'_>, viewer: &Principal, one: &LetIn, shown: &str) -> Value {
    let say = |key: &str| words_of(cx, key, shown, &one.device, one.role);
    json!({
        "id": one.approval.id,
        "line": say("undo.line"),
        "removed": say("undo.removed_line"),
        "mine": one.approval.by == viewer.name,
        "at": time::rfc3339(one.at),
    })
}

fn invitation(state: &Shared, cx: &views::Ctx<'_>, one: &InvitationWaiting) -> Value {
    json!({
        "id": one.id,
        "title": cx.t("invite.for").replace("{name}", &state.auth.shown_name(&one.person)),
        "terms": known::terms(cx, one.role),
        "expires_at": time::rfc3339(one.expires_at),
    })
}

/// `GET /api/v1/device/requests/{id}`: that request as it would be approved
/// with what the query sets, and what may be set.
pub(crate) async fn request(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(set): Query<Set>,
) -> Response {
    let (principal, session) = match person_here(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    let waiting = state.auth.requests_for(principal).await;
    let Some(waiting) = waiting.iter().find(|one| one.id == id) else {
        return gone(&cx);
    };
    let request = match drawn(&state, &cx, principal, session, waiting, &set) {
        Ok(request) => request,
        Err((status, key)) => return refused(status, "access", cx.t(key)),
    };
    let day = caller.first_day.is_some();
    Json(json!({
        "request": request,
        "users": known::users(&cx, principal, waiting, &people(&state)),
        "roles": known::roles(&cx, principal.role, day, "approve.typed_hint"),
    }))
    .into_response()
}

/// The one answer to a request, or its refusal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnswerBody {
    /// The verification code.
    #[serde(default)]
    answer: String,
    /// Whether it was chosen among the three, and not typed.
    #[serde(default)]
    chosen: bool,
    #[serde(default)]
    refuse: bool,
    /// `me`, `new` or `person:<name>`.
    #[serde(default)]
    user: String,
    #[serde(default)]
    role: String,
    /// Whether it ends today.
    #[serde(default)]
    today: bool,
}

/// `POST /api/v1/device/requests/{id}`: the answer.
pub(crate) async fn answer(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Json<AnswerBody>, JsonRejection>,
) -> Response {
    let (approver, session) = match person_acts(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    let Ok(Json(body)) = body else {
        return refused(StatusCode::BAD_REQUEST, "invalid", "send {\"answer\": ...}");
    };
    if body.refuse {
        let named = crate::auth::Named::default();
        let denied = state
            .auth
            .decide_device(approver, session, &id, Decision::Deny, named)
            .await;
        return match denied {
            Ok(_) => Json(json!({ "refused": true })).into_response(),
            Err(DeviceLoginError::Refused(DeviceError::NotFound)) => gone(&cx),
            Err(error) => told(&cx, &error),
        };
    }
    let code = body.answer.trim().to_string();
    if code.is_empty() {
        return refused(StatusCode::BAD_REQUEST, "code", cx.t("approve.type"));
    }
    let answer = if body.chosen {
        Answer::Chosen(code)
    } else {
        Answer::Typed(code)
    };
    let set = Set {
        who: body.user,
        role: body.role,
        term: if body.today { "today" } else { "" }.to_string(),
        ..Set::default()
    };
    match give(&state, approver, session, &id, &answer, &set).await {
        Ok(given) => {
            let line = words_of(&cx, "undo.line", &given.shown, &given.device, given.role);
            Json(json!({ "approved": { "id": given.approval, "line": line } })).into_response()
        }
        Err(Unanswered::Missing) => gone(&cx),
        Err(Unanswered::Wrong) => refused(StatusCode::CONFLICT, "mismatch", cx.t("approve.wrong")),
        Err(Unanswered::Never) => {
            refused(StatusCode::FORBIDDEN, "never", cx.t("devices.no_approve"))
        }
        Err(Unanswered::Cannot(status, key)) => refused(status, "access", cx.t(key)),
        Err(Unanswered::NotAdded) => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "not_added",
            cx.t("approve.not_added"),
        ),
        Err(Unanswered::Refused(error)) => told(&cx, &error),
    }
}

/// `POST /api/v1/device/approvals/{id}/undo`: takes an approval of the last
/// day back.
pub(crate) async fn undo_approval(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (by, _) = match person_acts(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    match undo(&state, by, &id).await {
        Ok(Some((one, shown))) => {
            let line = approval(&cx, by, &one, &shown)["removed"].clone();
            Json(json!({ "undone": { "id": id, "line": line } })).into_response()
        }
        Ok(None) => gone(&cx),
        Err(SessionError::FirstDay(day)) => refused(
            StatusCode::FORBIDDEN,
            "first_day",
            &first_day_words(&cx, day),
        ),
        Err(error) => told(&cx, &DeviceLoginError::Sessions(error)),
    }
}

/// `POST /api/v1/device/offer`: shows an address for another device of the
/// caller's own. It holds this server's address and a marker that says whose
/// request it is, and gives nothing.
pub(crate) async fn offer(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let (principal, session) = match person_acts(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    if state.auth.never_approves(session).await {
        // Its request would never be shown here.
        return refused(StatusCode::FORBIDDEN, "never", cx.t("devices.no_approve"));
    }
    let marker = match state.auth.offer_device(principal, session) {
        Ok(marker) => marker,
        Err(error) => return told(&cx, &error),
    };
    let base = base_url(&state, &headers);
    let url = format!("{base}/login?add={marker}");
    Json(json!({
        "address": base.split_once("://").map_or(base.as_str(), |(_, rest)| rest),
        "qr": code_of(&url),
        "url": url,
        "expires_in": paapeos_app::device_login::OFFER_TTL,
    }))
    .into_response()
}

/// `DELETE /api/v1/device/offer`: that address asks nothing more.
pub(crate) async fn end_offer(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    match person_acts(&caller, &headers) {
        Ok((_, session)) => {
            state.auth.end_offer(session);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(response) => response,
    }
}

/// Whom an invitation is for.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InvitationBody {
    #[serde(default)]
    name: String,
    /// What a new person is; somebody who exists keeps their role.
    role: Role,
}

/// `POST /api/v1/device/invitations`: invites a person, created when the name
/// is new. A member's link may be sent; anybody else's is only a QR code.
pub(crate) async fn invite(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Result<Json<InvitationBody>, JsonRejection>,
) -> Response {
    let (by, session) = match person_acts(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    if !by.role.may_act() {
        return refused(
            StatusCode::FORBIDDEN,
            "role",
            cx.t("device.invite_operator_only"),
        );
    }
    let asked = match body {
        Ok(Json(body)) if body.role.for_people() => body,
        _ => return refused(StatusCode::BAD_REQUEST, "role", cx.t("device.not_allowed")),
    };
    let Some(shown) = request_name(&asked.name) else {
        return refused(StatusCode::BAD_REQUEST, "name", cx.t("end.name"));
    };
    let base = match invitation_base(&state, &headers) {
        Ok(base) => base,
        Err(key) => return refused(StatusCode::SERVICE_UNAVAILABLE, "address", cx.t(key)),
    };
    let known = state
        .auth
        .roster()
        .called(&shown)
        .map(|person| (person.name.clone(), person.role));
    let role = known.as_ref().map_or(asked.role, |(_, role)| *role);
    if let (true, Some(day)) = (role.may_read(), caller.first_day) {
        let error = DeviceLoginError::Refused(DeviceError::FirstDay(day));
        let whom = known.as_ref().map_or(shown.as_str(), |(name, _)| name);
        state.auth.admit_refused(&by.name, whom, &error).await;
        return told(&cx, &error);
    }
    let made = known.is_none();
    let name = match known {
        Some((name, _)) => name,
        None => match add_person(&state, by, &shown, role).await {
            Ok(name) => name,
            Err(error) => {
                eprintln!("paapeos-web: a person could not be added by an invitation: {error}");
                return refused(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not_added",
                    cx.t("invite.not_added"),
                );
            }
        },
    };
    let invited = state
        .auth
        .invite_person_with_session(by, session, &name, made)
        .await;
    match invited {
        Ok((ticket, id, lifetime)) => {
            let url = format!("{base}{ENROL_PATH}#{ticket}");
            Json(json!({
                "id": id,
                "title": cx.t("invite.for").replace("{name}", &state.auth.shown_name(&name)),
                "terms": known::terms(&cx, role),
                "qr": code_of(&url),
                // An administrator's or a reader's stays on this screen.
                "url": (role == Role::Member).then_some(url),
                "expires_in": lifetime,
            }))
            .into_response()
        }
        Err(error) => {
            state.auth.admit_refused(&by.name, &name, &error).await;
            if made {
                take_out(&state, by, &name, role).await;
            }
            told(&cx, &error)
        }
    }
}

/// `DELETE /api/v1/device/invitations/{id}`: takes back an invitation that
/// waits, with the person it created when nothing else is theirs.
pub(crate) async fn cancel_invitation(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (by, _) = match person_acts(&caller, &headers) {
        Ok(person) => person,
        Err(response) => return response,
    };
    let cx = state.ctx(&headers, &caller, None);
    match state.auth.cancel_invitation(by, &id).await {
        Ok(Some(one)) => {
            if one.made {
                take_out(&state, by, &one.person, one.role).await;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(None) => gone(&cx),
        Err(error) => told(&cx, &error),
    }
}

/// Where the page of an invitation asks whom it is for.
pub(crate) const NAME_PATH: &str = "/device/enrol/name";

/// `POST /device/enrol/name`: the display name of whom a live invitation is
/// for, to whoever holds its ticket, and nothing else: not the role, not who
/// invited. A ticket that is spent, expired or unknown gets one answer.
/// Nothing is spent. From this site only, and limited with the downloads.
pub(crate) async fn invited_name(State(state): State<Shared>, request: Request) -> Response {
    if !from_this_site(request.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let place = origin_of(&state, &request).1;
    let ticket = match Form::<Redemption>::from_request(request, &state).await {
        Ok(Form(form)) => form.ticket,
        Err(_) => String::new(),
    };
    match state.auth.invited_name(ticket.trim(), &place).await {
        Some(Some(name)) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "name": name })),
        )
            .into_response(),
        Some(None) => (StatusCode::GONE, Json(json!({}))).into_response(),
        None => (StatusCode::TOO_MANY_REQUESTS, Json(json!({}))).into_response(),
    }
}
