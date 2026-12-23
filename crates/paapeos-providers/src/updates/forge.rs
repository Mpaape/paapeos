//! Change requests in a Forgejo or Gitea server: a branch with the file's
//! exact old image reference replaced, and a pull request to the branch the
//! operator named. Nothing else in the repository is touched.

use crate::http::{self, base, secret};
use base64::Engine;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::{ChangeProposer, ProposedChange};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::PathBuf;

/// The largest file changed.
const FILE_MAX: usize = 1024 * 1024;

/// The proposer of one Forgejo or Gitea server.
pub struct ForgejoProposer {
    client: Client,
    url: String,
    token_file: Option<PathBuf>,
}

impl ForgejoProposer {
    /// The proposer at `url`, with the token in `token_file`.
    #[must_use]
    pub fn new(client: Client, url: &str, token_file: Option<PathBuf>) -> ForgejoProposer {
        ForgejoProposer {
            client,
            url: base(url),
            token_file,
        }
    }

    async fn authorised(
        &self,
        request: reqwest::RequestBuilder,
    ) -> ProviderResult<reqwest::RequestBuilder> {
        Ok(match &self.token_file {
            Some(path) => request.header(
                "authorization",
                format!("token {}", secret(path, "forge token").await?),
            ),
            None => request,
        })
    }
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(|part| url::form_urlencoded::byte_serialize(part.as_bytes()).collect::<String>())
        .collect::<Vec<_>>()
        .join("/")
}

/// The file with every `old` replaced by `new`, or why not.
///
/// ```
/// use paapeos_providers::updates::forge::replaced;
///
/// let file = "image: registry.example.org/lab/site:1.0.0\n";
/// assert_eq!(
///     replaced(file, "registry.example.org/lab/site:1.0.0", "registry.example.org/lab/site:1.0.1@sha256:00").unwrap(),
///     "image: registry.example.org/lab/site:1.0.1@sha256:00\n",
/// );
/// assert!(replaced(file, "other:1", "other:2").is_err());
/// // A version that is the start of another is not it.
/// let two = "a: registry.example.org/x:1.25\nb: registry.example.org/x:1.2\n";
/// assert_eq!(
///     replaced(two, "registry.example.org/x:1.2", "registry.example.org/x:1.3").unwrap(),
///     "a: registry.example.org/x:1.25\nb: registry.example.org/x:1.3\n",
/// );
/// assert!(replaced("image: registry.example.org/x:1.25\n", "registry.example.org/x:1.2", "y").is_err());
/// ```
///
/// # Errors
///
/// When the file does not hold `old`.
pub fn replaced(file: &str, old: &str, new: &str) -> ProviderResult<String> {
    // The declared reference may be written without its registry when it
    // is the default one; the exact text is what the cluster runs.
    let short = old
        .strip_prefix("docker.io/library/")
        .or_else(|| old.strip_prefix("docker.io/"));
    for text in std::iter::once(old).chain(short) {
        if let Some(changed) = replace_whole(file, text, new) {
            return Ok(changed);
        }
    }
    Err(ProviderError::NotFound(format!(
        "the file does not hold {old}: change it by hand, or correct [[updates.managed]]"
    )))
}

/// Whether `c` may be part of an image reference: what decides that a
/// match is the whole reference, not the start of a longer one.
fn reference_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '@')
}

/// Where `file` holds `old` whole (`x:1.2` is not in `x:1.25`, nor in
/// `my-x:1.2`).
pub(super) fn occurrences(file: &str, old: &str) -> Vec<usize> {
    if old.is_empty() {
        return Vec::new();
    }
    file.match_indices(old)
        .map(|(at, _)| at)
        .filter(|at| {
            let before = file[..*at].chars().next_back();
            let after = file[at + old.len()..].chars().next();
            !before.is_some_and(reference_char) && !after.is_some_and(reference_char)
        })
        .collect()
}

/// `file` with every whole occurrence of `old` replaced by `new`; `None`
/// when there is none.
fn replace_whole(file: &str, old: &str, new: &str) -> Option<String> {
    let places = occurrences(file, old);
    if places.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(file.len());
    let mut from = 0;
    for at in places {
        out.push_str(&file[from..at]);
        out.push_str(new);
        from = at + old.len();
    }
    out.push_str(&file[from..]);
    Some(out)
}

#[paapeos_core::async_trait]
impl ChangeProposer for ForgejoProposer {
    async fn propose(&self, change: &ProposedChange) -> ProviderResult<String> {
        let repo = format!("{}/api/v1/repos/{}", self.url, change.repository);
        let contents = format!("{repo}/contents/{}", encode_path(&change.path));
        let file = http::json(
            self.authorised(self.client.get(&contents).query(&[("ref", &change.base)]))
                .await?,
            "forge",
        )
        .await?;
        let sha = file
            .get("sha")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::Invalid("forge: the file has no sha".into()))?;
        let encoded: String = file
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| ProviderError::Invalid(format!("forge: the file: {e}")))?;
        if bytes.len() > FILE_MAX {
            return Err(ProviderError::Invalid(
                "forge: the file is too large".into(),
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| ProviderError::Invalid("forge: the file is not text".into()))?;
        let new = replaced(&text, &change.old, &change.new)?;
        http::json(
            self.authorised(self.client.put(&contents).json(&json!({
                "content": base64::engine::general_purpose::STANDARD.encode(new),
                "sha": sha,
                "branch": change.base,
                "new_branch": change.branch,
                "message": change.title,
            })))
            .await?,
            "forge",
        )
        .await?;
        let pull = http::json(
            self.authorised(self.client.post(format!("{repo}/pulls")).json(&json!({
                "head": change.branch,
                "base": change.base,
                "title": change.title,
                "body": change.body,
            })))
            .await?,
            "forge",
        )
        .await?;
        Ok(pull
            .get("html_url")
            .and_then(Value::as_str)
            .map_or_else(|| format!("{repo}/pulls"), str::to_string))
    }
}
