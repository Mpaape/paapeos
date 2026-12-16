# paapeos-web

The inbound HTTP adapter of paapeOS: the web interface, the JSON API under
`/api/v1/` and the Model Context Protocol endpoint at `/mcp`, on
[axum](https://docs.rs/axum).

## Place in the architecture

```text
browser, paapeos CLI/TUI, agents ──> paapeos-web ──> paapeos-app ──> paapeos-core
```

`paapeos-web` turns HTTP requests into calls to `paapeos_app::Service` and
the answers into HTML, JSON or MCP results. It holds no business logic.

- **One route catalog.** Every route is declared once, in `routes::catalog`,
  with its method, path, kind (page, API, MCP, system), access level (public,
  read, act) and a one-line summary. The router is built from it,
  `/api/v1/routes` serves it, the context for agents lists it, and a test
  checks that [the API reference](../../docs/reference/api.md) names every
  entry.
- **Server-rendered pages.** Pages are plain HTML and CSS, rendered with
  maud. No page knows a module's content: the kernel builds each screen as
  generic blocks and one renderer draws them; `/api/v1/ui/{module}` hands the
  same blocks to any other front end. The only scripts are the service worker
  of the installable app ([ADR 5](../../docs/adr/0005-installable-app-and-service-worker.md))
  and the few lines that show copy buttons ([ADR 11](../../docs/adr/0011-copy-buttons.md)).
- **Access.** `auth` reads `[auth]`: open or token mode, hashed API tokens
  with a role (viewer or operator), and sign-in sessions for browsers.
- **Security headers** on every answer: a content security policy without
  inline script or style, `nosniff`, `no-store` and a referrer policy.

## Example

```rust,no_run
use paapeos_app::{Providers, Service};
use paapeos_core::config::Config;
use paapeos_core::presentation::i18n::I18n;
use paapeos_web::auth::Auth;
use paapeos_web::{router, AppState, ServerSettings};
use std::sync::Arc;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let state = AppState {
        service: Arc::new(Service::new(Providers::default(), Vec::new(), Duration::from_secs(3))),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::default(),
        i18n: I18n::load()?,
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: env!("CARGO_PKG_VERSION"),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    axum::serve(listener, router(state)).await?;
    Ok(())
}
```

The routes are listed in [the API reference](../../docs/reference/api.md) and
the MCP tools in [the MCP reference](../../docs/reference/mcp.md).
