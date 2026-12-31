//! The caller's own files and the ones shared with them
//! (`/api/v1/files...`, ADR 36), and what comes with changing them (ADR 93):
//! the changes themselves are actions
//! ([`call_action`](Client::call_action)). A refusal comes back as
//! [`ClientError`] with the status and the server's sentence.

use crate::apps::encode;
use crate::{decode, describe, Client, ClientError};
use paapeos_core::files::{FileSearch, FilesView, Folder, Item, Recents, Trash, Upload, Uploads};
use paapeos_core::presentation::ui::Screen;
use std::time::Duration;

/// How long sending one part may take.
const PART_TIME: Duration = Duration::from_secs(600);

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
        self.download(&route, out).await
    }

    /// `GET /api/v1/files/archive?source=&path=...`: one zip of the chosen
    /// files and folders, written to `out` as it arrives, never held whole.
    /// Returns how many bytes were written.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Config`] when `out` cannot be
    /// written.
    pub async fn files_archive(
        &self,
        places: &[(String, String)],
        out: &mut (dyn std::io::Write + Send),
    ) -> Result<u64, ClientError> {
        let mut query = String::new();
        for (index, (source, path)) in places.iter().enumerate() {
            if index > 0 {
                query.push('&');
            }
            query.push_str("source=");
            query.push_str(&encode(source));
            query.push_str("&path=");
            query.push_str(&encode(path));
        }
        let route = format!("api/v1/files/archive?{query}");
        self.download(&route, out).await
    }

    /// `GET /api/v1/files/recent?limit=`: what the caller last did with
    /// their files, the newest first.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_recent(&self, limit: usize) -> Result<Recents, ClientError> {
        self.get(&format!("api/v1/files/recent?limit={limit}"))
            .await
    }

    /// `GET /api/v1/files/{source}/trash?offset=`: one page of the trash of
    /// a source, the newest first.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_trash(&self, source: &str, offset: usize) -> Result<Trash, ClientError> {
        self.get(&format!(
            "api/v1/files/{}/trash?offset={offset}",
            encode(source)
        ))
        .await
    }

    /// `GET /api/v1/files/{source}/uploads`: the caller's uploads to a
    /// source that did not end.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_uploads(&self, source: &str) -> Result<Uploads, ClientError> {
        self.get(&format!("api/v1/files/{}/uploads", encode(source)))
            .await
    }

    /// `GET /api/v1/files/{source}/uploads/{upload}`: how far one got.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_upload(&self, source: &str, upload: &str) -> Result<Upload, ClientError> {
        self.get(&format!(
            "api/v1/files/{}/uploads/{}",
            encode(source),
            encode(upload)
        ))
        .await
    }

    /// `PUT /api/v1/files/{source}/uploads/{upload}?offset=`: the next part
    /// of an upload. After an error, [`files_upload`](Client::files_upload)
    /// says how far it got.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn files_upload_part(
        &self,
        source: &str,
        upload: &str,
        offset: u64,
        part: Vec<u8>,
    ) -> Result<Upload, ClientError> {
        let path = format!(
            "api/v1/files/{}/uploads/{}?offset={offset}",
            encode(source),
            encode(upload)
        );
        let response = self
            .http
            .put(self.url(&path)?)
            .timeout(PART_TIME)
            .body(part)
            .send()
            .await
            .map_err(|error| describe(&error, &path))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| describe(&error, &path))?;
        if !status.is_success() {
            return Err(ClientError::from_status(status.as_u16(), &path, &text));
        }
        decode(&path, &text)
    }

    /// `GET /api/v1/files/{source}/thumb?path=&size=`: a small picture, with
    /// its media type.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; `415` for a file that is not a picture.
    pub async fn files_thumb(
        &self,
        source: &str,
        path: &str,
        size: u32,
    ) -> Result<(String, Vec<u8>), ClientError> {
        self.bytes(&format!(
            "api/v1/files/{}/thumb?path={}&size={size}",
            encode(source),
            encode(path)
        ))
        .await
    }

    /// `GET /api/v1/files/{source}/content` with `Range: bytes=`: `length`
    /// bytes of a file from `offset`, or all after it, written to `out` as
    /// they arrive. Returns how many were written: fewer when the file ends
    /// before.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; `416` when the file ends before `offset`.
    pub async fn files_download_range(
        &self,
        source: &str,
        path: &str,
        offset: u64,
        length: Option<u64>,
        out: &mut (dyn std::io::Write + Send),
    ) -> Result<u64, ClientError> {
        let route = format!(
            "api/v1/files/{}/content?path={}&download=1",
            encode(source),
            encode(path)
        );
        let last = length
            .map(|length| offset.saturating_add(length).saturating_sub(1).to_string())
            .unwrap_or_default();
        let mut download = self
            .start_range(&route, Some(&format!("bytes={offset}-{last}")))
            .await?;
        while let Some(piece) = download.piece().await? {
            out.write_all(&piece)
                .map_err(|error| ClientError::Config(format!("cannot write the file: {error}")))?;
        }
        Ok(download.read)
    }
}
