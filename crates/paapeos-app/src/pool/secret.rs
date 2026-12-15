//! The secrets the pool hands out once: enrolment tokens and machine
//! credentials. Each carries 256 random bits after a prefix that secret
//! scanners can recognise; only its SHA-256 is stored (ADR 10).

use super::PoolError;
use paapeos_core::pool::SecretHash;
use sha2::{Digest, Sha256};

/// What every enrolment token starts with.
pub const ENROLMENT_PREFIX: &str = "paapeos_enrol_";

/// What every machine credential starts with. The server only looks up a
/// bearer token in the pool's store when it starts with this.
pub const CREDENTIAL_PREFIX: &str = "paapeos_machine_";

/// A new secret: `prefix` and 256 random bits as hexadecimal.
pub(crate) fn new_secret(prefix: &str) -> Result<String, PoolError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| {
        PoolError::Unavailable(format!("the system gave no randomness: {error}"))
    })?;
    let mut text = String::with_capacity(prefix.len() + 64);
    text.push_str(prefix);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    Ok(text)
}

/// The SHA-256 of a secret, without the spaces around it: what the store
/// keeps and looks up.
///
/// # Examples
///
/// ```
/// use paapeos_app::pool::hash_secret;
///
/// assert_eq!(
///     hash_secret(" test\n").to_string(),
///     "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
/// );
/// ```
#[must_use]
pub fn hash_secret(secret: &str) -> SecretHash {
    SecretHash(Sha256::digest(secret.trim().as_bytes()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_random_prefixed_and_hash_to_what_the_store_keeps() {
        let one = new_secret(ENROLMENT_PREFIX).unwrap();
        let two = new_secret(ENROLMENT_PREFIX).unwrap();
        assert_ne!(one, two);
        assert!(one.starts_with(ENROLMENT_PREFIX));
        assert_eq!(one.len(), ENROLMENT_PREFIX.len() + 64);
        assert_eq!(hash_secret(&one), hash_secret(&format!(" {one} ")));
        assert_ne!(hash_secret(&one), hash_secret(&two));
        assert!(new_secret(CREDENTIAL_PREFIX)
            .unwrap()
            .starts_with(CREDENTIAL_PREFIX));
    }
}
