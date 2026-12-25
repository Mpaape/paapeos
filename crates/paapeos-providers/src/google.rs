//! Google as the identity provider (ADR 84): the button it asks for on a page
//! of signing in. Everything else is the same as for any other provider, in
//! [`crate::oidc`].
//!
//! The rules are at <https://developers.google.com/identity/branding-guidelines>
//! (read on 2026-12-23): the light theme, the G of the official package, and
//! the letter of its own button. `google-sans.woff2` holds the letters of the
//! three sentences alone, under the SIL Open Font License 1.1.

use paapeos_core::identity::ProviderButton;

/// The issuer of Google's ID tokens, from its published metadata.
pub const ISSUER: &str = "https://accounts.google.com";

/// The button of `issuer`, when it is Google.
#[must_use]
pub fn button(issuer: &str) -> Option<ProviderButton> {
    (issuer.trim_end_matches('/') == ISSUER).then_some(ProviderButton {
        name: "Google",
        mark: include_bytes!("google/g.png"),
        font: include_bytes!("google/google-sans.woff2"),
        font_licence: include_str!("google/google-sans-OFL.txt"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_google_has_googles_button() {
        assert_eq!(button(ISSUER).unwrap().name, "Google");
        assert!(button("https://accounts.google.com/").is_some());
        for other in [
            "https://id.example.org",
            "https://accounts.google.com.example.org",
            "http://accounts.google.com",
        ] {
            assert!(button(other).is_none(), "{other}");
        }
    }
}
