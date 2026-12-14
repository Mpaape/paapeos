# 2. Server-rendered HTML, no client-side script

Date: 2026-12-13. Status: accepted, amended by [ADR 5](0005-installable-app-and-service-worker.md) (a service worker for the installable app).

## Context

The interface has to work on phones, desktops and TV browsers, and the project is Rust throughout. The options were a WebAssembly single-page app (Leptos, Yew) or HTML rendered by the server.

## Decision

Render HTML on the server with `maud`, style it with one embedded stylesheet, and ship no script. Expose the same data as JSON under `/api/v1/`.

## Consequences

- One binary, no asset pipeline, no WebAssembly toolchain in the build.
- Old and limited browsers (TVs) work.
- A strict content security policy with no script source is possible.
- Updates on screen come from a timed refresh, not live push. Native clients built later use the JSON API.
