//! The reference pages of paapeOS (`docs/reference/*.md`), compiled in.
//!
//! The list is made at build time from the directory, so every page of
//! the reference is here and nothing else is. A page's slug is its file
//! name without `.md`.
//!
//! # Examples
//!
//! ```
//! let page = paapeos_docs::page("compatibility").expect("compiled in");
//! assert_eq!(page.title, "Compatibility: the public contract");
//! assert!(paapeos_docs::page("../secrets").is_none());
//! ```

/// One page of the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The file name without `.md`, such as `app-manifest`.
    pub slug: &'static str,
    /// The text of its first heading.
    pub title: &'static str,
    /// The whole page, as Markdown.
    pub text: &'static str,
}

/// Every page, sorted by slug.
pub static PAGES: &[Page] = include!(concat!(env!("OUT_DIR"), "/pages.rs"));

/// The page with `slug`, if the reference has one.
#[must_use]
pub fn page(slug: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| page.slug == slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_of_the_reference_is_compiled_in() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/reference");
        let on_disk = std::fs::read_dir(dir)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "md")
            })
            .count();
        assert_eq!(PAGES.len(), on_disk);
        for name in ["api", "blocks", "compatibility", "app-manifest", "mcp"] {
            assert!(page(name).is_some(), "{name} is missing");
        }
    }

    /// Every `.rs` file under `dir`, one after the other.
    fn sources(dir: &std::path::Path, into: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }

    #[test]
    fn every_test_the_security_page_names_exists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let page = std::fs::read_to_string(root.join("docs/explanation/security.md")).unwrap();
        let (_, table) = page.split_once("### Signing in, rule by rule").unwrap();
        let mut code = String::new();
        sources(&root.join("crates"), &mut code);
        let mut named = 0;
        for row in table.lines().filter(|line| line.starts_with("| ")).skip(1) {
            let tests = row.rsplit(" | ").next().unwrap();
            for test in tests.split('`').skip(1).step_by(2) {
                assert!(code.contains(&format!("fn {test}(")), "no test {test}");
                named += 1;
            }
        }
        assert!(named > 60, "{named}");
    }

    #[test]
    fn pages_are_sorted_and_titled() {
        assert!(PAGES.windows(2).all(|pair| pair[0].slug < pair[1].slug));
        assert!(PAGES.iter().all(|page| !page.title.is_empty()));
    }
}
