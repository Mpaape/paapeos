//! The Studio (ADR 29): where a person creates things with the lab's
//! machines. Four parts, each a product-neutral domain with its own port or
//! its own use of the machine pool:
//!
//! - [`photos`]: each person's own photo library, read only and private;
//! - images: generating images from a prompt;
//! - videos: transcoding, cutting and thumbnails, run as pool tasks;
//! - game projects: builds run as pool tasks.
//!
//! A declared section whose id is [`SECTION`] shows the Studio first; the
//! data is reachable from the API, the command line, the terminal interface
//! and MCP whether or not the section is declared.

pub mod photos;

/// The id of the declared section that shows the Studio.
pub const SECTION: &str = "studio";
