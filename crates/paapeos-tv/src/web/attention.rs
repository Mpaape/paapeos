//! The row of the home screen that says what needs a person. It reads the
//! overview's attention list, the same reading every other client uses.
use super::{net, with};
use crate::attention::{self as rules, Answer};
use crate::draw::Band;

/// The row of the home screen; `None` when there is nothing, or once the
/// home was left while it was read.
pub(super) async fn home_row(shown: u32, server: &str, credential: Option<&str>) -> Option<Band> {
    let url = format!("{server}/api/v1/overview");
    let answer = net::json::<Answer>("GET", &url, None, credential)
        .await
        .ok()?;
    if with(|app| app.shown == shown) != Some(true) {
        return None;
    }
    rules::home_row(&answer, super::LANG.get())
}
