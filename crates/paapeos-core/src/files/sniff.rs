//! What a file is, read from its first bytes, and how it may be served
//! (ADR 36). A file's content is data nobody vouched for: its type comes
//! from its bytes, the name's extension only confirms it, and only a short
//! list of types is ever shown in a browser. Everything else, and always
//! HTML, SVG and XML, is a download.

use crate::presentation::ui::FileKind;
use serde::{Deserialize, Serialize};

/// How many first bytes [`sniff`] reads.
pub const SNIFF_LEN: usize = 512;

/// What kind of thing a file is, for its icon and how it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MediaKind {
    /// A folder.
    Folder,
    /// A picture.
    Image,
    /// A video.
    Video,
    /// Sound.
    Audio,
    /// A PDF document.
    Pdf,
    /// Plain text.
    Text,
    /// Anything else: only downloaded.
    Other,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl MediaKind {
    /// The kind as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            MediaKind::Folder => "folder",
            MediaKind::Image => "image",
            MediaKind::Video => "video",
            MediaKind::Audio => "audio",
            MediaKind::Pdf => "pdf",
            MediaKind::Text => "text",
            MediaKind::Other => "other",
            MediaKind::Unknown => "unknown",
        }
    }

    /// What the name's extension says the file is, before its bytes are
    /// read: for an icon in a listing, never to decide how it is served.
    ///
    /// ```
    /// use paapeos_core::files::MediaKind;
    ///
    /// assert_eq!(MediaKind::guess("Beach.JPG"), MediaKind::Image);
    /// assert_eq!(MediaKind::guess("page.html"), MediaKind::Other);
    /// ```
    #[must_use]
    pub fn guess(name: &str) -> MediaKind {
        INLINE
            .iter()
            .find(|inline| inline.extensions.contains(&extension(name).as_str()))
            .map_or(MediaKind::Other, |inline| inline.kind)
    }
}

/// One type a browser may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inline {
    /// The media type it is served as.
    pub content_type: &'static str,
    /// Its kind.
    pub kind: MediaKind,
    /// The extensions a name of this type may have, lowercase.
    pub extensions: &'static [&'static str],
}

/// The types a browser may show; anything else is downloaded.
pub const INLINE: [Inline; 12] = [
    Inline {
        content_type: "image/jpeg",
        kind: MediaKind::Image,
        extensions: &["jpg", "jpeg", "jpe", "jfif"],
    },
    Inline {
        content_type: "image/png",
        kind: MediaKind::Image,
        extensions: &["png"],
    },
    Inline {
        content_type: "image/gif",
        kind: MediaKind::Image,
        extensions: &["gif"],
    },
    Inline {
        content_type: "image/webp",
        kind: MediaKind::Image,
        extensions: &["webp"],
    },
    Inline {
        content_type: "video/mp4",
        kind: MediaKind::Video,
        extensions: &["mp4", "m4v", "mov"],
    },
    Inline {
        content_type: "video/webm",
        kind: MediaKind::Video,
        extensions: &["webm", "mkv"],
    },
    Inline {
        content_type: "audio/mpeg",
        kind: MediaKind::Audio,
        extensions: &["mp3"],
    },
    Inline {
        content_type: "audio/ogg",
        kind: MediaKind::Audio,
        extensions: &["ogg", "oga", "opus"],
    },
    Inline {
        content_type: "audio/flac",
        kind: MediaKind::Audio,
        extensions: &["flac"],
    },
    Inline {
        content_type: "audio/wav",
        kind: MediaKind::Audio,
        extensions: &["wav"],
    },
    Inline {
        content_type: "application/pdf",
        kind: MediaKind::Pdf,
        extensions: &["pdf"],
    },
    Inline {
        content_type: "text/plain; charset=utf-8",
        kind: MediaKind::Text,
        extensions: &[
            "txt", "md", "markdown", "log", "csv", "tsv", "json", "toml", "yaml", "yml", "ini",
            "conf", "cfg", "srt", "vtt", "rs", "py", "sh", "c", "h", "go", "java", "kt", "ts",
            "sql", "tex",
        ],
    },
];

/// The media type of a download.
pub const DOWNLOAD_TYPE: &str = "application/octet-stream";

/// How a file is served: its type, its kind, and whether a browser may show
/// it or must save it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Served {
    /// The media type it is served as.
    pub content_type: &'static str,
    /// Its kind.
    pub kind: MediaKind,
    /// Whether a browser may show it; a download otherwise.
    pub inline: bool,
}

impl Served {
    /// A download of something of `kind`.
    #[must_use]
    pub fn download(kind: MediaKind) -> Served {
        Served {
            content_type: DOWNLOAD_TYPE,
            kind,
            inline: false,
        }
    }
}

/// The name's extension, lowercase; empty when it has none.
fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// What the first bytes are, by their signature; `None` when they match no
/// type of [`INLINE`] but text.
fn signature(head: &[u8]) -> Option<&'static str> {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    if at(0, b"\xFF\xD8\xFF") {
        Some("image/jpeg")
    } else if at(0, b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        Some("image/gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("image/webp")
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        Some("audio/wav")
    } else if at(4, b"ftyp") {
        // ISO media: MP4, M4V, QuickTime. HEIC and AVIF are ISO media too,
        // and are not in the list.
        let brand = head.get(8..12).unwrap_or_default();
        let image = [b"heic", b"heix", b"mif1", b"avif", b"avis", b"msf1"];
        (!image.iter().any(|b| brand == *b)).then_some("video/mp4")
    } else if at(0, b"\x1A\x45\xDF\xA3") {
        Some("video/webm")
    } else if at(0, b"ID3") || (head.len() >= 2 && head[0] == 0xFF && head[1] & 0xE0 == 0xE0) {
        Some("audio/mpeg")
    } else if at(0, b"OggS") {
        Some("audio/ogg")
    } else if at(0, b"fLaC") {
        Some("audio/flac")
    } else if at(0, b"%PDF-") {
        Some("application/pdf")
    } else {
        None
    }
}

/// Whether `head` reads as text: UTF-8 (a character cut at the end is
/// allowed), no NUL byte, and nothing that a browser would take for markup
/// at its start.
fn is_text(head: &[u8], whole: bool) -> bool {
    if head.contains(&0) {
        return false;
    }
    let valid = match std::str::from_utf8(head) {
        Ok(_) => true,
        // Cut in the middle of a character at the end of what was read.
        Err(error) => !whole && error.error_len().is_none(),
    };
    valid && !is_markup(head)
}

/// What a file sent to an app is, by its first bytes alone, and the media
/// type of that: a JPEG, PNG or WebP picture, a PDF, or text. `None` for
/// anything else, an archive, a program and a page of markup among them, and
/// for nothing at all (ADR 87). Text may be in any encoding that has no NUL
/// byte, so its media type names none; the caller looks for a NUL in the rest.
///
/// # Examples
///
/// ```
/// use paapeos_core::files::sent_kind;
/// use paapeos_core::presentation::ui::FileKind;
///
/// let png = b"\x89PNG\r\n\x1a\n....";
/// assert_eq!(sent_kind(png), Some((FileKind::Image, "image/png")));
/// assert_eq!(sent_kind(b"date;amount\n"), Some((FileKind::Text, "text/plain")));
/// assert_eq!(sent_kind(b"<!doctype html>"), None);
/// assert_eq!(sent_kind(b"PK\x03\x04"), None);
/// ```
#[must_use]
pub fn sent_kind(head: &[u8]) -> Option<(FileKind, &'static str)> {
    /// The first bytes of an archive or a program.
    const REFUSED: [&[u8]; 5] = [
        b"PK",
        b"MZ",
        b"\x7fELF",
        b"\x1f\x8b",
        b"7z\xBC\xAF\x27\x1C",
    ];
    let head = &head[..head.len().min(SNIFF_LEN)];
    match signature(head) {
        Some("application/pdf") => return Some((FileKind::Pdf, "application/pdf")),
        Some(kind @ ("image/jpeg" | "image/png" | "image/webp")) => {
            return Some((FileKind::Image, kind));
        }
        Some(_) => return None,
        None => {}
    }
    let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let refused = text.is_empty()
        || head.contains(&0)
        || REFUSED.iter().any(|mark| head.starts_with(mark))
        || is_markup(text);
    (!refused).then_some((FileKind::Text, "text/plain"))
}

/// Whether a browser would take `head` for markup: its first character that
/// is no space opens a tag.
fn is_markup(head: &[u8]) -> bool {
    head.iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'<')
}

/// How a file named `name` whose first bytes are `head` is served.
/// `whole` says whether `head` is the whole file. The type comes from the
/// bytes; the extension must agree with it, or the file is a download.
///
/// # Examples
///
/// ```
/// use paapeos_core::files::{sniff, MediaKind, DOWNLOAD_TYPE};
///
/// let png = b"\x89PNG\r\n\x1a\n....";
/// let served = sniff("cat.png", png, true);
/// assert!(served.inline);
/// assert_eq!(served.content_type, "image/png");
///
/// // A page that calls itself a picture is a download.
/// let lie = sniff("cat.png", b"<html><script>alert(1)</script>", true);
/// assert!(!lie.inline);
/// assert_eq!(lie.content_type, DOWNLOAD_TYPE);
///
/// // HTML and SVG are always downloads.
/// assert!(!sniff("page.html", b"<!doctype html>", true).inline);
/// assert!(!sniff("logo.svg", b"<svg xmlns='http://www.w3.org/2000/svg'/>", true).inline);
/// assert_eq!(sniff("notes.txt", "café\n".as_bytes(), true).kind, MediaKind::Text);
/// ```
#[must_use]
pub fn sniff(name: &str, head: &[u8], whole: bool) -> Served {
    let head = &head[..head.len().min(SNIFF_LEN)];
    let ext = extension(name);
    let named = INLINE
        .iter()
        .find(|inline| inline.extensions.contains(&ext.as_str()));
    let by_bytes = signature(head).and_then(|content_type| {
        INLINE
            .iter()
            .find(|inline| inline.content_type == content_type)
    });
    match (by_bytes, named) {
        // The bytes and the name agree on the kind (a `.mov` that is MP4,
        // a `.mkv` that is WebM): served as the bytes say.
        (Some(bytes), Some(name)) if bytes.kind == name.kind => Served {
            content_type: bytes.content_type,
            kind: bytes.kind,
            inline: true,
        },
        // Bytes of a known type under another name: the name lies.
        (Some(bytes), _) => Served::download(bytes.kind),
        // Text only when the name says text and the bytes read as text.
        (None, Some(name)) if name.kind == MediaKind::Text && is_text(head, whole) => Served {
            content_type: name.content_type,
            kind: MediaKind::Text,
            inline: true,
        },
        (None, Some(name)) if name.kind == MediaKind::Text => Served::download(MediaKind::Other),
        (None, Some(name)) => Served::download(name.kind),
        (None, None) => Served::download(MediaKind::Other),
    }
}

/// The value of a `Content-Disposition` header for `name`: `inline` or
/// `attachment`, an ASCII fallback with every other character, quote,
/// backslash and control character replaced by `_`, and the name itself in
/// UTF-8, percent-encoded (RFC 6266, RFC 8187).
///
/// ```
/// use paapeos_core::files::content_disposition;
///
/// assert_eq!(
///     content_disposition("a \"b\"\nc.pdf", false),
///     "attachment; filename=\"a _b__c.pdf\"; filename*=UTF-8''a%20%22b%22%0Ac.pdf"
/// );
/// assert_eq!(
///     content_disposition("ação.txt", true),
///     "inline; filename=\"a__o.txt\"; filename*=UTF-8''a%C3%A7%C3%A3o.txt"
/// );
/// ```
#[must_use]
pub fn content_disposition(name: &str, inline: bool) -> String {
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::with_capacity(name.len() * 3);
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!(
        "{}; filename=\"{fallback}\"; filename*=UTF-8''{encoded}",
        if inline { "inline" } else { "attachment" }
    )
}

/// A name as a screen may draw it: every control character (a line break,
/// a tab) written as a visible escape, so a name cannot break a line of a
/// table or of a terminal.
///
/// ```
/// use paapeos_core::files::display_name;
///
/// assert_eq!(display_name("a\nb\tc"), "a\\nb\\tc");
/// assert_eq!(display_name("ação"), "ação");
/// ```
#[must_use]
pub fn display_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_inline_type_is_recognised_by_its_bytes() {
        let cases: [(&str, &[u8], &str); 11] = [
            ("a.jpg", b"\xFF\xD8\xFF\xE0", "image/jpeg"),
            ("a.png", b"\x89PNG\r\n\x1a\nxxxx", "image/png"),
            ("a.gif", b"GIF89a", "image/gif"),
            ("a.webp", b"RIFF\0\0\0\0WEBPVP8 ", "image/webp"),
            ("a.mp4", b"\0\0\0\x18ftypmp42", "video/mp4"),
            ("a.webm", b"\x1A\x45\xDF\xA3", "video/webm"),
            ("a.mp3", b"ID3\x04", "audio/mpeg"),
            ("a.ogg", b"OggS\0", "audio/ogg"),
            ("a.flac", b"fLaC", "audio/flac"),
            ("a.wav", b"RIFF\0\0\0\0WAVEfmt ", "audio/wav"),
            ("a.pdf", b"%PDF-1.7\n", "application/pdf"),
        ];
        for (name, head, content_type) in cases {
            let served = sniff(name, head, true);
            assert!(served.inline, "{name}");
            assert_eq!(served.content_type, content_type, "{name}");
        }
    }

    #[test]
    fn markup_and_unknown_bytes_are_always_downloads() {
        for (name, head) in [
            ("a.html", &b"<html>"[..]),
            ("a.htm", b"<script>"),
            ("a.svg", b"<svg/>"),
            ("a.xml", b"<?xml version='1.0'?>"),
            ("a.txt", b"  <html><script>alert(1)</script>"),
            ("a.txt", b"binary\0data"),
            ("a.txt", b"\xC3\x28 invalid utf8"),
            ("a.exe", b"MZ\x90\0"),
            ("a", b"hello"),
            ("a.jpg", b"not a jpeg"),
            ("a.pdf", b"\x89PNG\r\n\x1a\n"),
            ("a.heic", b"\0\0\0\x18ftypheic"),
            ("a.mp4", b"\0\0\0\x18ftypavif"),
        ] {
            let served = sniff(name, head, true);
            assert!(!served.inline, "{name} {head:?}");
            assert_eq!(served.content_type, DOWNLOAD_TYPE);
        }
    }

    #[test]
    fn text_cut_mid_character_is_still_text_unless_whole() {
        let head = "olá".as_bytes();
        let cut = &head[..head.len() - 1];
        assert!(sniff("a.txt", cut, false).inline);
        assert!(!sniff("a.txt", cut, true).inline);
    }

    #[test]
    fn guesses_and_slugs() {
        assert_eq!(MediaKind::guess("x.flac"), MediaKind::Audio);
        assert_eq!(MediaKind::guess(".pdf"), MediaKind::Other);
        assert_eq!(MediaKind::guess("noext"), MediaKind::Other);
        assert_eq!(MediaKind::Folder.slug(), "folder");
    }

    #[test]
    fn what_is_sent_to_an_app_is_told_by_its_bytes() {
        for (head, kind) in [
            (&b"\xFF\xD8\xFF\xE0..JFIF"[..], Some(FileKind::Image)),
            (b"\x89PNG\r\n\x1a\n", Some(FileKind::Image)),
            (b"RIFF\x00\x00\x00\x00WEBPVP8 ", Some(FileKind::Image)),
            (b"%PDF-1.7\n", Some(FileKind::Pdf)),
            (b"https://example.org/\n", Some(FileKind::Text)),
            // Text of another age, not UTF-8.
            (b"descri\xE7\xE3o;valor\r\n", Some(FileKind::Text)),
            (b"\xEF\xBB\xBFa;b", Some(FileKind::Text)),
            (b"", None),
            (b"\xEF\xBB\xBF", None),
            (b"GIF89a", None),
            (b"\x00\x00\x00\x18ftypheic", None),
            (b"  \n<html>", None),
            (b"\xEF\xBB\xBF<svg xmlns=''/>", None),
            (b"PK\x03\x04", None),
            (b"MZ\x90", None),
            (b"\x7fELF\x02", None),
            (b"\x1f\x8b\x08", None),
            (b"7z\xBC\xAF\x27\x1C", None),
            (b"a\x00b", None),
        ] {
            assert_eq!(sent_kind(head).map(|(kind, _)| kind), kind, "{head:?}");
        }
    }
}
