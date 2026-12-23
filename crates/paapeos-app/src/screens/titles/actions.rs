//! What a person can do from the page of a film or an episode. Nothing yet:
//! a page only says what the title is and how far it was watched.

use super::{Block, Texts, TitleView};

/// The blocks right under the head of a film's or an episode's page.
pub(super) fn actions(_tx: &Texts, _view: &TitleView) -> Vec<Block> {
    Vec::new()
}
