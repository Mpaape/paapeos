//! Packages and images (`/api/v1/packages...`, ADR 91). Reads only.

use crate::{Client, ClientError};
use paapeos_core::packages::{Packages, RepositoryContents};
use paapeos_core::presentation::ui::Screen;

impl Client {
    /// `GET /api/v1/packages`: every repository, as it was last read.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn packages(&self) -> Result<Packages, ClientError> {
        self.get("api/v1/packages").await
    }

    /// `GET /api/v1/packages/ui`: the same as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn packages_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/packages/ui").await
    }

    /// `GET /api/v1/packages/repositories/{repository}`: one repository and
    /// what it holds.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; not found when there is no such repository.
    pub async fn package_repository(
        &self,
        repository: &str,
    ) -> Result<RepositoryContents, ClientError> {
        let id = crate::apps::encode(repository);
        self.get(&format!("api/v1/packages/repositories/{id}"))
            .await
    }
}
