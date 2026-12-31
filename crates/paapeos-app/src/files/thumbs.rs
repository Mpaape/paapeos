//! Small pictures of the pictures in a source (ADR 93), made here and kept
//! in memory up to a size. A picture is data nobody vouched for: what is
//! read, what it may become and how many are made at once are all bounded.

use super::write::Finished;
use super::{failed, path_of, timed};
use crate::Service;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use paapeos_core::files::{Entry, FilesRefusal, FilesRefusalKind, CHUNK_MAX};
use paapeos_core::people::Asker;
use quick_cache::sync::Cache;
use quick_cache::Weighter;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// The longest side of a small picture, in pixels: the smallest of these
/// that is not below what was asked for.
const SIDES: [u32; 3] = [160, 320, 640];
/// The largest picture read to make a small one, in bytes.
const READ_MAX: u64 = 32 * 1024 * 1024;
/// The most memory a picture may take once opened, in bytes.
const OPEN_MAX: u64 = 192 * 1024 * 1024;
/// How many are made at the same time.
const MADE_AT_ONCE: usize = 2;
/// How long a request waits for its turn to have one made.
const TURN: Duration = Duration::from_secs(60);
/// The most bytes of small pictures kept.
const KEPT_BYTES: u64 = 64 * 1024 * 1024;
/// How many are kept, about.
const KEPT: usize = 4096;
/// The quality of a small JPEG, of 100.
const QUALITY: u8 = 80;

/// A small picture.
#[derive(Debug, Clone)]
pub struct Thumb {
    /// Its bytes.
    pub bytes: Arc<[u8]>,
    /// Its media type.
    pub content_type: &'static str,
    /// What changes when the picture it is made from does.
    pub version: String,
}

/// The source, the path, when it changed, its size and the side.
type Key = (String, String, Option<String>, Option<u64>, u32);

#[derive(Clone)]
struct Bytes;

impl Weighter<Key, Thumb> for Bytes {
    fn weight(&self, key: &Key, thumb: &Thumb) -> u64 {
        (thumb.bytes.len() + key.0.len() + key.1.len()) as u64
    }
}

/// The small pictures made lately, and the places to make them.
pub(super) struct Thumbs {
    kept: Cache<Key, Thumb, Bytes>,
    making: Semaphore,
}

impl Default for Thumbs {
    fn default() -> Thumbs {
        Thumbs {
            kept: Cache::with_weighter(KEPT, KEPT_BYTES, Bytes),
            making: Semaphore::new(MADE_AT_ONCE),
        }
    }
}

impl std::fmt::Debug for Thumbs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Thumbs")
            .field("kept", &self.kept.len())
            .finish_non_exhaustive()
    }
}

fn no_picture(why: &str) -> FilesRefusal {
    FilesRefusal::new(FilesRefusalKind::NoPicture, why)
}

/// The formats a small picture is made from.
fn opened(head: &[u8]) -> bool {
    matches!(
        image::guess_format(head),
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP)
    )
}

/// `bytes` as a small picture of at most `side` pixels, turned the way the
/// camera says. A picture with clear parts stays a PNG.
fn smaller(bytes: Vec<u8>, side: u32) -> image::ImageResult<(Vec<u8>, &'static str)> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(OPEN_MAX);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let turned = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    if picture.width() > side || picture.height() > side {
        picture = picture.thumbnail(side, side);
    }
    picture.apply_orientation(turned);
    let mut small = Vec::new();
    if picture.color().has_alpha() {
        picture.write_to(&mut Cursor::new(&mut small), ImageFormat::Png)?;
        return Ok((small, "image/png"));
    }
    picture
        .to_rgb8()
        .write_with_encoder(JpegEncoder::new_with_quality(&mut small, QUALITY))?;
    Ok((small, "image/jpeg"))
}

impl Service {
    /// A small picture of the picture at `path` of the caller's source, its
    /// longest side about `side` pixels. Whoever reads the source reads it.
    ///
    /// # Errors
    ///
    /// `NoPicture` for a file that is not a JPEG, PNG, GIF or WebP picture,
    /// or is too large to be opened here; `TooMany` when too many are being
    /// made; as [`Service::file_item`] otherwise.
    pub async fn file_thumb(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
        side: Option<u32>,
    ) -> Finished<Thumb> {
        let source = self.file_source(asker, service)?;
        let path = path_of(path)?;
        let entry = timed(self.limit, source.library.item(&path))
            .await
            .map_err(|error| failed(&error))?;
        if entry.is_folder() {
            return Err(no_picture("a folder has no small picture"));
        }
        if entry.size.is_none_or(|size| size == 0 || size > READ_MAX) {
            return Err(no_picture("the file is too large for a small picture"));
        }
        let asked = side.unwrap_or(SIDES[1]);
        let side = SIDES
            .into_iter()
            .find(|side| *side >= asked)
            .unwrap_or(SIDES[SIDES.len() - 1]);
        let key = (
            source.service.clone(),
            path.as_str().to_string(),
            entry.modified.clone(),
            entry.size,
            side,
        );
        let thumbs = &self.files_part.thumbs;
        // Two who ask for the same one wait for one to be made.
        let guard = match thumbs.kept.get_value_or_guard_async(&key).await {
            Ok(thumb) => return Ok(thumb),
            Err(guard) => guard,
        };
        let _turn = tokio::time::timeout(TURN, thumbs.making.acquire())
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| {
                FilesRefusal::new(
                    FilesRefusalKind::TooMany,
                    "too many small pictures are being made; try again in a moment",
                )
            })?;
        let bytes = self.picture_bytes(&source.library, &entry).await?;
        let made = tokio::task::spawn_blocking(move || smaller(bytes, side))
            .await
            .ok()
            .and_then(Result::ok);
        let (bytes, content_type) =
            made.ok_or_else(|| no_picture("the picture cannot be opened"))?;
        let thumb = Thumb {
            bytes: bytes.into(),
            content_type,
            version: format!(
                "{}-{}-{side}",
                entry
                    .modified
                    .as_deref()
                    .and_then(paapeos_core::model::time::unix)
                    .unwrap_or(0),
                entry.size.unwrap_or(0)
            ),
        };
        let _ = guard.insert(thumb.clone());
        Ok(thumb)
    }

    /// The bytes of the picture `entry`, whose first ones say it is one.
    async fn picture_bytes(
        &self,
        library: &Arc<dyn paapeos_core::files::FileLibrary>,
        entry: &Entry,
    ) -> Finished<Vec<u8>> {
        let mut bytes: Vec<u8> = Vec::new();
        loop {
            let chunk = timed(
                self.limit,
                library.read(&entry.path, bytes.len() as u64, CHUNK_MAX),
            )
            .await
            .map_err(|error| failed(&error))?;
            if bytes.is_empty() && !opened(&chunk.bytes) {
                return Err(no_picture("no small picture is made of this kind of file"));
            }
            let ended = chunk.bytes.is_empty();
            bytes.extend(chunk.bytes);
            if bytes.len() as u64 > READ_MAX {
                return Err(no_picture("the file is too large for a small picture"));
            }
            if ended || bytes.len() as u64 >= chunk.size {
                return Ok(bytes);
            }
        }
    }
}
