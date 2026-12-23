//! What people type for the pool: processor shares, sizes, durations,
//! labels, environment variables and inputs. Each parser returns a sentence
//! for people when the text is not what it expects, so `clap` can show it.

use paapeos_core::pool::{Digest, Input};

/// Processor time in thousandths of a processor: `2` is 2000, `0.5` is 500,
/// `1500m` is 1500.
///
/// # Errors
///
/// A sentence when the text is not a positive number of processors.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::cpu_millis;
///
/// assert_eq!(cpu_millis("2"), Ok(2000));
/// assert_eq!(cpu_millis("0.25"), Ok(250));
/// assert_eq!(cpu_millis("1500m"), Ok(1500));
/// assert!(cpu_millis("0").is_err());
/// ```
pub fn cpu_millis(text: &str) -> Result<u64, String> {
    let wrong = || format!("{text:?}: expected processors, such as 2, 0.5 or 1500m");
    let trimmed = text.trim();
    let millis = if let Some(millis) = trimmed.strip_suffix('m') {
        millis.parse::<u64>().map_err(|_| wrong())?
    } else {
        scaled(trimmed, 1000).ok_or_else(wrong)?
    };
    if millis == 0 {
        return Err(wrong());
    }
    Ok(millis)
}

/// A size in bytes. Multiples are binary, as the screens show them: `4G`,
/// `4GB` and `4GiB` are all 4 × 1024³ bytes. A plain number is bytes.
///
/// # Errors
///
/// A sentence when the text is not a size.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::bytes;
///
/// assert_eq!(bytes("512M"), Ok(512 << 20));
/// assert_eq!(bytes("1.5GiB"), Ok(3 << 29));
/// assert_eq!(bytes("4096"), Ok(4096));
/// assert!(bytes("lots").is_err());
/// ```
pub fn bytes(text: &str) -> Result<u64, String> {
    let wrong = || format!("{text:?}: expected a size, such as 512M, 4G or 1.5GiB");
    let trimmed = text.trim();
    let split = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    let (number, unit) = trimmed.split_at(split);
    let unit = unit.trim().to_ascii_lowercase();
    let unit = unit
        .strip_suffix("ib")
        .or_else(|| unit.strip_suffix('b'))
        .unwrap_or(&unit);
    let shift = match unit {
        "" => 0,
        "k" => 10,
        "m" => 20,
        "g" => 30,
        "t" => 40,
        "p" => 50,
        _ => return Err(wrong()),
    };
    scaled(number, 1u64 << shift).ok_or_else(wrong)
}

/// A duration in seconds: `90` and `90s` are 90, `30m`, `2h` and `7d` what
/// they say.
///
/// # Errors
///
/// A sentence when the text is not a duration of at least a second.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::seconds;
///
/// assert_eq!(seconds("90"), Ok(90));
/// assert_eq!(seconds("30m"), Ok(1800));
/// assert_eq!(seconds("1.5h"), Ok(5400));
/// assert!(seconds("soon").is_err());
/// ```
pub fn seconds(text: &str) -> Result<u64, String> {
    let wrong = || format!("{text:?}: expected a duration, such as 90s, 30m, 2h or 7d");
    let trimmed = text.trim();
    let (number, unit) = match trimmed.char_indices().last() {
        Some((index, c)) if c.is_ascii_alphabetic() => (&trimmed[..index], c),
        _ => (trimmed, 's'),
    };
    let factor = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return Err(wrong()),
    };
    match scaled(number, factor) {
        Some(seconds) if seconds > 0 => Ok(seconds),
        _ => Err(wrong()),
    }
}

/// `number × factor`, for a number with an optional decimal part, rounded
/// to the nearest whole; `None` for anything else or a value too large.
fn scaled(number: &str, factor: u64) -> Option<u64> {
    if number.is_empty()
        || number.starts_with('.')
        || !number.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    if fraction.contains('.') {
        return None;
    }
    let whole = whole.parse::<u64>().ok()?.checked_mul(factor)?;
    if fraction.is_empty() {
        return Some(whole);
    }
    // At most nine decimals count; a tenth would not change a byte.
    let digits = &fraction[..fraction.len().min(9)];
    let scale = 10u64.pow(u32::try_from(digits.len()).ok()?);
    let part = digits.parse::<u64>().ok()?;
    let fraction =
        (u128::from(part) * u128::from(factor) + u128::from(scale) / 2) / u128::from(scale);
    whole.checked_add(u64::try_from(fraction).ok()?)
}

/// `KEY=VALUE`, as a label or an environment variable. The key may not be
/// empty; the value may.
///
/// # Errors
///
/// A sentence when there is no `=` or no key.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::key_value;
///
/// assert_eq!(key_value("zone=attic"), Ok(("zone".into(), "attic".into())));
/// assert!(key_value("zone").is_err());
/// ```
pub fn key_value(text: &str) -> Result<(String, String), String> {
    match text.split_once('=') {
        Some((key, value)) if !key.is_empty() => Ok((key.to_string(), value.to_string())),
        _ => Err(format!("{text:?}: expected KEY=VALUE")),
    }
}

/// A change to a machine's operator labels: `KEY=VALUE` sets one, `KEY-`
/// removes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelChange {
    /// Give the label this value.
    Set(String, String),
    /// Remove the label.
    Remove(String),
}

/// Reads a [`LabelChange`].
///
/// # Errors
///
/// A sentence when the text is neither `KEY=VALUE` nor `KEY-`.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::{label_change, LabelChange};
///
/// assert_eq!(label_change("trust=builds"), Ok(LabelChange::Set("trust".into(), "builds".into())));
/// assert_eq!(label_change("trust-"), Ok(LabelChange::Remove("trust".into())));
/// assert!(label_change("trust").is_err());
/// ```
pub fn label_change(text: &str) -> Result<LabelChange, String> {
    if let Some((key, value)) = text.split_once('=') {
        if !key.is_empty() {
            return Ok(LabelChange::Set(key.to_string(), value.to_string()));
        }
    } else if let Some(key) = text.strip_suffix('-') {
        if !key.is_empty() {
            return Ok(LabelChange::Remove(key.to_string()));
        }
    }
    Err(format!(
        "{text:?}: expected KEY=VALUE to set a label or KEY- to remove it"
    ))
}

/// An input bundle: `sha256:<64 hex digits>`, optionally followed by `#` and
/// where to unpack it in the attempt's scratch directory.
///
/// # Errors
///
/// A sentence when the digest is not one.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::bundle;
/// use paapeos_core::pool::Input;
///
/// let hex = "a".repeat(64);
/// let Input::Bundle { path, .. } = bundle(&format!("sha256:{hex}#src")).unwrap() else { panic!() };
/// assert_eq!(path.as_deref(), Some("src"));
/// assert!(bundle("sha256:abc").is_err());
/// ```
pub fn bundle(text: &str) -> Result<Input, String> {
    let (digest, path) = match text.split_once('#') {
        Some((digest, path)) => (digest, Some(path.to_string())),
        None => (text, None),
    };
    let digest: Digest = digest
        .parse()
        .map_err(|error| format!("{text:?}: {error}"))?;
    Ok(Input::Bundle { digest, path })
}

/// A directory to send as an input bundle: `DIR`, optionally followed by
/// `#` and where to unpack it in the attempt's scratch directory.
///
/// # Errors
///
/// A sentence when there is no directory.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::input_dir;
///
/// let (directory, path) = input_dir("./site#web").unwrap();
/// assert_eq!(directory, "./site");
/// assert_eq!(path.as_deref(), Some("web"));
/// assert!(input_dir("#web").is_err());
/// ```
pub fn input_dir(text: &str) -> Result<(String, Option<String>), String> {
    let (directory, path) = match text.split_once('#') {
        Some((directory, path)) => (directory, Some(path.to_string())),
        None => (text, None),
    };
    if directory.is_empty() {
        return Err(format!("{text:?}: expected DIR or DIR#PATH"));
    }
    Ok((directory.to_string(), path))
}

/// A git input: `URL#COMMIT`, optionally followed by `#` and where to check
/// it out. The commit is the full id, never a branch or a tag.
///
/// # Errors
///
/// A sentence when there is no `#COMMIT`.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::git;
/// use paapeos_core::pool::Input;
///
/// let commit = "0123456789abcdef0123456789abcdef01234567";
/// let input = git(&format!("https://git.example.org/app.git#{commit}#app")).unwrap();
/// let Input::Git { url, path, .. } = input else { panic!() };
/// assert_eq!(url, "https://git.example.org/app.git");
/// assert_eq!(path.as_deref(), Some("app"));
/// assert!(git("https://git.example.org/app.git").is_err());
/// ```
pub fn git(text: &str) -> Result<Input, String> {
    let mut parts = text.splitn(3, '#');
    let url = parts.next().unwrap_or_default();
    let commit = parts.next().unwrap_or_default();
    let path = parts.next().map(str::to_string);
    if url.is_empty() || commit.is_empty() {
        return Err(format!("{text:?}: expected URL#COMMIT or URL#COMMIT#PATH"));
    }
    Ok(Input::Git {
        url: url.to_string(),
        commit: commit.to_ascii_lowercase(),
        path,
    })
}

/// A task name made from what it runs: the program's or the image's last
/// path segment, without an image tag or digest, kept to the characters a
/// name may have (`task` when nothing is left).
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::task_name;
///
/// assert_eq!(task_name("/usr/bin/cargo"), "cargo");
/// assert_eq!(task_name("registry.example.org/team/web:1.2"), "web");
/// assert_eq!(task_name("C:\\tools\\make.exe"), "make.exe");
/// assert_eq!(task_name("!!"), "task");
/// ```
#[must_use]
pub fn task_name(program: &str) -> String {
    let last = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .split(['@', ':'])
        .next()
        .unwrap_or_default();
    let name: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let name: String = name
        .chars()
        .take(paapeos_core::pool::limits::NAME_MAX)
        .collect();
    if name.is_empty() {
        "task".to_string()
    } else {
        name
    }
}

/// `text` as one word of a command line to paste: as it is when it only
/// has characters no shell treats specially, else in single quotes.
///
/// # Examples
///
/// ```
/// use paapeos_cli::pool::parse::shell_word;
///
/// assert_eq!(shell_word("https://paapeos.example.org"), "https://paapeos.example.org");
/// assert_eq!(shell_word("a b"), "'a b'");
/// assert_eq!(shell_word("it's"), "'it'\\''s'");
/// ```
#[must_use]
pub fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '/' | ':' | '=' | '@' | '+' | ',' | '%')
        });
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processors_sizes_and_durations() {
        assert_eq!(cpu_millis("1"), Ok(1000));
        assert_eq!(cpu_millis("1.5"), Ok(1500));
        assert_eq!(cpu_millis(" 250m "), Ok(250));
        assert!(cpu_millis("-1").is_err());
        assert!(cpu_millis("0m").is_err());
        assert!(cpu_millis("1.2.3").is_err());
        assert!(cpu_millis(".5").is_err());

        assert_eq!(bytes("1k"), Ok(1024));
        assert_eq!(bytes("2 MB"), Ok(2 << 20));
        assert_eq!(bytes("4gib"), Ok(4 << 30));
        assert_eq!(bytes("1T"), Ok(1 << 40));
        assert_eq!(bytes("10B"), Ok(10));
        assert!(bytes("4X").is_err());
        assert!(bytes("").is_err());
        assert!(bytes("99999999999P").is_err(), "too large");

        assert_eq!(seconds("45s"), Ok(45));
        assert_eq!(seconds("2h"), Ok(7200));
        assert_eq!(seconds("7d"), Ok(604_800));
        assert!(seconds("0").is_err());
        assert!(seconds("3w").is_err());
        assert!(seconds("m").is_err());
    }

    #[test]
    fn labels_and_inputs() {
        assert_eq!(key_value("a=b=c"), Ok(("a".into(), "b=c".into())));
        assert_eq!(key_value("a="), Ok(("a".into(), String::new())));
        assert!(key_value("=b").is_err());
        assert!(label_change("-").is_err());
        assert!(label_change("=x").is_err());
        let commit = "A".repeat(40);
        let Ok(Input::Git {
            commit: read, path, ..
        }) = git(&format!("ssh://h/r#{commit}"))
        else {
            panic!("a git input");
        };
        assert_eq!(read, "a".repeat(40), "lowercase, as the server checks it");
        assert!(path.is_none());
        assert!(git("#abc").is_err());
    }

    #[test]
    fn names_for_tasks() {
        assert_eq!(task_name("make"), "make");
        assert_eq!(task_name("ghcr.io/org/tool@sha256:abc"), "tool");
        assert_eq!(task_name("./build all"), "build-all");
        assert_eq!(task_name(&"x".repeat(100)).len(), 63);
    }
}
