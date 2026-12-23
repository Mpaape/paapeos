//! What the one-line installers stand on (ADR 43): the release whose
//! checksums were verified against its signature, and the port that finds
//! it. The scripts, the lines and the transport live outside the core.

use serde::{Deserialize, Serialize};

/// `[pool.install]`: where the install scripts the server serves take the
/// agent from.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::InstallSettings;
///
/// let default: InstallSettings = toml::from_str("").unwrap();
/// assert!(default.enabled && default.releases.is_none());
/// let mirror: InstallSettings =
///     toml::from_str("releases = \"https://mirror.example.org/paapeos\"\n").unwrap();
/// assert!(mirror.validate().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InstallSettings {
    /// Whether `/install` and `/install.ps1` answer and the enrolment page
    /// shows the lines. On by default, with the pool.
    pub enabled: bool,
    /// Where the release files are, one directory per version
    /// (`<releases>/v<version>/SHA256SUMS`): a mirror for machines without
    /// internet access. Unset: the project's own releases.
    pub releases: Option<String>,
    /// The repository whose release workflow must have signed the release,
    /// as `owner/name`. Unset: the project's own.
    pub repository: Option<String>,
    /// The version of the agent the scripts install. Unset: this server's
    /// own version.
    pub version: Option<String>,
}

impl Default for InstallSettings {
    fn default() -> Self {
        InstallSettings {
            enabled: true,
            releases: None,
            repository: None,
            version: None,
        }
    }
}

impl InstallSettings {
    /// Checks the addresses and names.
    ///
    /// # Errors
    ///
    /// A sentence naming the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(releases) = &self.releases {
            let rest = releases
                .strip_prefix("https://")
                .or_else(|| releases.strip_prefix("http://"))
                .unwrap_or_default();
            // The address is written into the public scripts: a user name
            // and password in it would be served to anyone. Checked first,
            // and never echoed.
            if rest.contains('@') {
                return Err(
                    "pool.install.releases must not carry a user name or password (user:password@): it is written into the public install scripts".into(),
                );
            }
            if rest.is_empty()
                || rest.contains(['?', '#', ' ', '\'', '"', '`', '$', '\\'])
                || rest.chars().any(char::is_control)
            {
                return Err(format!(
                    "pool.install.releases must be an http:// or https:// address, such as https://mirror.example.org/paapeos (got {releases:?})"
                ));
            }
        }
        if let Some(repository) = &self.repository {
            let ok = repository.split_once('/').is_some_and(|(owner, name)| {
                [owner, name].iter().all(|part| {
                    !part.is_empty()
                        && part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                })
            });
            if !ok {
                return Err(format!(
                    "pool.install.repository must be owner/name (got {repository:?})"
                ));
            }
        }
        if let Some(version) = &self.version {
            if !valid_version(version) {
                return Err(format!(
                    "pool.install.version must be a version such as 1.2.3 (got {version:?})"
                ));
            }
        }
        Ok(())
    }
}

/// Whether `text` is a release version: digits and dots, with an optional
/// `-` suffix of letters, digits and dots.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::valid_version;
///
/// assert!(valid_version("0.12.0") && valid_version("1.0.0-rc.1"));
/// assert!(!valid_version("v1.0") && !valid_version("1.0;rm"));
/// ```
#[must_use]
pub fn valid_version(text: &str) -> bool {
    let (numbers, suffix) = text.split_once('-').unwrap_or((text, ""));
    let numbers_ok = !numbers.is_empty()
        && numbers
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    let suffix_ok = suffix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.');
    numbers_ok && suffix_ok && text.len() <= 64
}

/// One line of a `SHA256SUMS`: a file and its SHA-256, in lower-case hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSum {
    /// The file's name, as the release publishes it.
    pub name: String,
    /// Its SHA-256, 64 lower-case hexadecimal digits.
    pub sha256: String,
}

/// Reads a `SHA256SUMS` file: `<hex>  <name>` per line (a `*` before the
/// name, for binary mode, is allowed).
///
/// # Errors
///
/// A sentence naming the first line that is not a checksum and a plain
/// file name.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::parse_sums;
///
/// let sums = parse_sums(&format!("{}  paapeos-agent.zip\n", "a".repeat(64))).unwrap();
/// assert_eq!(sums[0].name, "paapeos-agent.zip");
/// assert!(parse_sums("nonsense\n").is_err());
/// ```
pub fn parse_sums(text: &str) -> Result<Vec<FileSum>, String> {
    let mut sums = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = || format!("SHA256SUMS line {} is not `<sha256>  <file>`", number + 1);
        let (hex, name) = line.split_once(' ').ok_or_else(bad)?;
        let name = name.trim_start_matches(' ').trim_start_matches('*');
        let hex_ok = hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit());
        let name_ok = !name.is_empty()
            && name
                .chars()
                // `~`: a pre-release's Debian and RPM packages
                // (`paapeos_1.0.0~rc.1_amd64.deb`). Every name reaches a
                // script only between single quotes.
                .all(|c| c.is_ascii_alphanumeric() || "-_.+~".contains(c))
            && !name.starts_with('.');
        if !hex_ok || !name_ok {
            return Err(bad());
        }
        // A file listed again with the same sum is the same line (the
        // workflow's globs overlapped up to 0.12.0); with another sum it is
        // refused instead of one of the two winning.
        if let Some(earlier) = sums.iter().find(|sum: &&FileSum| sum.name == name) {
            if !earlier.sha256.eq_ignore_ascii_case(hex) {
                return Err(format!(
                    "SHA256SUMS line {} lists {name} again with another sum",
                    number + 1
                ));
            }
            continue;
        }
        sums.push(FileSum {
            name: name.to_string(),
            sha256: hex.to_ascii_lowercase(),
        });
    }
    if sums.is_empty() {
        return Err("SHA256SUMS lists no file".to_string());
    }
    Ok(sums)
}

/// A release whose `SHA256SUMS` was checked against its signature: what an
/// install script may download and the checksum each file must have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedRelease {
    /// The version, such as `0.12.0`.
    pub version: String,
    /// Where its files are: `<source>/v<version>/<file>`.
    pub source: String,
    /// Who signed it, as the signature's certificate names them.
    pub signer: String,
    /// Every file `SHA256SUMS` lists.
    pub sums: Vec<FileSum>,
}

/// Why a release could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseError {
    /// Its files could not be read from where they are.
    #[error("the release files could not be read: {0}")]
    Unreachable(String),
    /// They were read, and the signature or the checksums do not hold.
    #[error("the release is not signed as it must be: {0}")]
    NotTrusted(String),
}

/// Finds a release and verifies its checksums' signature.
#[crate::async_trait]
pub trait Releases: Send + Sync {
    /// The release `version`, once its `SHA256SUMS` is proven signed.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when it cannot be read or is not trusted.
    async fn checked(&self, version: &str) -> Result<CheckedRelease, ReleaseError>;

    /// The release of one program alone that `tag` names, such as
    /// `android-v1.2.3`, once its `SHA256SUMS` is proven signed for that
    /// very tag (ADR 59). It proves what it lists, and no file of a release
    /// of everything.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when it cannot be read or is not trusted, and always
    /// where such releases are not read.
    async fn checked_program(&self, tag: &str) -> Result<CheckedRelease, ReleaseError> {
        Err(ReleaseError::NotTrusted(format!(
            "the release {tag} is of one program alone, which is not read here"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_refuse_what_a_script_could_not_hold() {
        let with = |raw: &str| toml::from_str::<InstallSettings>(raw).unwrap().validate();
        assert!(with("releases = \"https://mirror.example.org/x\"").is_ok());
        assert!(with("releases = \"http://192.0.2.10/files\"").is_ok());
        assert!(with("releases = \"ftp://mirror.example.org\"").is_err());
        assert!(with("releases = \"https://a.example.org/'; rm -rf /\"").is_err());
        let secret = with("releases = \"https://user:secret@mirror.example.org/x\"").unwrap_err();
        assert!(secret.contains("user name or password") && !secret.contains("secret@"));
        assert!(with("releases = \"https://mirror.example.org/a\\u0007b\"").is_err());
        assert!(with("releases = \"https://mirror.example.org/a\\nb\"").is_err());
        assert!(with("repository = \"owner/name\"").is_ok());
        assert!(with("repository = \"owner\"").is_err());
        assert!(with("repository = \"owner/na me\"").is_err());
        assert!(with("version = \"0.12.0\"").is_ok());
        assert!(with("version = \"0.12.0$(x)\"").is_err());
        assert!(toml::from_str::<InstallSettings>("other = 1").is_err());
    }

    #[test]
    fn sums_are_read_strictly() {
        let a = "a".repeat(64);
        let sums = parse_sums(&format!(
            "{a}  one.tar.gz\n{}  *two.zip\n\n",
            "B".repeat(64)
        ))
        .unwrap();
        assert_eq!(sums.len(), 2);
        assert_eq!(sums[1].name, "two.zip");
        assert_eq!(sums[1].sha256, "b".repeat(64));
        assert!(parse_sums(&format!("{a}  ../etc/passwd\n")).is_err());
        assert!(parse_sums(&format!("{a}  name with space\n")).is_err());
        assert!(parse_sums(&format!("{}  one\n", "a".repeat(63))).is_err());
        assert!(parse_sums("").is_err());
        assert!(
            parse_sums(&format!("{a}  one.zip\n{}  one.zip\n", "b".repeat(64)))
                .unwrap_err()
                .contains("another sum")
        );
        let twice = parse_sums(&format!("{a}  one.zip\n{}  one.zip\n", "A".repeat(64))).unwrap();
        assert_eq!(twice.len(), 1);
    }

    #[test]
    fn a_pre_release_is_read() {
        let lines: String = [
            "paapeos-agent-1.0.0-rc.1-x86_64-unknown-linux-musl.tar.gz",
            "paapeos-agent-1.0.0-rc.1-x86_64-pc-windows-msvc.zip",
            "paapeos-agent_1.0.0~rc.1_amd64.deb",
            "paapeos-agent-1.0.0~rc.1-1.x86_64.rpm",
            "paapeos-agent-1.0.0-rc.1-x86_64.msi",
        ]
        .iter()
        .map(|name| format!("{}  {name}\n", "c".repeat(64)))
        .collect();
        let sums = parse_sums(&lines).unwrap();
        assert_eq!(sums.len(), 5);
        assert_eq!(sums[3].name, "paapeos-agent-1.0.0~rc.1-1.x86_64.rpm");
        assert!(valid_version("1.0.0-rc.1"));
    }
}
