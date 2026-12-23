//! One request per worker, over a TLS connection to the configured server.
//! Trust and the origin are fixed when the operator packs the application. In
//! a package made for no server the origin is the one the page asks, which
//! somebody wrote on the television, and trust is the public authorities alone.

#[cfg(target_arch = "wasm32")]
mod worker;

#[cfg(any(target_arch = "wasm32", test))]
mod film;

#[cfg(any(target_arch = "wasm32", test))]
mod http;

#[cfg(any(target_arch = "wasm32", test))]
mod relay;
