//! The Studio (`/api/v1/studio/...`, ADR 29). Answers are the contract
//! types of [`paapeos_core::studio`].

use crate::apps::encode;
use crate::{Client, ClientError};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::studio::images::{GenerateRequest, Generated, ImageJob, ImagesView};
use paapeos_core::studio::photos::{PhotoSearch, PhotosView};
use reqwest::Method;

impl Client {
    /// `GET /api/v1/studio/ui`: the Studio as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/studio/ui").await
    }

    /// `GET /api/v1/studio/photos`: the caller's own photo libraries.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_photos(&self) -> Result<PhotosView, ClientError> {
        self.get("api/v1/studio/photos").await
    }

    /// `GET /api/v1/studio/photos/ui`: the caller's own photos as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_photos_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/studio/photos/ui").await
    }

    /// `GET /api/v1/studio/photos/search?q=`: what the caller's own
    /// libraries find.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; HTTP 422 for an empty or too long search.
    pub async fn studio_photo_search(&self, query: &str) -> Result<PhotoSearch, ClientError> {
        self.get(&format!("api/v1/studio/photos/search?q={}", encode(query)))
            .await
    }

    /// The same search as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_photo_search_screen(&self, query: &str) -> Result<Screen, ClientError> {
        self.get(&format!(
            "api/v1/studio/photos/search?q={}&view=ui",
            encode(query)
        ))
        .await
    }

    /// `GET /api/v1/studio/photos/{service}/{id}/thumbnail`: a small image
    /// of one of the caller's own items, with its media type.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] when it is not the
    /// caller's.
    pub async fn studio_photo_thumbnail(
        &self,
        service: &str,
        id: &str,
    ) -> Result<(String, Vec<u8>), ClientError> {
        self.bytes(&format!(
            "api/v1/studio/photos/{}/{}/thumbnail",
            encode(service),
            encode(id)
        ))
        .await
    }

    /// `GET /api/v1/studio/images`: the workflows, the generators and
    /// their jobs.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_images(&self) -> Result<ImagesView, ClientError> {
        self.get("api/v1/studio/images").await
    }

    /// `GET /api/v1/studio/images/ui`: the same as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_images_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/studio/images/ui").await
    }

    /// `POST /api/v1/studio/images`: runs a workflow. Needs an operator's
    /// token; audited.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; the server's refusal in its message.
    pub async fn studio_generate(
        &self,
        request: &GenerateRequest,
    ) -> Result<Generated, ClientError> {
        self.send_json(Method::POST, "api/v1/studio/images", Some(request))
            .await
    }

    /// `GET /api/v1/studio/images/{service}/{job}`: one job.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_image_job(
        &self,
        service: &str,
        job: &str,
    ) -> Result<ImageJob, ClientError> {
        self.get(&format!(
            "api/v1/studio/images/{}/{}",
            encode(service),
            encode(job)
        ))
        .await
    }

    /// `GET /api/v1/studio/images/{service}/{job}/{index}`: one image a job
    /// made, with its media type.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_image(
        &self,
        service: &str,
        job: &str,
        index: u32,
    ) -> Result<(String, Vec<u8>), ClientError> {
        self.bytes(&format!(
            "api/v1/studio/images/{}/{}/{index}",
            encode(service),
            encode(job)
        ))
        .await
    }
}
