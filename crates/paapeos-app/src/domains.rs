//! What a declared section shows of its own, before the apps placed in it
//! (ADR 26): a section whose id is `home` shows the smart home, one whose
//! id is `messages` the caller's own messages, one whose id is `games` the
//! game libraries. The id is
//! the convention; the owner declares the section, with its names, icon
//! and place, in `[[sections]]` as any other.

use crate::screens::Texts;
use crate::Service;
use paapeos_core::presentation::ui::Block;

/// The section ids that show something of their own, and what.
pub const LEADS: [&str; 3] = ["home", "messages", "games"];

impl Service {
    /// The blocks the section `section` shows before its apps, built for
    /// `tx.caller`: nothing for a section that is not one of [`LEADS`].
    pub async fn section_lead(&self, section: &str, tx: &Texts<'_>) -> Vec<Block> {
        match section {
            "home" => crate::screens::home::home_blocks(tx, &self.home(tx.caller).await),
            "messages" => {
                crate::screens::messages::messages_blocks(tx, &self.messages(tx.caller).await)
            }
            "games" => crate::screens::games::games_blocks(tx, &self.games().await),
            _ => Vec::new(),
        }
    }
}
