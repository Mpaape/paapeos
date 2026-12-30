//! The secrets of the applications that sign people in with paapeOS
//! (`[openid_provider]`, ADR 85), read from their files at start.

use paapeos_app::openid::good_secret;
use paapeos_core::openid::OpenIdProvider;
use std::collections::BTreeMap;

/// The secret of each application of `apps`. A file that is missing, or holds
/// no secret that can be used, stops `--check` and the start, not somebody's
/// first sign-in.
///
/// # Errors
///
/// A sentence naming the key; never the secret.
pub fn secrets(apps: &OpenIdProvider) -> Result<BTreeMap<String, String>, String> {
    let read = |(id, client): (&String, &paapeos_core::openid::Client)| {
        let file = client.secret_file.display();
        let secret = std::fs::read_to_string(&client.secret_file).map_err(|error| {
            format!("openid_provider.clients.{id}.secret_file: {file}: {error}")
        })?;
        let secret = secret.trim().to_string();
        good_secret(id, &secret)?;
        Ok((id.clone(), secret))
    };
    apps.clients.iter().map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_that_is_missing_or_short_is_named_and_never_shown() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("models");
        let apps: OpenIdProvider = toml::from_str(&format!(
            "[clients.models]\nsecret_file = {:?}\nredirect_uris = [\"https://models.home.example.org/cb\"]\nlink = \"models\"\n",
            file.display().to_string()
        ))
        .unwrap();
        let missing = secrets(&apps).unwrap_err();
        assert!(missing.contains("clients.models.secret_file"), "{missing}");
        std::fs::write(&file, "too-short\n").unwrap();
        let short = secrets(&apps).unwrap_err();
        assert!(short.contains("clients.models.secret_file"), "{short}");
        assert!(!short.contains("too-short"), "{short}");
        std::fs::write(&file, "0123456789abcdef0123456789abcdef\n").unwrap();
        assert_eq!(secrets(&apps).unwrap()["models"].len(), 32);
    }
}
