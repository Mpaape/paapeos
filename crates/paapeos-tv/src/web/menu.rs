//! The person's menu (`GET /api/v1/menu`): the places the television has, in
//! the order they arranged them, with what they turned off.
use super::{net, with};
use paapeos_core::shell::menu::MenuView;

/// Reads the menu for `server` and the credential and puts the bar in its
/// order. A server from before the menu (`404`), or one that does not answer
/// in time, leaves the bar as it is. It is read beside the screen, never
/// holding the first picture.
pub(super) fn refresh(server: String, credential: Option<String>) {
    wasm_bindgen_futures::spawn_local(async move {
        let url = format!("{server}/api/v1/menu");
        let answer = net::text("GET", &url, None, credential.as_deref(), None).await;
        let Ok((status, body)) = answer else {
            return;
        };
        if !(200..300).contains(&status) {
            return;
        }
        let Ok(menu) = serde_json::from_str::<MenuView>(&body) else {
            return;
        };
        with(|app| {
            if app.settings.server.as_deref() == Some(server.as_str())
                && app.settings.credential.as_deref() == credential.as_deref()
                && app.account.menu() != Some(&menu)
            {
                app.account.takes_menu(menu);
                app.refresh_bar();
            }
        });
    });
}
