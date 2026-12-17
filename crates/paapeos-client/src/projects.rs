//! The projects (`/api/v1/projects...`, ADR 37).

use crate::{Client, ClientError};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::projects::{ProjectEntry, ProjectsView};

impl Client {
    /// `GET /api/v1/projects`: every project.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn projects(&self) -> Result<ProjectsView, ClientError> {
        self.get("api/v1/projects").await
    }

    /// `GET /api/v1/projects/ui`: the projects as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn projects_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/projects/ui").await
    }

    /// `GET /api/v1/projects/{service}/{owner}/{name}`: one project, by
    /// its id (`service/owner/name`).
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; not found when `project` is not such an id.
    pub async fn project(&self, project: &str) -> Result<ProjectEntry, ClientError> {
        let id = project
            .parse::<paapeos_core::projects::ProjectRef>()
            .map(|project| project.to_string())
            // Not an id: an address no route has, so the server says so.
            .unwrap_or_else(|_| "-".to_string());
        self.get(&format!("api/v1/projects/{id}")).await
    }
}
