//! The titles somebody asked for, on their way to the house. Not in this
//! build yet: the bar offers no way here, and the home has no row of them.
use super::{message, tr, App, Ask};
use crate::draw::Band;

/// Whether the bar of places offers the entry.
pub(super) const OFFERED: bool = false;

/// Draws the place.
pub(super) fn show(app: &mut App) -> Option<Ask> {
    app.title = tr("Requests", "Pedidos").to_owned();
    let words = tr(
        "This is not in this version yet.",
        "Isto ainda não está nesta versão.",
    );
    app.put(vec![message("", words, None, false)], true, true);
    None
}

/// The row of the home screen; `None` when there is nothing to show.
pub(super) async fn home_row(_server: &str, _credential: Option<&str>) -> Option<Band> {
    None
}
