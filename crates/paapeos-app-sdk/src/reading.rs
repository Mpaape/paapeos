//! A reading block: running text with a reading over each word and,
//! optionally, a place a word opens.

use paapeos_core::presentation::ui::{Block, ReadingSentence};

/// Running text to read, in `language` (a BCP 47 tag), with a heading and
/// sentences in order. Each sentence has pieces with its text, an optional
/// reading (pinyin, kana or phonetics) and an optional place to open when the
/// word is touched, and may have a sense shown below it. No space is added
/// between pieces: put them in the texts.
///
/// A widget that lists `reading` in its `blocks` may send it; paapeOS keeps
/// at most 60 sentences of 60 pieces, cuts a piece's text and reading to 200
/// bytes and a sense to 500, and keeps a target only when it is a screen of
/// the app itself.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::reading;
/// use paapeos_app_sdk::ui::{Block, ReadingPiece, ReadingSentence};
///
/// let block = reading(
///     "Lesson",
///     "ja",
///     [ReadingSentence {
///         pieces: vec![ReadingPiece {
///             text: "こんにちは".into(),
///             reading: Some("konnichiwa".into()),
///             target: None,
///         }],
///         sense: Some("Hello.".into()),
///     }],
/// );
/// assert!(matches!(block, Block::Reading { language, .. } if language == "ja"));
/// ```
#[must_use]
pub fn reading(
    title: impl Into<String>,
    language: impl Into<String>,
    sentences: impl IntoIterator<Item = ReadingSentence>,
) -> Block {
    Block::Reading {
        title: title.into(),
        language: language.into(),
        sentences: sentences.into_iter().collect(),
    }
}
