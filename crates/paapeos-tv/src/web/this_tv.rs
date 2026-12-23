//! This television's own place, and signing it out. What the place shows is
//! [`crate::this_tv`].
use super::media::segment;
use super::{net, show as show_again, sign_out as forget, tr, with, App, Ask, Place, Position};
use crate::nav::Whoami;
use crate::this_tv::{self as rules, About};
use paapeos_core::session::SessionList;
use wasm_bindgen_futures::spawn_local;

/// Draws the place with what is known, and asks who is signed in.
pub(super) fn show(app: &mut App) -> Ask {
    draw(app);
    app.say("");
    let (shown, server) = (app.shown, app.settings.server.clone());
    let credential = app.settings.credential.clone();
    Ask::Work(Box::pin(async move {
        let Some(server) = server else { return };
        ask_who(&server, credential.as_deref()).await;
        with(|app| {
            if app.shown == shown {
                draw(app);
            }
        });
    }))
}

/// Draws the place, or the question of signing out over it.
pub(super) fn draw(app: &mut App) {
    app.title = tr().this_television.to_owned();
    let bands = rules::place(
        &About {
            who: app.account.who(),
            signed_in: app.settings.credential.is_some(),
            house: app.settings.server.as_deref(),
            chosen_here: app.settings.chosen_here,
            version: env!("CARGO_PKG_VERSION"),
        },
        *app.history.current() == Place::SigningOut,
        tr(),
    );
    app.arrived(bands);
}

/// Asks the server whose the credential is. What it said before stands when
/// it does not answer, and an answer about a credential that was given up
/// meanwhile is nobody's.
pub(super) async fn ask_who(server: &str, credential: Option<&str>) {
    let url = format!("{server}/api/v1/whoami");
    if let Ok(who) = net::json::<Whoami>("GET", &url, None, credential).await {
        with(|app| {
            if app.settings.credential.as_deref() == credential {
                app.account.signed_in_as(who);
            }
        });
    }
}

/// Signs this television out. It forgets the credential at once, whatever
/// the server answers, and only then asks it to end the session.
pub(super) fn sign_out() {
    let signed_out = with(|app| {
        let server = app.settings.server.clone()?;
        let credential = app.settings.credential.clone()?;
        forget(app, &server);
        // Whoever signs in next begins at the home.
        app.history.turn(Place::SignIn, Position::default());
        Some((server, credential))
    });
    let Some(Some((server, credential))) = signed_out else {
        return;
    };
    show_again();
    let shown = with(|app| app.shown);
    spawn_local(async move {
        let ended = end_session(&server, &credential).await.is_some();
        with(|app| {
            // What is left to do is said wherever the person went meanwhile.
            if !ended || Some(app.shown) == shown {
                app.say(rules::signed_out(ended, tr()));
            }
        });
    });
}

/// Ends the session of `credential`; `None` when the server did not.
async fn end_session(server: &str, credential: &str) -> Option<()> {
    let url = format!("{server}/api/v1/sessions");
    let list: SessionList = net::json("GET", &url, None, Some(credential)).await.ok()?;
    let url = format!("{url}/{}", segment(rules::own_session(&list)?));
    let (status, _) = net::text("DELETE", &url, None, Some(credential), None)
        .await
        .ok()?;
    (200..300).contains(&status).then_some(())
}
