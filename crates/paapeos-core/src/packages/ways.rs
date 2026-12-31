//! How a device uses a repository: the exact lines, as data.
//!
//! An adapter writes them, since only it knows the addresses its product
//! serves. The names of systems and programs are the adapter's too.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a person puts their user name in a line.
pub const USER_HERE: &str = "<user>";
/// Where a person puts their token or password in a line. A real one is
/// never in a line.
pub const TOKEN_HERE: &str = "<token>";

/// How one system or program uses a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Way {
    /// The system or program, as it is called.
    pub system: String,
    /// What to do, in order.
    pub steps: Vec<Step>,
}

/// One step on a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    /// What it is for: the front end has the words.
    pub kind: StepKind,
    /// The text to copy: a command, or what a file holds.
    pub text: String,
    /// The path of the file, when the text is what it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// What a step on a device is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepKind {
    /// To trust the certificate the repository is served with, or the key
    /// its packages are signed with.
    Trust,
    /// To sign in.
    SignIn,
    /// To add the repository to the ones the system looks at.
    AddSource,
    /// To read again what the sources have.
    Refresh,
    /// To get something from it.
    Get,
    /// To send something to it.
    Send,
    /// A step this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Step {
    /// A command.
    #[must_use]
    pub fn run(kind: StepKind, text: impl Into<String>) -> Step {
        Step {
            kind,
            text: text.into(),
            file: None,
        }
    }

    /// A file at `path` that holds `text`.
    #[must_use]
    pub fn write(kind: StepKind, path: impl Into<String>, text: impl Into<String>) -> Step {
        Step {
            kind,
            text: text.into(),
            file: Some(path.into()),
        }
    }

    /// Whether something must be filled in before it is run.
    #[must_use]
    pub fn to_fill(&self) -> bool {
        self.text.contains(USER_HERE) || self.text.contains(TOKEN_HERE)
    }
}

/// Whether `text` may stand in a line that somebody runs, without quotes, in
/// any shell: letters, digits and `. _ - + : / @ = ~` alone, not starting
/// with `-` or `~`. An address, a path or a group from the settings or from
/// a product is checked with it before it is in a line; a name and a version
/// of a [`PackageRef`](super::PackageRef) were checked when it was made.
///
/// # Examples
///
/// ```
/// use paapeos_core::packages::plain;
///
/// assert!(plain("https://packages.example.org/api/packages/lab/debian"));
/// assert!(plain("rocky/el9"));
/// assert!(!plain("stable; reboot"));
/// assert!(!plain("$(id)"));
/// assert!(!plain("--force"));
/// assert!(!plain(""));
/// ```
#[must_use]
pub fn plain(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['-', '~'])
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-+:/@=~".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_says_when_something_is_filled_in() {
        let sign_in = Step::run(
            StepKind::SignIn,
            format!("login registry.example.org --username {USER_HERE}"),
        );
        assert!(sign_in.to_fill());
        let get = Step::run(StepKind::Get, "pull registry.example.org/lab/site:1");
        assert!(!get.to_fill());
        let source = Step::write(StepKind::AddSource, "/etc/lab.list", "line\n");
        assert_eq!(source.file.as_deref(), Some("/etc/lab.list"));
        let json = serde_json::to_string(&get).unwrap();
        assert!(!json.contains("file"));
    }

    #[test]
    fn nothing_that_a_shell_reads_is_plain() {
        for c in " \t\n;&|<>()$`\\\"'*?[]{}#!%^,".chars() {
            assert!(!plain(&format!("a{c}b")), "{c:?}");
        }
    }
}
