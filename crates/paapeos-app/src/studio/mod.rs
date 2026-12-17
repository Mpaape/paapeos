//! The Studio's use cases (ADR 29): photos, images, videos and game
//! projects. Each part decides who may see or do what; the web layer, the
//! command line and MCP only pass on who is asking.

pub mod photos;
