//! A path inside a source of files, checked when it is made (ADR 36).
//!
//! No layer of paapeOS builds a path by joining text: a [`RelPath`] is made
//! from text with [`RelPath::parse`], or grown by one checked name with
//! [`RelPath::join`], and an adapter receives nothing else.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The most components a path has.
pub const DEPTH_MAX: usize = 32;
/// The longest path, in bytes.
pub const PATH_MAX: usize = 4096;
/// The longest name of one component, in bytes.
pub const NAME_MAX: usize = 255;

/// The names Windows keeps for devices: a file may not be called so, with
/// or without an extension, in any case.
const RESERVED: [&str; 30] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
    "CONIN$",
    "CONOUT$",
];

/// Why a path or a name was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// It starts with `/`, or a component names a drive (`C:`, `c:x`):
    /// refused anywhere, so that a name a listing yields is a name a path
    /// may hold, and the other way round.
    Absolute,
    /// A component is `..`.
    Parent,
    /// A component is `.` or empty (`a//b`, a trailing `/`).
    Empty,
    /// It holds a NUL byte, a backslash or a control character other than
    /// a line break or a tab.
    Forbidden,
    /// A component is a name Windows keeps for a device (`CON`, `nul.txt`).
    Reserved,
    /// A component, or the whole, is too long, or it is too deep.
    TooLong,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PathError::Absolute => "the path is absolute",
            PathError::Parent => "the path climbs out with ..",
            PathError::Empty => "the path has an empty component",
            PathError::Forbidden => "the path has a forbidden character",
            PathError::Reserved => "the path has a name reserved by Windows",
            PathError::TooLong => "the path is too long or too deep",
        })
    }
}

impl std::error::Error for PathError {}

/// Checks one component: a name inside a folder.
///
/// # Errors
///
/// The [`PathError`] that says what is wrong.
pub fn check_name(name: &str) -> Result<(), PathError> {
    if name.is_empty() || name == "." {
        return Err(PathError::Empty);
    }
    if name == ".." {
        return Err(PathError::Parent);
    }
    if name.len() > NAME_MAX {
        return Err(PathError::TooLong);
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(PathError::Absolute);
    }
    if name
        .chars()
        .any(|c| c == '/' || c == '\\' || (c.is_control() && c != '\n' && c != '\t'))
    {
        return Err(PathError::Forbidden);
    }
    // `CON`, `con.txt`, `Com1.tar.gz`, `NUL ` and `nul.` are all the device
    // on Windows: compare what comes before the first dot, trimmed.
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    if RESERVED
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return Err(PathError::Reserved);
    }
    Ok(())
}

/// A path relative to the root of a source of files: components separated
/// by `/`, each a checked name. The empty path is the root itself.
///
/// # Examples
///
/// ```
/// use paapeos_core::files::{PathError, RelPath};
///
/// let path = RelPath::parse("Photos/2026/beach.jpg").unwrap();
/// assert_eq!(path.as_str(), "Photos/2026/beach.jpg");
/// assert_eq!(path.name(), Some("beach.jpg"));
/// assert_eq!(path.parent().unwrap().as_str(), "Photos/2026");
///
/// assert_eq!(RelPath::parse("../etc/passwd"), Err(PathError::Parent));
/// assert_eq!(RelPath::parse("/etc"), Err(PathError::Absolute));
/// assert_eq!(RelPath::parse("a\\b"), Err(PathError::Forbidden));
/// assert_eq!(RelPath::parse("docs/CON.txt"), Err(PathError::Reserved));
/// assert!(RelPath::parse("").unwrap().is_root());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(String);

impl RelPath {
    /// The root of the source.
    #[must_use]
    pub fn root() -> RelPath {
        RelPath(String::new())
    }

    /// A path from `text`, or why it is refused.
    ///
    /// # Errors
    ///
    /// A [`PathError`]: absolute, `..`, an empty component, a forbidden
    /// character, a reserved name, or too long.
    pub fn parse(text: &str) -> Result<RelPath, PathError> {
        if text.is_empty() {
            return Ok(RelPath::root());
        }
        if text.len() > PATH_MAX {
            return Err(PathError::TooLong);
        }
        let bytes = text.as_bytes();
        if bytes[0] == b'/'
            || (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic())
        {
            return Err(PathError::Absolute);
        }
        let mut depth = 0;
        for name in text.split('/') {
            check_name(name)?;
            depth += 1;
            if depth > DEPTH_MAX {
                return Err(PathError::TooLong);
            }
        }
        Ok(RelPath(text.to_string()))
    }

    /// This path with one more name at its end.
    ///
    /// # Errors
    ///
    /// A [`PathError`] when `name` is not one valid component, or the path
    /// would be too long or too deep.
    pub fn join(&self, name: &str) -> Result<RelPath, PathError> {
        check_name(name)?;
        if self.depth() + 1 > DEPTH_MAX || self.0.len() + 1 + name.len() > PATH_MAX {
            return Err(PathError::TooLong);
        }
        Ok(RelPath(if self.0.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.0)
        }))
    }

    /// The path as text, `/` between names; empty for the root.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether it is the root.
    #[must_use]
    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// Its names, from the root down.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|name| !name.is_empty())
    }

    /// How many names it has; 0 for the root.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.components().count()
    }

    /// Its last name; `None` for the root.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.components().last()
    }

    /// The folder it is in; `None` for the root.
    #[must_use]
    pub fn parent(&self) -> Option<RelPath> {
        if self.is_root() {
            return None;
        }
        Some(RelPath(match self.0.rfind('/') {
            Some(at) => self.0[..at].to_string(),
            None => String::new(),
        }))
    }
}

impl std::fmt::Display for RelPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for RelPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for RelPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<RelPath, D::Error> {
        let text = String::deserialize(deserializer)?;
        RelPath::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl schemars::JsonSchema for RelPath {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "RelPath".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "maxLength": PATH_MAX,
            "description": "A path relative to a source's root, `/` between names; empty for the root (ADR 36)"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_paths_are_refused() {
        for (text, why) in [
            ("..", PathError::Parent),
            ("a/../b", PathError::Parent),
            ("a/..", PathError::Parent),
            ("/a", PathError::Absolute),
            ("C:/Windows", PathError::Absolute),
            ("c:x", PathError::Absolute),
            ("a//b", PathError::Empty),
            ("a/", PathError::Empty),
            ("./a", PathError::Empty),
            ("a\0b", PathError::Forbidden),
            ("a\\..\\b", PathError::Forbidden),
            ("a\rb", PathError::Forbidden),
            ("a\u{7f}", PathError::Forbidden),
            ("CON", PathError::Reserved),
            ("x/nul.txt", PathError::Reserved),
            ("Com1.tar.gz", PathError::Reserved),
            ("lpt9", PathError::Reserved),
            ("AUX ", PathError::Reserved),
        ] {
            assert_eq!(RelPath::parse(text), Err(why), "{text:?}");
        }
        assert_eq!(
            RelPath::parse(&"a".repeat(NAME_MAX + 1)),
            Err(PathError::TooLong)
        );
        let deep = vec!["a"; DEPTH_MAX + 1].join("/");
        assert_eq!(RelPath::parse(&deep), Err(PathError::TooLong));
        assert_eq!(RelPath::parse(&"a/".repeat(3000)), Err(PathError::TooLong));
    }

    #[test]
    fn join_and_parse_follow_one_rule() {
        // A name a listing yields at the root is refused by both, or by none.
        let root = RelPath::root();
        for name in ["C: backup.txt", "d:x", "Z:"] {
            assert_eq!(root.join(name), Err(PathError::Absolute), "{name}");
            assert_eq!(RelPath::parse(name), Err(PathError::Absolute), "{name}");
            assert_eq!(
                RelPath::parse(&format!("docs/{name}")),
                Err(PathError::Absolute),
                "{name}"
            );
        }
        for name in ["notes.txt", "1:2.txt", "ab:c", ":x"] {
            assert_eq!(
                root.join(name).is_ok(),
                RelPath::parse(name).is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn every_name_windows_keeps_is_refused() {
        for name in [
            "COM\u{b9}",
            "com\u{b2}.txt",
            "LPT\u{b3}",
            "CONIN$",
            "conout$.log",
        ] {
            assert_eq!(RelPath::parse(name), Err(PathError::Reserved), "{name}");
        }
    }

    #[test]
    fn unusual_but_harmless_names_are_kept() {
        for text in [
            "line\nbreak.txt",
            "tab\there",
            "\"quoted\" 'name'.pdf",
            "ação/日本語/émoji 🎉.png",
            "...dots",
            ".hidden",
            "console.log",
            "CONFIG",
            "a b ",
        ] {
            let path = RelPath::parse(text).unwrap();
            assert_eq!(path.as_str(), text);
        }
    }

    #[test]
    fn joins_parents_and_names() {
        let root = RelPath::root();
        assert!(root.is_root());
        assert_eq!(root.name(), None);
        assert_eq!(root.parent(), None);
        let a = root.join("a").unwrap();
        let ab = a.join("b c").unwrap();
        assert_eq!(ab.as_str(), "a/b c");
        assert_eq!(ab.depth(), 2);
        assert_eq!(ab.parent(), Some(a.clone()));
        assert_eq!(a.parent(), Some(root.clone()));
        assert_eq!(a.join(".."), Err(PathError::Parent));
        assert_eq!(a.join("x/y"), Err(PathError::Forbidden));
        assert_eq!(a.join(""), Err(PathError::Empty));
    }

    #[test]
    fn reads_and_writes_as_text_and_checks_what_it_reads() {
        let path: RelPath = serde_json::from_str("\"a/b\"").unwrap();
        assert_eq!(serde_json::to_string(&path).unwrap(), "\"a/b\"");
        assert!(serde_json::from_str::<RelPath>("\"../x\"").is_err());
    }
}
