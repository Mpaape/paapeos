//! Choosing a console in the television: the server is asked with the
//! television's own credential, and each step is said. The rules are
//! [`crate::consoles`].
use super::{games, net, no_house, show as show_again, sign_out, tr, with, App, Ask};
use crate::consoles::{self as rules, Begin, Console, Step};
use paapeos_core::consoles::ConvertersView;

/// The converters and their consoles, as the server has them now.
pub(super) async fn read(
    server: &str,
    credential: Option<&str>,
) -> Result<ConvertersView, net::Failure> {
    let url = format!("{server}/api/v1/games/consoles");
    net::json("GET", &url, None, credential).await
}

/// The place of a chosen console: each step said, until the input to choose
/// is named or it is said why not.
pub(super) fn show(app: &mut App, console: Console) -> Option<Ask> {
    app.title.clone_from(&console.name);
    app.say("");
    let Some(server) = app.settings.server.clone() else {
        app.put(vec![no_house()], true, true);
        return None;
    };
    let first = match rules::begin(&console) {
        Begin::Choose => Step::Choosing,
        Begin::Look => Step::Looking,
        Begin::NotAllowed => Step::NotAllowed,
    };
    draw(app, &console, &first);
    if first.is_last() {
        return None;
    }
    let credential = app.settings.credential.clone();
    let work = choose(app.shown, server, credential, console);
    Some(Ask::Work(Box::pin(work)))
}

fn draw(app: &mut App, console: &Console, step: &Step) {
    games::draw(app, &rules::told(console, step, tr()), step.is_last());
}

/// Draws a step while its screen is still the one in front.
fn tell(shown: u32, console: &Console, step: &Step) -> bool {
    with(|app| {
        let here = app.shown == shown;
        if here {
            draw(app, console, step);
        }
        here
    })
    .unwrap_or(false)
}

async fn choose(shown: u32, server: String, credential: Option<String>, mut console: Console) {
    let token = credential.as_deref();
    if rules::begin(&console) == Begin::Look {
        if let Ok(view) = read(&server, token).await {
            console = rules::now(&view, console);
        }
        let step = match rules::begin(&console) {
            Begin::Choose => Step::Choosing,
            Begin::Look => Step::Silent,
            Begin::NotAllowed => Step::NotAllowed,
        };
        // The person may have left: nothing is chosen then.
        if !tell(shown, &console, &step) || step.is_last() {
            return;
        }
    }
    let url = format!("{server}/api/v1/actions/{}", rules::SELECT);
    let body = serde_json::json!({
        "arguments": { "converter": console.converter, "console": console.id }
    })
    .to_string();
    let answer = net::patient("POST", &url, Some(&body), token, None, rules::PATIENCE_MS).await;
    let step = match answer {
        Ok((401, _)) => {
            let signed_out = with(|app| {
                let here = app.shown == shown;
                if here {
                    sign_out(app, &server);
                }
                here
            });
            if signed_out == Some(true) {
                show_again();
            }
            return;
        }
        Ok((_, body)) => rules::answered(&body, &console),
        Err(_) => Step::Unknown,
    };
    tell(shown, &console, &step);
}
