//! What a declared section shows of its own, before the apps placed in it
//! (ADR 26): a section whose id is `home` shows the smart home, one whose
//! id is `messages` the caller's own messages, one whose id is `games` the
//! game libraries, one whose id is `study` the caller's study decks, one
//! whose id is `updates` the updates of the lab (ADR 34), one whose id is
//! `files` the caller's folders and the ones shared with them (ADR 36), one
//! whose id is `projects` the projects (ADR 37), one whose id is `packages`
//! the packages and images (ADR 91). The id is
//! the convention; the owner declares the section, with its names, icon
//! and place, in `[[sections]]` as any other. Each is built for the asker
//! of `tx` (ADR 31): their own messages and decks, and the home and games
//! only when they are shown to them.

use crate::screens::Texts;
use crate::Service;
use paapeos_core::presentation::ui::Block;

/// The section ids that show something of their own, and what.
pub const LEADS: [&str; 8] = [
    "home", "messages", "games", "study", "updates", "files", "projects", "packages",
];

impl Service {
    /// The blocks the section `section` shows before its apps, built for
    /// `tx.caller`: nothing for a section that is not one of [`LEADS`].
    pub async fn section_lead(&self, section: &str, tx: &Texts<'_>) -> Vec<Block> {
        match section {
            "home" => match self.home(tx.asker).await {
                Some(home) => crate::screens::home::home_blocks(tx, &home),
                None => Vec::new(),
            },
            "messages" => {
                crate::screens::messages::messages_blocks(tx, &self.messages(tx.asker).await)
            }
            "games" => match futures::future::join4(
                self.game_libraries_for(tx.asker),
                self.games_and_computers_for(tx.asker, tx.lang),
                self.converters_for(tx.asker),
                self.sends_games(tx.asker, None),
            )
            .await
            {
                (Some(games), Some((play, computers)), Some(consoles), sends) => {
                    crate::screens::games::section_blocks(
                        tx, &games, &play, &computers, &consoles, sends,
                    )
                }
                _ => Vec::new(),
            },
            "study" => crate::screens::study::study_blocks(tx, &self.study(tx.asker).await),
            "files" => crate::screens::files::files_blocks(tx, &self.files(tx.asker).await),
            "updates" => self.updates_blocks(tx).await,
            "projects" => match self.projects_for(tx.asker).await {
                Some(projects) => crate::screens::projects::projects_blocks(tx, &projects),
                None => Vec::new(),
            },
            "packages" => crate::screens::packages::packages_blocks(tx, &self.packages().await),
            _ => Vec::new(),
        }
    }
}
