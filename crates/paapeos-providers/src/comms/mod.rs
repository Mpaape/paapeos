//! The channels of the communications layer (ADR 18): SMTP e-mail, an
//! ntfy-style HTTP push, and a signed generic webhook. Each implements
//! [`Channel`]; the in-product channel (the notification centre) lives
//! with the use case, which owns the store.
//!
//! [`build`] makes one channel from its `[comms.channels.<name>]` table.
//! Credentials are only ever read from a file the table names
//! (`password_file`, `token_file`, `secret_file`), never from the table
//! itself, and are kept in a [`Secret`] that never prints.

mod guard;
mod http_channel;
mod mime;
mod smtp;

pub use guard::{refused_address, TargetRules};
pub use http_channel::{hmac_sha256, PushChannel, WebhookChannel, SIGNATURE_HEADER};
pub use mime::{encode_header_text, mail};
pub use smtp::{SmtpChannel, TlsMode};

use crate::http::HttpSettings;
use paapeos_core::comms::ChannelEntry;
use paapeos_core::ports::Channel;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::sync::Arc;

/// The adapters a channel may name, with one line on each.
pub const ADAPTERS: [(&str, &str); 4] = [
    (
        "smtp",
        "E-mail through an SMTP server, with STARTTLS or implicit TLS",
    ),
    ("push", "Push to phones through an ntfy-style HTTP server"),
    ("webhook", "A JSON POST to any URL, signed with HMAC-SHA256"),
    ("centre", "The notification centre of paapeOS itself"),
];

/// The longest secret file read, in bytes.
const SECRET_MAX: u64 = 4096;

/// A credential read from a file. Its `Debug` and `Display` never show it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Reads a secret from `path`: the whole file, without the line break
    /// at its end.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, is empty, longer than 4 KiB, not text,
    /// or holds a line break inside (a secret on two lines is a mistake).
    pub fn from_file(path: &Path) -> Result<Secret, String> {
        let shown = path.display();
        let metadata =
            std::fs::metadata(path).map_err(|error| format!("cannot read {shown}: {error}"))?;
        if metadata.len() > SECRET_MAX {
            return Err(format!("{shown} is longer than {SECRET_MAX} bytes"));
        }
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read {shown}: {error}"))?;
        let text = text.strip_suffix('\n').unwrap_or(&text);
        let text = text.strip_suffix('\r').unwrap_or(text);
        if text.is_empty() {
            return Err(format!("{shown} is empty"));
        }
        if text.chars().any(char::is_control) {
            return Err(format!("{shown} holds a line break or a control character"));
        }
        Ok(Secret(text.to_string()))
    }

    /// The secret itself, for the one place that sends it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([hidden])")
    }
}

/// Keys that would hold a credential in the configuration text; refused
/// with the name of the file key to use instead.
const INLINE_SECRETS: [(&str, &str); 5] = [
    ("password", "password_file"),
    ("token", "token_file"),
    ("secret", "secret_file"),
    ("api_key", "token_file"),
    ("key", "secret_file"),
];

/// Reads a channel's options as `T`, refusing a credential written inline.
fn options<T: DeserializeOwned>(name: &str, entry: &ChannelEntry) -> Result<T, String> {
    for (inline, file) in INLINE_SECRETS {
        if entry.options.contains_key(inline) {
            return Err(format!(
                "[comms.channels.{name}] {inline}: a credential is never written in the \
                 configuration; put it in a file and name it with {file}"
            ));
        }
    }
    toml::Value::Table(entry.options.clone())
        .try_into()
        .map_err(|error: toml::de::Error| format!("[comms.channels.{name}]: {error}"))
}

/// Builds the channel `name` from its table: `smtp`, `push` or `webhook`.
/// Secrets are read from their files now, so `paaped --check` finds a
/// missing one. The `centre` adapter is built by the use case, not here.
///
/// # Errors
///
/// A sentence naming the channel and what is wrong: an unknown adapter, an
/// unknown or missing option, a credential written inline, a secret file
/// that cannot be read, a target the rules refuse.
pub fn build(
    name: &str,
    entry: &ChannelEntry,
    http: &HttpSettings,
) -> Result<Arc<dyn Channel>, String> {
    match entry.adapter.as_str() {
        "smtp" => Ok(Arc::new(SmtpChannel::new(
            name,
            options(name, entry)?,
            http,
        )?)),
        "push" => Ok(Arc::new(PushChannel::new(
            name,
            options(name, entry)?,
            http,
        )?)),
        "webhook" => Ok(Arc::new(WebhookChannel::new(
            name,
            options(name, entry)?,
            http,
        )?)),
        other => Err(format!(
            "[comms.channels.{name}] adapter \"{}\" is not one of smtp, push, webhook or centre",
            other.escape_default()
        )),
    }
}

/// Reads the extra certificate authorities of `[http]` and a channel's own
/// `ca_file`, as rustls roots.
pub(crate) fn roots(
    http: &HttpSettings,
    extra: Option<&Path>,
) -> Result<rustls::RootCertStore, String> {
    use rustls_pki_types::pem::PemObject;
    use rustls_pki_types::CertificateDer;
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for path in http.extra_ca_files.iter().map(|p| p.as_path()).chain(extra) {
        let certificates: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(path)
            .map_err(|error| format!("cannot read CA file {}: {error}", path.display()))?
            .collect::<Result<_, _>>()
            .map_err(|error| format!("invalid CA file {}: {error}", path.display()))?;
        if certificates.is_empty() {
            return Err(format!("CA file {} holds no certificate", path.display()));
        }
        for certificate in certificates {
            roots
                .add(certificate)
                .map_err(|error| format!("invalid CA file {}: {error}", path.display()))?;
        }
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(raw: &str) -> ChannelEntry {
        toml::from_str(raw).unwrap()
    }

    #[test]
    fn secrets_come_from_files_and_never_print() {
        let dir = std::env::temp_dir().join(format!("paapeos-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pw");
        std::fs::write(&file, "s3cret\n").unwrap();
        let secret = Secret::from_file(&file).unwrap();
        assert_eq!(secret.expose(), "s3cret");
        assert!(!format!("{secret:?}").contains("s3cret"));
        std::fs::write(&file, "").unwrap();
        assert!(Secret::from_file(&file).is_err());
        std::fs::write(&file, "a\nb\n").unwrap();
        assert!(Secret::from_file(&file).is_err());
        std::fs::write(&file, "x".repeat(5000)).unwrap();
        assert!(Secret::from_file(&file).is_err());
        assert!(Secret::from_file(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_credential_in_the_configuration_is_refused() {
        let http = HttpSettings::default();
        for raw in [
            "adapter = \"smtp\"\nhost = \"mail.example.com\"\nfrom = \"a@example.com\"\npassword = \"x\"",
            "adapter = \"push\"\nurl = \"https://push.example.com\"\ntoken = \"x\"",
            "adapter = \"webhook\"\nurl = \"https://hooks.example.com/x\"\nsecret = \"x\"",
        ] {
            let error = build("c", &entry(raw), &http).err().expect(raw);
            assert!(error.contains("_file"), "{error}");
        }
        let error = build("c", &entry("adapter = \"fax\""), &http)
            .err()
            .unwrap();
        assert!(error.contains("fax"), "{error}");
    }
}
