//! What the live tests share: the real product a script of `.github/live`
//! started, as its variables say, and its adapter built the way the server
//! builds it, from an entry of the configuration file.
//!
//! The contract is in `.github/live/README.md`.

// Each `live_<target>.rs` is a program of its own and uses a part of this.
#![allow(dead_code)]

use paapeos_core::config::Config;
use paapeos_core::ports::Providers;
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A product started for this run.
pub struct Product {
    prefix: String,
    /// Where it answers.
    pub url: String,
}

/// The product called `name`, as its script is; `None`, said aloud, when
/// nothing started it.
///
/// # Panics
///
/// When `PAAPEOS_LIVE_REQUIRED` is set, as `live.yml` does, and the product
/// is not there: in that workflow it is a failure, never a skip.
pub fn product(name: &str) -> Option<Product> {
    let prefix = format!("PAAPEOS_LIVE_{}", name.to_uppercase().replace('-', "_"));
    let url = var(&format!("{prefix}_URL"));
    assert!(
        url.is_some() || var("PAAPEOS_LIVE_REQUIRED").is_none(),
        "PAAPEOS_LIVE_REQUIRED is set but {prefix}_URL is not"
    );
    if url.is_none() {
        eprintln!("skipped: no {name} to test against ({prefix}_URL is not set)");
    }
    Some(Product { prefix, url: url? })
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

impl Product {
    /// What the script exported as `name`.
    pub fn var(&self, name: &str) -> String {
        let name = format!("{}_{name}", self.prefix);
        var(&name).unwrap_or_else(|| panic!("the script did not export {name}"))
    }

    /// The file with the product's token.
    pub fn token_file(&self) -> PathBuf {
        PathBuf::from(self.var("TOKEN_FILE"))
    }

    /// The providers of one `[[services]]` entry for this product, with
    /// `more` as further lines of it.
    pub fn build(&self, adapter: &str, token_file: Option<&Path>, more: &str) -> Providers {
        let text = |value: &str| toml::Value::String(value.to_string()).to_string();
        let token = token_file.map_or(String::new(), |path| {
            format!(
                "token_file = {}\n",
                text(path.to_str().expect("a UTF-8 path"))
            )
        });
        let raw = format!(
            "[[services]]\nid = \"live\"\nadapter = {}\nurl = {}\n{token}{more}\n",
            text(adapter),
            text(&self.url),
        );
        let config = Config::from_toml(&raw).expect("a valid entry");
        let (providers, services) =
            registry::build(&config.services, &HttpSettings::default()).expect("it builds");
        assert_eq!(services[0].adapter, adapter);
        providers
    }
}

/// Asks until there is an answer, for what a product does in its own time.
///
/// # Panics
///
/// When `what` did not come within `limit`.
pub async fn eventually<T, F, Fut>(what: &str, limit: Duration, mut ask: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let start = Instant::now();
    loop {
        if let Some(answer) = ask().await {
            return answer;
        }
        assert!(start.elapsed() < limit, "{what}: not within {limit:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}
