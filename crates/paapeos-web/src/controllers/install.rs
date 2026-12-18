//! `/install` and `/install.ps1`: the scripts of the one-line installers
//! (ADR 43). Public: they hold no secret, only a checked release's version,
//! source and checksums; the enrolment token stays on the machine.

use crate::Shared;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use paapeos_app::pool::install::{Script, Scripts};

/// `GET /install`: the script for Linux and macOS.
pub(crate) async fn unix(State(state): State<Shared>) -> Response {
    script(&state, |scripts| &scripts.unix).await
}

/// `GET /install.ps1`: the script for Windows `PowerShell`.
pub(crate) async fn windows(State(state): State<Shared>) -> Response {
    script(&state, |scripts| &scripts.windows).await
}

fn text(status: StatusCode, body: String) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn script(state: &Shared, pick: fn(&Scripts) -> &Script) -> Response {
    let Some(installers) = state.pool().and_then(|pool| pool.installers()) else {
        return text(
            StatusCode::NOT_FOUND,
            "paapeos-install: this server does not serve install scripts ([pool] or [pool.install] is off)\n".into(),
        );
    };
    match installers.scripts().await {
        Ok(scripts) => text(StatusCode::OK, pick(&scripts).body.clone()),
        // The reason names the mirror and what its connection answered:
        // it goes to the server's log and to the enrolment page, which
        // only operators see, never to this public route.
        Err(_) => text(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "paapeos-install: no script for {} yet: the release could not be checked; the server's log and its enrolment page say why\n",
                installers.version()
            ),
        ),
    }
}
