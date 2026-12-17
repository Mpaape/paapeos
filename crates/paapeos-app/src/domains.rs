//! What a declared section shows of its own, before the apps placed in it
//! (ADR 26): a section whose id is `home` shows the smart home, one whose
//! id is `messages` the caller's own messages, one whose id is `games` the
//! game libraries, one whose id is `study` the caller's study decks, one
//! whose id is `updates` the updates of the lab (ADR 34). The id is
//! the convention; the owner declares the section, with its names, icon
//! and place, in `[[sections]]` as any other.

use crate::screens::Texts;
use crate::Service;
use paapeos_core::presentation::ui::Block;

/// The section ids that show something of their own, and what.
pub const LEADS: [&str; 5] = ["home", "messages", "games", "study", "updates"];

impl Service {
    /// The blocks the section `section` shows before its apps, built for
    /// `tx.caller`: nothing for a section that is not one of [`LEADS`].
    pub async fn section_lead(&self, section: &str, tx: &Texts<'_>) -> Vec<Block> {
        match section {
            "home" => crate::screens::home::home_blocks(tx, &self.home(tx.caller).await),
            "messages" => {
                crate::screens::messages::messages_blocks(tx, &self.messages(tx.caller).await)
            }
            "games" => crate::screens::games::games_blocks(tx, &self.game_libraries().await),
            "study" => crate::screens::study::study_blocks(tx, &self.study(tx.caller).await),
            "updates" => {
                crate::screens::updates::updates_blocks(tx, &self.updates_overview().await)
            }
            _ => Vec::new(),
        }
    }
}
