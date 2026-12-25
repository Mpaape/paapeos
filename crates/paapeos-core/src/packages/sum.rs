//! The sum a file must have, and hashing it while it passes.

use data_encoding::HEXLOWER;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::fmt;
use std::str::FromStr;

/// A checksum, written `sha256:` or `sha512:` and its lower-case
/// hexadecimal digits: for an image, a digest.
///
/// # Examples
///
/// ```
/// use paapeos_core::packages::Sum;
///
/// let sum: Sum = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".parse().unwrap();
/// let mut passing = sum.start();
/// passing.update(b"a");
/// passing.update(b"bc");
/// assert_eq!(passing.finish(), sum);
/// assert!("md5:900150983cd24fb0d6963f7d28e17f72".parse::<Sum>().is_err());
/// ```
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
#[schemars(with = "String")]
pub struct Sum(String);

/// The text is not a checksum this build compares.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a sha256: or sha512: checksum")]
pub struct SumError;

impl Sum {
    /// It as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Begins to hash something that should have this sum.
    #[must_use]
    pub fn start(&self) -> Summing {
        if self.0.starts_with("sha512:") {
            Summing::Sha512(Sha512::new())
        } else {
            Summing::Sha256(Sha256::new())
        }
    }
}

impl FromStr for Sum {
    type Err = SumError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (algorithm, digits) = text.split_once(':').ok_or(SumError)?;
        let length = match algorithm {
            "sha256" => 32,
            "sha512" => 64,
            _ => return Err(SumError),
        };
        match HEXLOWER.decode(digits.as_bytes()) {
            Ok(bytes) if bytes.len() == length => Ok(Sum(text.to_string())),
            _ => Err(SumError),
        }
    }
}

impl TryFrom<String> for Sum {
    type Error = SumError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Sum> for String {
    fn from(sum: Sum) -> String {
        sum.0
    }
}

impl fmt::Display for Sum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A sum being made of bytes that pass.
#[derive(Clone)]
pub enum Summing {
    /// SHA-256.
    Sha256(Sha256),
    /// SHA-512.
    Sha512(Sha512),
}

impl Summing {
    /// Takes the next bytes.
    pub fn update(&mut self, bytes: &[u8]) {
        match self {
            Summing::Sha256(hash) => hash.update(bytes),
            Summing::Sha512(hash) => hash.update(bytes),
        }
    }

    /// The sum of everything taken.
    #[must_use]
    pub fn finish(self) -> Sum {
        Sum(match self {
            Summing::Sha256(hash) => format!("sha256:{}", HEXLOWER.encode(&hash.finalize())),
            Summing::Sha512(hash) => format!("sha512:{}", HEXLOWER.encode(&hash.finalize())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sum_is_read_only_whole_and_in_lower_case() {
        for bad in [
            String::new(),
            "sha256".into(),
            format!("sha256:{}", "a".repeat(63)),
            format!("sha256:{}", "A".repeat(64)),
            format!("sha512:{}", "a".repeat(64)),
            format!("sha1:{}", "a".repeat(40)),
        ] {
            assert!(bad.parse::<Sum>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_long_sum_is_compared_too() {
        let sum: Sum = format!("sha512:{}", "0".repeat(128)).parse().unwrap();
        let mut other = sum.start();
        other.update(b"abc");
        let other = other.finish();
        assert!(other.as_str().starts_with("sha512:ddaf35a193617aba"));
        assert_ne!(other, sum);
        assert_eq!(other.as_str().parse::<Sum>().unwrap(), other);
    }
}
