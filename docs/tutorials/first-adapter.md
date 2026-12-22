# Tutorial: your first adapter

In this tutorial you add an adapter for a new kind of health-check service to
`paapeos-providers`, without touching any screen, route or front end. You
will implement a port, keep the parsing in a pure function with a test, and
register the adapter so a `[[services]]` block can use it. It assumes you can
build the workspace (`cargo test --workspace` passes).

The example service is imaginary: "Pinger", which answers
`GET /api/checks` with

```json
[{ "name": "wiki", "group": "web", "ok": true, "ms": 42 }]
```

## 1. Pick the port

paapeOS shows *capabilities*, not products. Health checks are the `checks`
capability, and its port is `paapeos_core::ports::CheckProvider`:

```rust,ignore
#[async_trait]
pub trait CheckProvider: Send + Sync {
    async fn checks(&self) -> ProviderResult<Vec<Check>>;
}
```

Because the port exists, the Monitoring screen, the overview's count of
passing checks, the JSON API and the MCP tools already know how to show what
your adapter returns. If no port fits your data, you would add a capability
instead, which touches the kernel; see
[Services and adapters](../explanation/services-and-adapters.md).

## 2. Write the parser first

Create `crates/paapeos-providers/src/pinger.rs`. Keep the parsing in a pure
function: it takes the response body and returns the domain type, so it is
tested without a network.

```rust,ignore
//! Health checks from Pinger.

use crate::http::{base, bearer, json};
use async_trait::async_trait;
use paapeos_core::model::Check;
use paapeos_core::ports::{CheckProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// Reads `/api/checks`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a JSON list.
pub fn parse_checks(body: &Value) -> ProviderResult<Vec<Check>> {
    let items = body
        .as_array()
        .ok_or_else(|| ProviderError::Invalid("pinger: response is not a list".into()))?;
    Ok(items
        .iter()
        .filter_map(|item| {
            Some(Check {
                group: item.get("group").and_then(Value::as_str).unwrap_or("").to_string(),
                name: item.get("name")?.as_str()?.to_string(),
                healthy: item.get("ok")?.as_bool()?,
                response_ms: item.get("ms").and_then(Value::as_u64),
                checked_at: None,
            })
        })
        .collect())
}
```

`Check` is defined in `paapeos-core/src/model.rs`; Pinger does not say when a
check ran, so `checked_at` is `None` rather than a made-up time. Then the test, in the same file:

```rust,ignore
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_check() {
        let body = serde_json::json!([
            {"name": "wiki", "group": "web", "ok": true, "ms": 42},
            {"name": "dns", "ok": false}
        ]);
        let checks = parse_checks(&body).unwrap();
        assert_eq!(checks.len(), 2);
        assert!(!checks[1].healthy);
    }

    #[test]
    fn refuses_what_is_not_a_list() {
        assert!(parse_checks(&serde_json::json!({})).is_err());
    }
}
```

Never return an empty list for a body you do not understand: that would show
"no checks" instead of the error. paapeOS shows what providers report, or
why it could not.

## 3. Implement the port

```rust,ignore
/// A [`CheckProvider`] that reads the checks of a Pinger server.
pub struct Pinger {
    client: Client,
    url: String,
    token_file: Option<PathBuf>,
}

impl Pinger {
    /// A server at `url`; `token_file`, when set, is sent as a bearer token.
    pub fn new(client: Client, url: &str, token_file: Option<PathBuf>) -> Pinger {
        Pinger { client, url: base(url), token_file }
    }
}

#[async_trait]
impl CheckProvider for Pinger {
    async fn checks(&self) -> ProviderResult<Vec<Check>> {
        let request = self.client.get(format!("{}/api/checks", self.url));
        let request = bearer(request, self.token_file.as_deref(), "pinger token").await?;
        parse_checks(&json(request, "pinger").await?)
    }
}
```

Use the shared client you are given: it already has the time limit, the
extra certificate authorities and the safe redirect rule. Add
`pub mod pinger;` to `lib.rs`.

## 4. Register it

Add one entry to `ADAPTERS` in `crates/paapeos-providers/src/registry.rs`,
next to `gatus`, and a build function:

```rust,ignore
Adapter {
    name: "pinger",
    summary: "Health checks from a Pinger server",
    capabilities: &[Capability::Checks],
    needs_url: true,
    options: &[],
    token: TokenUse::Optional,
    accounts: Accounts::Unknown,
    build: pinger,
},
```

```rust,ignore
fn pinger(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        checks: Some(Arc::new(Pinger::new(
            cx.client.clone(),
            url(entry),
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}
```

Then add its description to the three files of `locales/`
(`adapter.pinger = "..."` in `en.toml`, `es.toml` and `pt.toml`); a test fails
when a language misses a key.

## 5. Run the tests

```sh
cargo test -p paapeos-providers
cargo test --workspace
```

A registry test builds every adapter and checks that it delivers exactly the
capabilities it declares.

## 6. Use it

```toml
[[services]]
id = "pinger"
adapter = "pinger"
url = "http://pinger.homelab.example:8080"
```

`paaped --adapters` now lists it, and the Monitoring screen shows its checks.

## 7. Document it

Add its section to [the adapter reference](../reference/adapters.md) (options,
endpoints it calls, what it needs), a commented example to
`config.example.toml` (a test parses that file), test fixtures of real
answers in `crates/paapeos-providers/tests/fixtures/pinger/`, and a line to
`CHANGELOG.md` under `[Unreleased]`.

## What you learned

- An adapter implements a port; it never names a screen.
- Parsing is a pure function with tests and refuses what it does not
  understand.
- One entry in `ADAPTERS` makes the adapter usable from the configuration.
