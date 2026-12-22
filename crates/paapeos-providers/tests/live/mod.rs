//! What the live tests share: the real product a script of `.github/live`
//! started, as its variables say, and its adapter built the way the server
//! builds it, from an entry of the configuration file.
//!
//! The contract is in `CONTRIBUTING.md`, "Live tests".

// Each `live_<target>.rs` is a program of its own and uses a part of this.
#![allow(dead_code)]

use paapeos_core::config::Config;
use paapeos_core::ports::Providers;
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;
use std::future::Future;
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
    /// What the script exported as `PAAPEOS_LIVE_<PRODUCT>_<name>`.
    pub fn var(&self, name: &str) -> String {
        let name = format!("{}_{name}", self.prefix);
        var(&name).unwrap_or_else(|| panic!("the script did not export {name}"))
    }

    /// The file with the product's token.
    pub fn token_file(&self) -> String {
        self.var("TOKEN_FILE")
    }
}

/// The providers of a configuration file, so the adapter's row in the
/// registry, its options and its token are tested with it.
pub fn providers(toml: &str) -> Providers {
    let config = Config::from_toml(toml).expect("a valid file");
    let (providers, _) =
        registry::build(&config.services, &HttpSettings::default()).expect("it builds");
    providers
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
