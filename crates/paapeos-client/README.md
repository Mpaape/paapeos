# paapeos-client

A typed Rust client for a paapeOS server: the JSON API under `/api/v1/` and
the Model Context Protocol endpoint at `/mcp`.

## Place in the architecture

`paapeos-client` is the other end of `paapeos-web`. Answers are read into the
same types the server writes them from (`paapeos-core` and `paapeos-app`), so
a field that changes on one side breaks the build on the other. Each method
also has a raw form, `Client::get_json`, for callers that want the JSON
exactly as sent (the command line's `--json`).

```text
paapeos (CLI/TUI) ──> paapeos-client ──HTTP──> paaped (paapeos-web)
```

The client talks HTTP with [rustls](https://docs.rs/rustls) and the Mozilla
root certificates; an extra certificate authority (an internal CA) can be
added with `ClientConfig::extra_ca_pem`. It never follows a redirect, so the
bearer token is only ever sent to the configured server.

## Example

```rust,no_run
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::model::Module;

#[tokio::main]
async fn main() -> Result<(), ClientError> {
    let config = ClientConfig::new("https://paapeos.homelab.example")?
        .with_token("paapeos_0123456789abcdef");
    let client = Client::new(config)?;
    let overview = client.overview().await?;
    println!("{:?}", overview.health);
    let screen = client.screen(Module::Infra).await?;
    println!("{} blocks", screen.blocks.len());
    Ok(())
}
```

Every route the client calls is listed in
[the API reference](../../docs/reference/api.md).
