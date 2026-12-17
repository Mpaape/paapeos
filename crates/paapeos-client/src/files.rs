//! The caller's own files and the ones shared with them
//! (`/api/v1/files...`, ADR 36), read only. A refusal comes back as
//! [`ClientError`] with the status and the server's sentence.

use crate::apps::encode;
use crate::{describe, Client, ClientError};
use paapeos_core::files::{FileSearch, FilesView, Folder, Item};
use paapeos_core::presentation::ui::Screen;
use std::time::Duration;

/// How long a download may take before the client gives up.
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(24 * 3600);

impl Client {
    /// `GET /api/v1/files`: the caller's roots.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files(&self) -> Result<FilesView, ClientError> {
        self.get("api/v1/files").await
    }

    /// `GET /api/v1/files/ui`: the caller's roots as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/files/ui").await
    }

    /// `GET /api/v1/files/{source}?path=&offset=`: one page of a folder.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; `404` for a folder that is not the caller's.
    pub async fn files_folder(
        &self,
        source: &str,
        path: &str,
        offset: usize,
    ) -> Result<Folder, ClientError> {
        self.get(&format!(
            "api/v1/files/{}?path={}&offset={offset}",
            encode(source),
            encode(path)
        ))
        .await
    }

    /// `GET /api/v1/files/{source}?path=&offset=&view=ui`: one page of a
    /// folder as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_folder_screen(
        &self,
        source: &str,
        path: &str,
        offset: usize,
    ) -> Result<Screen, ClientError> {
        self.get(&format!(
            "api/v1/files/{}?path={}&offset={offset}&view=ui",
            encode(source),
            encode(path)
        ))
        .await
    }

    /// `GET /api/v1/files/search?q=&view=ui`: what a search found, as a
    /// screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_search_screen(&self, query: &str) -> Result<Screen, ClientError> {
        self.get(&format!("api/v1/files/search?q={}&view=ui", encode(query)))
            .await
    }

    /// `GET /api/v1/files/{source}/item?path=`: one entry, and how a file
    /// is served.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_item(&self, source: &str, path: &str) -> Result<Item, ClientError> {
        self.get(&format!(
            "api/v1/files/{}/item?path={}",
            encode(source),
            encode(path)
        ))
        .await
    }

    /// `GET /api/v1/files/search?q=`: what the caller's roots hold by that
    /// name.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_search(&self, query: &str) -> Result<FileSearch, ClientError> {
        self.get(&format!("api/v1/files/search?q={}", encode(query)))
            .await
    }

    /// `GET /api/v1/files/{source}/content?path=&download=1`: the file,
    /// written to `out` a piece at a time as it arrives, never held whole.
    /// Returns how many bytes were written; a download the server cut is
    /// an error, never a shorter file read as complete.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Config`] when `out` cannot be
    /// written.
    pub async fn files_download(
        &self,
        source: &str,
        path: &str,
        out: &mut (dyn std::io::Write + Send),
    ) -> Result<u64, ClientError> {
        let route = format!(
            "api/v1/files/{}/content?path={}&download=1",
            encode(source),
            encode(path)
        );
        let mut response = self
            .http
            .get(self.url(&route)?)
            .timeout(DOWNLOAD_LIMIT)
            .send()
            .await
            .map_err(|error| describe(&error, &route))?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(ClientError::from_status(status.as_u16(), &route, &text));
        }
        let expected = response.content_length();
        let mut written = 0u64;
        while let Some(piece) = response
            .chunk()
            .await
            .map_err(|error| describe(&error, &route))?
        {
            out.write_all(&piece)
                .map_err(|error| ClientError::Config(format!("cannot write the file: {error}")))?;
            written += piece.len() as u64;
        }
        if expected.is_some_and(|expected| expected != written) {
            return Err(ClientError::Status {
                status: status.as_u16(),
                message: "the download was cut before its end".into(),
            });
        }
        Ok(written)
    }
}
