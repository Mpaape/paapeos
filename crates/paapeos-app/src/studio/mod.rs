//! The Studio's use cases (ADR 29): photos, images, videos and game
//! projects. Each part decides who may see or do what; the web layer, the
//! command line and MCP only pass on who is asking.

pub mod photos;

use crate::screens::Texts;
use crate::Service;
use paapeos_core::model::Principal;
use paapeos_core::presentation::ui::{Block, Screen};

impl Service {
    /// The blocks the Studio shows, for `reader` (the caller as a person,
    /// for the parts that are theirs alone): what it holds first, then each
    /// part. A declared section whose id is
    /// [`SECTION`](paapeos_core::studio::SECTION) shows them before its apps.
    pub async fn studio_blocks(&self, tx: &Texts<'_>, reader: Option<&Principal>) -> Vec<Block> {
        let photos = self.photos(reader).await;
        crate::screens::studio::studio_blocks(tx, &crate::screens::studio::StudioView { photos })
    }

    /// The Studio as a screen (`GET /api/v1/studio/ui`).
    pub async fn studio_screen(&self, tx: &Texts<'_>, reader: Option<&Principal>) -> Screen {
        crate::screens::studio::screen(tx.t("studio.title"), self.studio_blocks(tx, reader).await)
    }
}
