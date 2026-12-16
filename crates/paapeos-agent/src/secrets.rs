//! The secrets a task names, resolved on the machine.
//!
//! A secret's value never travels: the task names it, and the agent reads
//! it from its secrets directory (`secrets/` in its own directory), one
//! file per secret, named by the secret. A trailing line break is dropped.
//! On Unix a secret file that others can read is refused. The resolved
//! value is kept out of the attempt's logs on a best-effort basis.

use crate::exec::Refusal;
use paapeos_core::pool::{validate_name, EnvVar, RefusalKind};
use std::path::{Path, PathBuf};

/// The directory the agent reads secrets from.
#[derive(Debug, Clone)]
pub struct Secrets {
    dir: PathBuf,
}

/// A task's environment with every secret resolved.
#[derive(Clone, Default)]
pub struct Resolved {
    /// Every variable, by name, with its value.
    pub env: Vec<(String, String)>,
    /// The values to keep out of the logs: sensitive values and secrets.
    pub hidden: Vec<String>,
}

impl std::fmt::Debug for Resolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolved")
            .field(
                "env",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("hidden", &self.hidden.len())
            .finish()
    }
}

impl Secrets {
    /// Secrets read from `dir`.
    #[must_use]
    pub fn new(dir: PathBuf) -> Secrets {
        Secrets { dir }
    }

    /// The task's environment `env`, each secret read from its file.
    ///
    /// # Errors
    ///
    /// A [`Refusal`] of kind `input_unavailable` for a secret this machine
    /// does not have (or keeps where others can read it); it names the
    /// secret, never a value.
    pub fn resolve(&self, env: &[EnvVar]) -> Result<Resolved, Refusal> {
        let mut resolved = Resolved::default();
        for var in env {
            let value = match (&var.value, &var.secret) {
                (Some(value), _) => value.clone(),
                (None, Some(secret)) => self.read(secret)?,
                (None, None) => {
                    return Err(Refusal::new(
                        RefusalKind::Unsupported,
                        format!("{} has neither a value nor a secret", var.name),
                    ))
                }
            };
            if var.sensitive || var.secret.is_some() {
                resolved.hidden.push(value.clone());
            }
            resolved.env.push((var.name.clone(), value));
        }
        Ok(resolved)
    }

    fn read(&self, name: &str) -> Result<String, Refusal> {
        let unavailable = |why: &str| {
            Refusal::new(
                RefusalKind::InputUnavailable,
                format!("secret {name:?} {why}"),
            )
        };
        if validate_name("secret", name).is_err() {
            return Err(unavailable("is not a valid secret name"));
        }
        let path = self.dir.join(name);
        if !private(&path) {
            return Err(unavailable(
                "is in a file other users can read; make it private (chmod 600)",
            ));
        }
        let mut value =
            std::fs::read_to_string(&path).map_err(|_| unavailable("is not on this machine"))?;
        if value.ends_with('\n') {
            value.pop();
            if value.ends_with('\r') {
                value.pop();
            }
        }
        Ok(value)
    }
}

/// Whether only its owner may read `path` (always true off Unix, and for a
/// file that does not exist, which fails when read).
fn private(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).map_or(true, |meta| meta.permissions().mode() & 0o077 == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TempDir;

    #[test]
    fn secrets_are_read_on_the_machine_and_hidden() {
        let dir = TempDir::new("secrets");
        let file = dir.0.join("deploy-key");
        std::fs::write(&file, "s3cr3t-value\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let secrets = Secrets::new(dir.0.clone());
        let resolved = secrets
            .resolve(&[
                EnvVar::plain("MODE", "fast"),
                EnvVar::sensitive("TOKEN", "hunter22"),
                EnvVar::secret("KEY", "deploy-key"),
            ])
            .unwrap();
        assert_eq!(
            resolved.env,
            vec![
                ("MODE".to_string(), "fast".to_string()),
                ("TOKEN".to_string(), "hunter22".to_string()),
                ("KEY".to_string(), "s3cr3t-value".to_string()),
            ]
        );
        assert_eq!(resolved.hidden, ["hunter22", "s3cr3t-value"]);
        assert!(!format!("{resolved:?}").contains("s3cr3t"));

        let missing = secrets
            .resolve(&[EnvVar::secret("KEY", "other-key")])
            .unwrap_err();
        assert_eq!(missing.kind, RefusalKind::InputUnavailable);
        assert!(missing.reason.contains("other-key"));
        let sneaky = secrets
            .resolve(&[EnvVar::secret("KEY", "../state.toml")])
            .unwrap_err();
        assert_eq!(sneaky.kind, RefusalKind::InputUnavailable);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            let open = secrets
                .resolve(&[EnvVar::secret("KEY", "deploy-key")])
                .unwrap_err();
            assert!(open.reason.contains("other users"));
            assert!(!open.reason.contains("s3cr3t"));
        }
    }
}
