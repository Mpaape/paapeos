# How to build a native widget

This guide builds a widget for paapeOS **0.9**, the only kind that works
today: a native adapter in Rust. At the end, the widget shows on the web
page, in `paapeos media`, in the TUI, in the JSON API, in the MCP tool and in
the context for agents.

The example is `rss-reader`: an adapter for any RSS reader with the
[Miniflux API](https://miniflux.app/docs/api.html). It reads how many entries
of each feed are unread and shows them on the Media screen.

paapeOS 0.10 ships its own `miniflux` adapter for the News section
([ADR 25](../adr/0025-personal-modules.md)); this guide keeps `rss-reader`
as a worked example of adding a capability to a built-in module.

What a widget is, and what 0.10 will add, is in
[Widgets and apps](../explanation/widgets-and-apps.md).

## Before you start

- You can build the workspace: `cargo test --workspace` passes.
- You read [Your first adapter](../tutorials/first-adapter.md). It covers the
  simple case, where a port already exists.
- You have a Miniflux API token (Settings, API Keys) for manual testing. The
  tests need no network.

## Decide: existing port or new capability

Open `crates/paapeos-core/src/ports.rs` and look for a port that fits your
data.

| Your data is | Port | Kernel change? |
|---|---|---|
| Machines, filesystems, pools, disks | `MachineProvider` | No |
| Firing alerts | `AlertProvider` | No |
| Health checks | `CheckProvider` | No |
| Cluster nodes, workloads, exposed apps | `ClusterProvider` | No |
| Replicated volumes | `VolumeProvider` | No |
| Models | `ModelProvider` | No |
| Vault status | `VaultProvider` | No |
| Repositories | `CodeProvider` | No |
| Libraries and playback | `MediaProvider` | No |
| Downloads | `DownloadProvider` | No |
| Missing media | `WantedProvider` | No |
| Media requests | `RequestProvider` | No |
| Anything else | none | **Yes: a new capability** |

Unread feed entries fit none of them. So this widget needs a new
**capability**, and that touches the kernel. The table lists every file:

| # | File | Change |
|---|---|---|
| 1 | `crates/paapeos-core/src/model.rs` | Domain types `Feed` and `Feeds`. |
| 2 | `crates/paapeos-core/src/service.rs` | `Capability::Feeds`, its slug, its module. |
| 3 | `crates/paapeos-core/src/ports.rs` | Port `FeedProvider`; `Providers.feeds`. |
| 4 | `crates/paapeos-providers/src/rss_reader.rs` | **New.** The adapter and its parsers. |
| 5 | `crates/paapeos-providers/tests/fixtures/rss-reader/*.json` | **New.** Real answers of the API. |
| 6 | `crates/paapeos-providers/src/lib.rs` | `pub mod rss_reader;` |
| 7 | `crates/paapeos-providers/src/registry.rs` | `Plug.feeds`, the `Adapter` entry, the build function, `plug_in`, a test. |
| 8 | `crates/paapeos-app/src/lib.rs` | `Media.feeds`, loaded in `load_media`. |
| 9 | `crates/paapeos-app/src/screens.rs` | `feeds_block`, called from `media`; tests. |
| 10 | `crates/paapeos-web/src/context.rs` | One line per reader in the context for agents. |
| 11 | `crates/paapeos-web/src/mcp.rs`, `crates/paapeos-cli/src/args.rs` | The `media` tool and command descriptions. |
| 12 | `locales/en.toml`, `es.toml`, `pt.toml` | Every text a person reads. |
| 13 | `config.example.toml` | A commented `[[services]]` example. |
| 14 | `docs/reference/adapters.md`, `docs/reference/mcp.md`, `CHANGELOG.md` | The reference and the changelog. |

No route, page, renderer, TUI view or client changes. The Media screen is
built from blocks, so every front end draws the new table on its own.

The feeds go on the **Media** screen. A module of its own would also change
`Module` (an exhaustive enum), the routes, the pages, the MCP tools, the CLI
commands and the icons. See [A module of its own](#a-module-of-its-own) at the
end.

The new files of this guide are code that `cargo test` compiles and tests
in CI, so the guide cannot fall behind the core: the adapter of step 5 and
the fixtures of step 6 are
[`examples/widgets/rss-reader`](../../examples/widgets/rss-reader), and the
types of step 2 and the port of step 4 are its
[`kernel`](../../examples/widgets/rss-reader/kernel/src/lib.rs), the core
with those additions. Each snippet marked `<!-- compiled: ... -->` in the
source of this page is checked, word for word, against those files
(`examples/widgets/rss-reader/tests/how_to.rs`), and the adapter is tested
against a reader that answers with the fixtures. The edits to the kernel's
own lists (steps 3 and 7 to 12) only exist in a build that carries the new
capability: they are one patch against the `v0.9` branch (commit `6a9a6be`),
[`examples/widgets/rss-reader/rss-reader.patch`](../../examples/widgets/rss-reader/rss-reader.patch),
which is not compiled. With the patch applied to that branch,
`cargo fmt --all -- --check`, `cargo clippy -D warnings` and
`cargo test --workspace` pass.

Snippets show the code as `rustfmt` leaves it, but a line you add by hand
inside an existing list (a `use` list, for example) may not be. Step 14 runs
`cargo fmt --all` before the checks.

## 1. Know the service's API

Miniflux answers two calls, both with the header `X-Auth-Token: <token>`.

`GET /v1/feeds/counters`: read and unread entries, by feed id.

```json
{
  "reads": { "1": 40, "2": 3, "3": 18 },
  "unreads": { "1": 3, "2": 12, "3": 0 }
}
```

`GET /v1/feeds`: every feed, with its title and category.

```json
[
  {
    "id": 2,
    "user_id": 1,
    "title": "Release notes",
    "site_url": "https://releases.example.com",
    "feed_url": "https://releases.example.com/atom.xml",
    "category": { "id": 2, "title": "Software", "user_id": 1 }
  }
]
```

The counters give numbers by id; the feed list gives names by id. The
adapter joins the two.

## 2. Add the domain types

In `crates/paapeos-core/src/model.rs`, after `Requests`:

<!-- compiled: examples/widgets/rss-reader/kernel/src/lib.rs -->
```rust
/// One feed of an RSS reader and how many of its entries are unread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    /// The feed's title, as the reader shows it.
    pub title: String,
    /// The category the feed is filed under, when it has one.
    pub category: Option<String>,
    /// The site the feed belongs to.
    pub site_url: Option<String>,
    /// Entries not read yet.
    pub unread: u64,
}

/// What an RSS reader has not read yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feeds {
    /// The feeds with unread entries, most unread first.
    pub items: Vec<Feed>,
    /// Unread entries in all feeds together.
    pub unread: u64,
}
```

Rules the model follows: plain data, `Serialize` and `Deserialize` (the API
serves it and the client reads it back), a doc comment on every public item
(the workspace denies `missing_docs`), and a count of everything (`unread`)
next to the items shown.

## 3. Add the capability

In `crates/paapeos-core/src/service.rs`, add the variant, list it in `ALL`,
give it a slug, map it to a module, and mark it as a list of sources:

```rust
    /// Requests for films and series waiting for approval.
    Requests,
    /// Unread entries of an RSS reader.
    Feeds,
}

impl Capability {
    /// Every capability, in the order the API lists them.
    pub const ALL: [Capability; 13] = [
        Capability::Machines,
        Capability::Alerts,
        Capability::Checks,
        Capability::Cluster,
        Capability::Volumes,
        Capability::Models,
        Capability::Vault,
        Capability::Code,
        Capability::Media,
        Capability::Downloads,
        Capability::Wanted,
        Capability::Requests,
        Capability::Feeds,
    ];
```

```rust
            Capability::Requests => "requests",
            Capability::Feeds => "feeds",
```

```rust
            Capability::Media
            | Capability::Downloads
            | Capability::Wanted
            | Capability::Requests
            | Capability::Feeds => &[Module::Media],
```

```rust
    pub fn many(self) -> bool {
        matches!(
            self,
            Capability::Models
                | Capability::Code
                | Capability::Media
                | Capability::Downloads
                | Capability::Wanted
                | Capability::Requests
                | Capability::Feeds
        )
    }
```

`many()` returns `true` because a homelab may run several readers. A
capability that describes the one installation (machines, alerts, the vault)
returns `false`, and the registry refuses a second provider for it.

## 4. Add the port

In `crates/paapeos-core/src/ports.rs`, add `Feeds` to the `use
crate::model::{...}` list, in alphabetical order. After `cargo fmt --all` the
list reads:

```rust
use crate::model::{
    Alert, App, AuditEvent, Check, ClusterNode, Disk, DnsOutcome, Downloads, Feeds, Filesystem,
    Health, HealthSample, IngressRoute, Jobs, Library, LoadBalancer, Machine, Model, Playback,
    Pool, Repository, Requests, VaultStatus, Volume, VolumeClaim, Wanted, Workload, WorkloadKind,
    WorkloadRef,
};
```

Then add the trait after `RequestProvider`:

<!-- compiled: examples/widgets/rss-reader/kernel/src/lib.rs -->
```rust
/// An RSS reader: how many entries of each feed are unread.
#[async_trait]
pub trait FeedProvider: Send + Sync {
    /// Human-readable name of the reader, shown as the heading.
    fn name(&self) -> String;

    /// The feeds with unread entries, most unread first, and the total.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the reader cannot be asked.
    async fn feeds(&self) -> ProviderResult<Feeds>;
}
```

And a slot at the end of `Providers`:

```rust
    /// Every request manager, in configuration order.
    pub requests: Vec<Arc<dyn RequestProvider>>,
    /// Every RSS reader, in configuration order.
    pub feeds: Vec<Arc<dyn FeedProvider>>,
}
```

A port returns `ProviderResult<T>`, never a default value. The use case turns
the error into a failed section, so the screen says what went wrong.

## 5. Write the adapter

Create `crates/paapeos-providers/src/rss_reader.rs`:

<!-- compiled: examples/widgets/rss-reader/src/rss_reader.rs -->
```rust
//! Unread entries of an RSS reader that speaks the Miniflux API v1, with an
//! API token sent as `X-Auth-Token`.
//!
//! Two calls per refresh: `GET /v1/feeds/counters` for the unread count of
//! each feed id, and `GET /v1/feeds` for the title and category of each id.

use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{Feed, Feeds};
use paapeos_core::ports::{FeedProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// Most feeds listed on the screen; the total still counts every feed.
const SHOWN: usize = 20;

/// An RSS reader with the Miniflux API.
pub struct RssReader {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl RssReader {
    /// A reader at `url`, asked with the API token in `token_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> RssReader {
        RssReader {
            client,
            url: base(url),
            name: name.unwrap_or("Feeds").to_string(),
            token_file,
        }
    }

    async fn get(&self, token: &str, path: &str) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .header("X-Auth-Token", token);
        json(request, "rss-reader").await
    }
}

#[async_trait]
impl FeedProvider for RssReader {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn feeds(&self) -> ProviderResult<Feeds> {
        // Read on every call, so a rotated token is picked up.
        let token = secret(&self.token_file, "API token").await?;
        let (counters, feeds) = futures::try_join!(
            self.get(&token, "/v1/feeds/counters"),
            self.get(&token, "/v1/feeds"),
        )?;
        let unread = parse_unread(&counters)?;
        let feeds = parse_feeds(&feeds)?;
        Ok(join(&unread, &feeds))
    }
}

/// A feed as `GET /v1/feeds` lists it, before its count is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFeed {
    /// The feed's id, the key of the counters.
    pub id: u64,
    /// The feed, with `unread` at zero.
    pub feed: Feed,
}

/// Reads `unreads` out of `GET /v1/feeds/counters`: feed id to unread count.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `unreads` object.
pub fn parse_unread(body: &Value) -> ProviderResult<HashMap<u64, u64>> {
    let unreads = body
        .get("unreads")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ProviderError::Invalid("rss-reader: unexpected response, no unreads".to_string())
        })?;
    Ok(unreads
        .iter()
        .filter_map(|(id, count)| Some((id.parse().ok()?, count.as_u64()?)))
        .collect())
}

/// Reads `GET /v1/feeds`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_feeds(body: &Value) -> ProviderResult<Vec<ListedFeed>> {
    let items = body.as_array().ok_or_else(|| {
        ProviderError::Invalid("rss-reader: unexpected response, no feed list".to_string())
    })?;
    Ok(items
        .iter()
        .filter_map(|item| {
            Some(ListedFeed {
                id: item.get("id")?.as_u64()?,
                feed: Feed {
                    title: text(item, "/title")?,
                    category: text(item, "/category/title").filter(|c| !c.is_empty()),
                    site_url: text(item, "/site_url").filter(|u| !u.is_empty()),
                    unread: 0,
                },
            })
        })
        .collect())
}

/// The feeds with unread entries, most unread first (then by title), and
/// the total of every feed, listed or not.
#[must_use]
pub fn join(unread: &HashMap<u64, u64>, feeds: &[ListedFeed]) -> Feeds {
    let total = unread.values().sum();
    let mut items: Vec<Feed> = feeds
        .iter()
        .filter_map(|listed| {
            let count = *unread.get(&listed.id)?;
            (count > 0).then(|| Feed {
                unread: count,
                ..listed.feed.clone()
            })
        })
        .collect();
    items.sort_by(|a, b| b.unread.cmp(&a.unread).then_with(|| a.title.cmp(&b.title)));
    items.truncate(SHOWN);
    Feeds {
        items,
        unread: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/rss-reader/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn unread_counts_are_joined_to_their_feeds() {
        let unread = parse_unread(&fixture("counters")).unwrap();
        let feeds = parse_feeds(&fixture("feeds")).unwrap();
        assert_eq!(feeds.len(), 3);
        let joined = join(&unread, &feeds);
        assert_eq!(joined.unread, 15);
        assert_eq!(
            joined.items.len(),
            2,
            "a feed with nothing unread is left out"
        );
        assert_eq!(joined.items[0].title, "Release notes");
        assert_eq!(joined.items[0].unread, 12);
        assert_eq!(joined.items[0].category.as_deref(), Some("Software"));
        assert_eq!(
            joined.items[1].site_url.as_deref(),
            Some("https://blog.example.com")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_unread(&serde_json::json!({"error_message": "x"})).is_err());
        assert!(parse_feeds(&serde_json::json!({"error_message": "x"})).is_err());
    }
}
```

What each piece does, and the rule behind it:

| Piece | Rule |
|---|---|
| `crate::http::json` | Sends the request with the shared client and maps HTTP statuses to typed errors (401 is `unauthorized`, 404 `not_found`, a timeout `timeout`). Every error names the adapter. |
| `crate::http::secret` | Reads the token file on every call. The token never appears in an error or a log. |
| `crate::http::base` | Drops a trailing `/` from the URL. |
| `crate::http::text` | Reads a string by JSON pointer, `None` when missing. |
| `futures::try_join!` | Both calls run at once; the first error wins. |
| `parse_*` are `pub` and pure | Tested without a network. They refuse a body they do not understand with `ProviderError::Invalid`; they never return an empty list for it. |
| `SHOWN` | A screen shows a bounded list. The total still counts everything. |

Then register the module in `crates/paapeos-providers/src/lib.rs`, in
alphabetical order:

```rust
pub mod registry;
pub mod rss_reader;
pub mod seerr;
```

## 6. Add the test fixtures

Fixtures are answers of the real API, cut down and anonymised. Create
`crates/paapeos-providers/tests/fixtures/rss-reader/counters.json`:

<!-- compiled: examples/widgets/rss-reader/tests/fixtures/rss-reader/counters.json -->
```json
{
  "reads": { "1": 40, "2": 3, "3": 18 },
  "unreads": { "1": 3, "2": 12, "3": 0 }
}
```

And `crates/paapeos-providers/tests/fixtures/rss-reader/feeds.json`:

<!-- compiled: examples/widgets/rss-reader/tests/fixtures/rss-reader/feeds.json -->
```json
[
  {
    "id": 1,
    "user_id": 1,
    "title": "Example blog",
    "site_url": "https://blog.example.com",
    "feed_url": "https://blog.example.com/feed.xml",
    "category": { "id": 1, "title": "All", "user_id": 1 }
  },
  {
    "id": 2,
    "user_id": 1,
    "title": "Release notes",
    "site_url": "https://releases.example.com",
    "feed_url": "https://releases.example.com/atom.xml",
    "category": { "id": 2, "title": "Software", "user_id": 1 }
  },
  {
    "id": 3,
    "user_id": 1,
    "title": "Quiet feed",
    "site_url": "",
    "feed_url": "https://quiet.example.com/rss",
    "category": { "id": 1, "title": "All", "user_id": 1 }
  }
]
```

Use `example.com` names and `10.0.0.x` addresses. Never commit an answer
from your own server as it came.

## 7. Register the adapter

In `crates/paapeos-providers/src/registry.rs`, seven edits and a test:

1. Import the adapter.
2. Import the port.
3. A slot in `Plug`.
4. The slot in `Plug::capabilities`.
5. An entry in `ADAPTERS`.
6. The build function.
7. The slot in `plug_in`.

Import the adapter and the port (edits 1 and 2):

```rust
use crate::rss_reader::RssReader;
use crate::seerr::Seerr;
```

```rust
use paapeos_core::ports::{
    AlertProvider, AppProber, CheckProvider, ClusterProvider, CodeProvider, DnsClient,
    DownloadProvider, FeedProvider, MachineProvider, MediaProvider, ModelProvider, Providers,
    RequestProvider, VaultProvider, VolumeProvider, WantedProvider, WorkloadControl,
};
```

Add a slot to `Plug`, and report it in `Plug::capabilities` (edits 3 and 4):

```rust
    /// Media requests waiting for approval.
    pub requests: Option<Arc<dyn RequestProvider>>,
    /// Unread entries of an RSS reader.
    pub feeds: Option<Arc<dyn FeedProvider>>,
}
```

```rust
            (Capability::Requests, self.requests.is_some()),
            (Capability::Feeds, self.feeds.is_some()),
        ];
```

Add the entry to `ADAPTERS`, before `web` (edit 5):

```rust
    Adapter {
        name: "rss-reader",
        summary: "Unread entries per feed of an RSS reader with the Miniflux API",
        capabilities: &[Capability::Feeds],
        needs_url: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: rss_reader,
    },
```

| Field | Value here | Why |
|---|---|---|
| `name` | `"rss-reader"` | The value of `adapter` in `[[services]]`. Unique; a test checks. |
| `summary` | one sentence | Shown by `paaped --adapters`, `/api/v1/adapters` and the MCP `adapters` tool. |
| `capabilities` | `&[Capability::Feeds]` | Everything it can give. A test fails if the adapter delivers more. |
| `needs_url` | `true` | `build` refuses a service without `url`. |
| `options` | `&[]` | Keys accepted under `[services.options]`. Any other key is an error. |
| `token` | `TokenUse::Required` | `build` refuses a service without `token_file`. `None` refuses one with it; `Optional` takes either. |
| `accounts` | `Accounts::Own` | Whether the product tells people apart, from its documentation; `Unknown` when you cannot confirm it. The reference table says the same; a test compares them. |
| `build` | `rss_reader` | The function below. |

Add the build function, next to `seerr` (edit 6):

```rust
fn rss_reader(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        feeds: Some(Arc::new(RssReader::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}
```

Plug it in, at the end of `plug_in` (edit 7). A capability with `many() == true` is a
list, so `extend`; a single one would use `one(...)`:

```rust
    providers.requests.extend(plug.requests);
    providers.feeds.extend(plug.feeds);
    Ok(())
```

Add a test to the `tests` module of `registry.rs`:

```rust
    #[test]
    fn an_rss_reader_plugs_into_the_media_module() {
        let raw = "[[services]]\nid = \"news\"\nadapter = \"rss-reader\"\nurl = \"http://10.0.0.30:8080\"\ntoken_file = \"/run/secrets/miniflux\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.feeds.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Feeds]);
        assert_eq!(
            services[0].modules,
            vec![paapeos_core::model::Module::Media]
        );
        let no_token =
            "[[services]]\nid = \"news\"\nadapter = \"rss-reader\"\nurl = \"http://r\"\n";
        assert!(built(no_token).err().unwrap().contains("token_file"));
    }
```

The existing test `every_adapter_delivers_only_what_it_declares` now also
builds `rss-reader` with a token file and checks its capabilities.

## 8. Load the data in the use case

In `crates/paapeos-app/src/lib.rs`, add `Feeds` to the `use
paapeos_core::model::{...}` list, in alphabetical order. After
`cargo fmt --all` the list reads:

```rust
use paapeos_core::model::{
    time, Agent, Alert, App, AppSource, AuditEvent, AuditOutcome, Check, ClusterNode, Disk,
    DnsAnswer, DnsName, DnsOutcome, DnsResolver, Downloads, Feeds, Filesystem, Health,
    HealthSample, IngressRoute, Jobs, Library, LoadBalancer, Machine, Model, Module, Playback,
    Pool, Principal, Repository, Requests, VaultStatus, Volume, VolumeClaim, Wanted, Workload,
    WorkloadKind, WorkloadRef,
};
```

Then add a field to `Media`:

```rust
    /// Requests waiting for approval.
    pub requests: Vec<MediaSource<Requests>>,
    /// Unread entries of RSS readers.
    #[serde(default)]
    pub feeds: Vec<MediaSource<Feeds>>,
}
```

`#[serde(default)]` lets a client built with this change still read the JSON
of an older server, which has no `feeds` key.

In `Service::load_media`, ask every reader next to the other sources and
join them:

```rust
        let feeds = join_all(p.feeds.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.feeds()), limit).await,
            }
        }));
        let (servers, downloads, wanted, requests, feeds) =
            tokio::join!(servers, downloads, wanted, requests, feeds);
        Media {
            servers,
            downloads,
            wanted,
            requests,
            feeds,
        }
```

`section` runs the call under the time limit and returns
`Section::Ready`, `Section::Failed` with the reason, or
`Section::NotConfigured`. The Media module is cached for 30 seconds
(`SLOW_TTL`), so the web page, the API and the MCP tool share one load.

## 9. Build the blocks

In `crates/paapeos-app/src/screens.rs`, add `Feeds` to the top-level `use
paapeos_core::model::{...}` list, in alphabetical order. After
`cargo fmt --all` it reads:

```rust
use paapeos_core::model::{
    Agent, App, AppSource, Check, Disk, DnsOutcome, Downloads, Feeds, Health, IngressRoute, Jobs,
    LoadBalancer, Machine, Module, Pool, Principal, Requests, VolumeClaim, Wanted, Workload,
    WorkloadKind,
};
```

In `media`, count the readers among the sources, and add one block per
reader:

```rust
    let nothing = data.servers.is_empty()
        && data.downloads.is_empty()
        && data.wanted.is_empty()
        && data.requests.is_empty()
        && data.feeds.is_empty();
```

```rust
    for source in &data.requests {
        blocks.push(requests_block(tx, source));
    }
    for source in &data.feeds {
        blocks.push(feeds_block(tx, source));
    }
    tx.screen(Module::Media, blocks)
```

Then the block itself, after `requests_block`:

```rust
fn feeds_block(tx: &Texts, source: &MediaSource<Feeds>) -> Block {
    tx.section(
        format!("{} · {}", source.name, tx.t("media.feeds")),
        &source.data,
        tx.hint_for(Capability::Feeds),
        |title, feeds| {
            if feeds.items.is_empty() {
                return tx.note(title, Tone::Good, "media.all_read");
            }
            Block::Table {
                title,
                note: Some(tx.count("media.unread_total", feeds.unread)),
                columns: vec![
                    Column::text(tx.t("media.feed")),
                    Column::text(tx.t("media.category")),
                    Column::number(tx.t("media.unread")),
                ],
                rows: feeds
                    .items
                    .iter()
                    .map(|feed| {
                        vec![
                            Cell::link(feed.title.as_str(), feed.site_url.as_deref()),
                            Cell::optional(feed.category.as_deref()),
                            Cell::text(feed.unread.to_string()),
                        ]
                    })
                    .collect(),
            }
        },
    )
}
```

| Helper | What it gives |
|---|---|
| `tx.section(title, data, hint, ready)` | The `ready` closure for data; a `not_configured` notice with `hint`; a `failed` notice with the error. |
| `tx.hint_for(Capability::Feeds)` | The `[[services]]` snippet, built from every adapter that provides the capability. |
| `tx.note(title, Tone::Good, key)` | A `notice` with a translated sentence. |
| `tx.t(key)`, `tx.count(key, n)` | A translated text; a count with its plural form (`key.one`, `key.other`). |
| `Cell::link(text, Some(url))` | A link, or plain text when there is no address. |
| `Cell::optional(Some(text))` | Text, or `empty` for `None` and `""`. |

Every block and cell is described in the [blocks reference](../reference/blocks.md).

Three tests in `screens.rs` build a `Media` value by hand. Add
`feeds: Vec::new(),` to each, then add a test for the new block:

```rust
    #[test]
    fn media_shows_unread_feeds() {
        use paapeos_core::model::Feed;
        let data = Media {
            servers: Vec::new(),
            downloads: Vec::new(),
            wanted: Vec::new(),
            requests: Vec::new(),
            feeds: vec![MediaSource {
                name: "News".to_string(),
                data: Section::Ready(Feeds {
                    items: vec![Feed {
                        title: "Example blog".to_string(),
                        category: Some("All".to_string()),
                        site_url: Some("https://blog.example.com".to_string()),
                        unread: 3,
                    }],
                    unread: 3,
                }),
            }],
        };
        let screen = with(Lang::En, &[], |tx| media(tx, &data));
        assert_eq!(table_titles(&screen), vec!["News · Feeds"]);
        let json = serde_json::to_value(&screen).unwrap();
        let row = &json["blocks"][0]["rows"][0];
        assert_eq!(row[0]["type"], "link");
        assert_eq!(row[2]["text"], "3");
        assert_eq!(json["blocks"][0]["note"], "3 unread entries in all");
    }
```

## 10. Tell agents

The MCP tool `media` and `GET /api/v1/media` serialize `Media`, so `feeds`
is already in their JSON. Two descriptions are worth updating.

`crates/paapeos-web/src/context.rs`, the Markdown context for agents
(`/api/v1/context`). Count the readers among the sources:

```rust
        && media.requests.is_empty()
        && media.feeds.is_empty()
    {
        out.push_str("Not configured.\n");
    }
```

and write one line per reader, before the loop over `snapshot.media.servers`:

```rust
    for source in &media.feeds {
        match &source.data {
            Section::Ready(feeds) => {
                out.push_str(&format!(
                    "- {}: {} unread entries\n",
                    source.name, feeds.unread
                ));
            }
            Section::NotConfigured => {}
            Section::Failed(error) => {
                out.push_str(&format!("- {}: failed to load ({error})\n", source.name));
            }
        }
    }
```

`crates/paapeos-web/src/mcp.rs`, the description of the `media` tool:

```rust
    tool(
        "media",
        "Media",
        "Media libraries, playback, downloads, requests and unread feeds.",
    ),
```

`crates/paapeos-cli/src/args.rs`, the help of `paapeos media`:

```rust
    /// Media libraries, playback, downloads, requests and unread feeds.
    Media,
```

## 11. Translate

Append to `locales/en.toml`:

```toml
"capability.feeds" = "Feeds"
"adapter.rss-reader" = "Unread entries per feed of an RSS reader with the Miniflux API"
"media.feeds" = "Feeds"
"media.feed" = "Feed"
"media.category" = "Category"
"media.unread" = "Unread"
"media.all_read" = "Everything is read."
"media.unread_total.one" = "{count} unread entry in all"
"media.unread_total.other" = "{count} unread entries in all"
```

`locales/es.toml`:

```toml
"capability.feeds" = "Fuentes RSS"
"adapter.rss-reader" = "Entradas sin leer por fuente de un lector RSS con la API de Miniflux"
"media.feeds" = "Fuentes RSS"
"media.feed" = "Fuente"
"media.category" = "Categoría"
"media.unread" = "Sin leer"
"media.all_read" = "Todo está leído."
"media.unread_total.one" = "{count} entrada sin leer en total"
"media.unread_total.other" = "{count} entradas sin leer en total"
```

`locales/pt.toml`:

```toml
"capability.feeds" = "Feeds"
"adapter.rss-reader" = "Itens não lidos por feed de um leitor RSS com a API do Miniflux"
"media.feeds" = "Feeds"
"media.feed" = "Feed"
"media.category" = "Categoria"
"media.unread" = "Não lidos"
"media.all_read" = "Tudo foi lido."
"media.unread_total.one" = "{count} item não lido no total"
"media.unread_total.other" = "{count} itens não lidos no total"
```

A test fails when one language misses a key.

## 12. Configure it

Add a commented example to `config.example.toml`, after the `seerr` one (a
test parses this file):

```toml
# Unread entries per feed of an RSS reader with the Miniflux API.
# [[services]]
# id = "news"
# name = "News"
# adapter = "rss-reader"
# url = "http://rss.example.internal:8080"
# health_path = "/healthcheck"
# token_file = "/etc/paapeos/miniflux-token"
```

To try it locally, work in the repository root as your own user. Put the
token in a file only you can read:

```sh
install -m 600 /dev/null ./miniflux-token
printf '%s' 'PASTE-THE-API-TOKEN' > ./miniflux-token
```

Then create a minimal `config.toml` next to it. You do not need to copy
`config.example.toml`; a `[server]` table and the service are enough:

```toml
[server]
listen = "127.0.0.1:8080"

[[services]]
id = "news"
name = "News"
adapter = "rss-reader"
url = "http://10.0.0.30:8080"
health_path = "/healthcheck"
token_file = "./miniflux-token"
runs_on = "media server"
```

`paaped` starts with this file and only warns that `[state]` has no `path`
(no health history is kept) and that `[auth]` is open (no sign-in). Both are
fine on `127.0.0.1` for a test.

A relative `token_file` is read from the directory `paaped` runs in, so
start it from the repository root.

On a real installation, add the service to the configuration you already
have and keep the token under `/etc/paapeos`, which needs root:

```sh
sudo install -d /etc/paapeos
sudo install -m 600 /dev/null /etc/paapeos/miniflux-token
sudo sh -c "printf '%s' 'PASTE-THE-API-TOKEN' > /etc/paapeos/miniflux-token"
```

with `token_file = "/etc/paapeos/miniflux-token"` in `[[services]]`. The
file must be readable by the user that runs `paaped`; with the systemd unit,
a dynamic user, hand it over as
[Run with systemd](run-with-systemd.md) explains (`LoadCredential=`).

| Key | Effect |
|---|---|
| `name` | The heading of the block: "News · Feeds". Without it, "Feeds". |
| `health_path` | Miniflux answers `GET /healthcheck` with `OK`. The Services map probes it. |
| `category` | Optional. Also shows the reader as a tile on the Apps screen. |

Check the configuration, then start the server:

```sh
cargo run -p paaped -- --config config.toml --check
cargo run -p paaped -- --config config.toml --adapters | grep rss-reader
cargo run -p paaped -- --config config.toml
```

## 13. See it everywhere

| Where | How |
|---|---|
| Web | `http://localhost:8080/media`: a table "News · Feeds". |
| Blocks JSON | `curl -s -H 'Accept-Language: pt' http://localhost:8080/api/v1/ui/media` |
| Module JSON | `curl -s http://localhost:8080/api/v1/media`: the `feeds` list. |
| Command line | `cargo run -p paapeos-cli -- --url http://localhost:8080 media` |
| TUI | `cargo run -p paapeos-cli -- --url http://localhost:8080 tui`, then Media. |
| MCP | The `media` tool returns the same JSON as `/api/v1/media`. |
| Agents | `curl -s http://localhost:8080/api/v1/context` has "- News: 15 unread entries". |
| Services map | `/services`: the `news` service, its capability `feeds`, its health. |

The command line draws the table like this (columns aligned, the link in the
accent colour, the count right-aligned):

```text
Media

News · Feeds
15 unread entries in all
Feed           Category  Unread
Release notes  Software      12
Example blog   All            3
```

When something is wrong, the block says so instead of showing nothing:

| Situation | Block |
|---|---|
| No `rss-reader` service and no other Media source | `not_configured` notice with the `[[services]]` snippet. |
| Wrong token | `failed` notice: `rss-reader: HTTP 401`. |
| Reader down | `failed` notice: `rss-reader: connection failed`. |
| Every feed read | `good` notice: "Everything is read." |

A failed reader does not appear under "needs attention" on the overview: the
overview watches alerts, checks, machines, apps, agents, DNS, jobs and
storage. Adding feeds there is a change to `load_overview` and
`screens::overview` in `paapeos-app`.

## 14. Run the checks

On a small machine, limit the jobs and keep the build out of the source
tree. Use one target directory per clone or worktree:

```sh
export CARGO_BUILD_JOBS=2
export CARGO_TARGET_DIR="$HOME/.cache/paapeos-target-$(basename "$PWD")"
```

Two builds that share a target directory wait for each other. Cargo then
prints `Blocking waiting for file lock on build directory`, and with `-q`
it prints nothing at all and seems to hang. If a command sits silent, run it
again without `-q` and look for that line.

Expect it to take a while on a small machine: on 2 cores with
`CARGO_BUILD_JOBS=2`, `cargo clippy` took about 7 minutes and
`cargo test --workspace` more than 10 minutes from a cold target directory.
Later runs only rebuild what changed.

Format first. The snippets you pasted, and any list you edited by hand, are
not guaranteed to be formatted:

```sh
cargo fmt --all
```

Then, from the repository root, the same commands CI runs:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

While you work, test only what you touch:

```sh
cargo test -p paapeos-providers rss_reader
cargo test -p paapeos-providers registry
cargo test -p paapeos-app media
```

## 15. Document it

Add a row to the summary table of `docs/reference/adapters.md`:

```markdown
| `rss-reader` | feeds | required | **required**, `X-Auth-Token` | – |
```

and a section, between `## seerr` and `## web` (the same order as the
summary table):

```markdown
## rss-reader

Unread entries per feed of an RSS reader with the Miniflux API v1.

| | |
|---|---|
| Reads | `GET /v1/feeds/counters`, `GET /v1/feeds` |
| Token | A Miniflux API key, sent as `X-Auth-Token` |
| Shows | The 20 feeds with the most unread entries, and the total of every feed |
| Health | `health_path = "/healthcheck"` |
```

Update the `media` row of `docs/reference/mcp.md` with the new tool
description. In `CHANGELOG.md`, add this bullet under the existing
`### Added` heading of `## [Unreleased]` (create the heading only if it is
missing):

```markdown
- `rss-reader` adapter and `feeds` capability: unread entries per feed of an
  RSS reader with the Miniflux API, on the Media screen.
```

Also add `feeds` to the list of capabilities in
`docs/explanation/services-and-adapters.md` (the list and the "Limits"
section).

## 16. Pull request checklist

Copy this into the pull request description.

```markdown
- [ ] The adapter implements a port of `paapeos-core::ports`; it names no screen.
- [ ] Parsing is in `pub` pure functions, tested against fixtures in
      `crates/paapeos-providers/tests/fixtures/<adapter>/`.
- [ ] A body the parser does not understand is `ProviderError::Invalid`, never an empty list.
- [ ] Every request goes through `crate::http` (shared client, time limit, safe redirects).
- [ ] Tokens are read from `token_file` with `secret()` on every call; no token in errors or logs.
- [ ] `ADAPTERS` has one entry; `capabilities`, `options`, `needs_url` and `token` are exact.
- [ ] A registry test builds a service of the adapter and checks its capabilities and modules.
- [ ] New capability only: `Capability` variant, `ALL`, `slug`, `modules`, `many`; port; `Providers` slot; `Plug` slot; `plug_in`.
- [ ] New capability only: the use case loads it with `section(...)`; the screen builds blocks with `tx.section(...)`.
- [ ] Every text a person reads is in `locales/en.toml`, `es.toml` and `pt.toml`.
- [ ] `config.example.toml` has a commented example.
- [ ] `docs/reference/adapters.md`, `docs/reference/mcp.md` (if a description changed) and `CHANGELOG.md` are updated.
- [ ] Examples use `example.com`, `homelab.example` or `example.internal`, and `10.0.0.x`.
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` passes.
- [ ] `cargo test --workspace --locked` passes.
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` passes.
- [ ] No front end changed. If one had to, the change belongs in the kernel instead.
```

## A module of its own

A widget with its own entry in the navigation is a new `Module`. `Module` is
exhaustive on purpose: the compiler then lists every place to change. On top
of the steps above, expect these files:

| File | Change |
|---|---|
| `crates/paapeos-core/src/model.rs` | The variant, `Module::ALL`, `slug`. |
| `crates/paapeos-core/src/presentation/i18n.rs` | Its `nav.*` key in `text_key`. |
| `crates/paapeos-core/src/service.rs` | `Capability::modules` returns the new module. |
| `crates/paapeos-app/src/lib.rs` | The aggregate type, its cache in `Caches`, the use case, `Snapshot`, the arm in `Service::screen`. |
| `crates/paapeos-app/src/screens.rs` | A `pub fn` that builds the screen. |
| `crates/paapeos-web/src/routes.rs` | `page_path`, the page route and the `/api/v1/<module>` route. |
| `crates/paapeos-web/src/controllers/pages.rs`, `controllers/api.rs` | The handlers. |
| `crates/paapeos-web/src/mcp.rs` | A tool and its arm in the dispatcher. |
| `crates/paapeos-web/src/icons.rs` | The navigation icon. |
| `crates/paapeos-web/src/context.rs` | A section of the context for agents. |
| `crates/paapeos-cli/src/args.rs` | A command and its `Module`. |
| `locales/*.toml` | `nav.<module>` and every text of the screen. |
| `docs/reference/api.md`, `mcp.md`, `cli.md`, `cli-tui-parity.md` | Rows that tests check. |

Run `cargo build --workspace` after adding the variant and follow the
errors. Since 0.10 a section needs no code: declare it in `[[sections]]`
([ADR 16](../adr/0016-sections-as-data.md)). A module of its own still
does, because it has a use case and a screen.

## Next

- [Blocks reference](../reference/blocks.md): every block and cell you can
  build.
- [Widgets and apps](../explanation/widgets-and-apps.md): the levels a widget
  can reach, now and in 0.10.
- [App manifest](../reference/app-manifest.md): the 0.10 format that places
  this same adapter as an installed app, in
  [`examples/widgets/rss-reader/paapeos-app.toml`](../../examples/widgets/rss-reader/paapeos-app.toml).
