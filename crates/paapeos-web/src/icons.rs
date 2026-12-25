//! Icons drawn inline as SVG: one per module and a few for the interface.
//! They are this project's own simple line drawings on a 24 × 24 grid, so
//! nothing is fetched from elsewhere and no font of icons is needed.
//!
//! Every icon is decorative (`aria-hidden`): the text next to it names it.

use maud::{html, Html};
use paapeos_core::model::Module;

/// The paapeOS mark: the letter of the wordmark, with its split, in front of
/// the moon. Every other file of the icon is made from it by `paapeos-icons`
/// (`crates/paapeos-release`).
pub(crate) const LOGO: &str = include_str!("../assets/icon.svg");
/// The same mark with a full-bleed background, for launchers that crop icons.
pub(crate) const LOGO_MASKABLE: &str = include_str!("../assets/icon-maskable.svg");

/// The inside of a 24 × 24 line icon.
fn shape(name: &str) -> &'static str {
    match name {
        "overview" => {
            r#"<path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"/>"#
        }
        "apps" => {
            r#"<rect x="3" y="3" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="2"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="2"/>"#
        }
        "media" => {
            r#"<rect x="2.5" y="4.5" width="19" height="15" rx="3"/><path d="m10 9 5 3-5 3z"/>"#
        }
        "code" => r#"<path d="m8 7-5 5 5 5M16 7l5 5-5 5M13.5 5l-3 14"/>"#,
        "agents" => {
            r#"<rect x="4" y="8" width="16" height="12" rx="3"/><path d="M12 8V4M9 13.5v1M15 13.5v1M2 13v3M22 13v3"/><circle cx="12" cy="3.5" r="1"/>"#
        }
        "network" => {
            r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.6 3.7 5.6 3.7 9s-1.2 6.4-3.7 9c-2.5-2.6-3.7-5.6-3.7-9S9.5 5.6 12 3z"/>"#
        }
        "networking" => {
            r#"<path d="M2.5 13h4l2.5-6 4.5 11 2.5-5h5.5"/><path d="M4 20h16M4 4h16"/>"#
        }
        "security" => {
            r#"<path d="M12 2.8 4.5 5.6v5.8c0 4.6 3.1 8.5 7.5 9.8 4.4-1.3 7.5-5.2 7.5-9.8V5.6z"/><path d="m8.8 12 2.2 2.2 4.2-4.4"/>"#
        }
        "infra" => {
            r#"<rect x="3" y="3.5" width="18" height="7" rx="2"/><rect x="3" y="13.5" width="18" height="7" rx="2"/><path d="M7 7h.01M7 17h.01M11 7h6M11 17h6"/>"#
        }
        "storage" => {
            r#"<ellipse cx="12" cy="5.5" rx="8" ry="2.5"/><path d="M4 5.5v13c0 1.4 3.6 2.5 8 2.5s8-1.1 8-2.5v-13M4 12c0 1.4 3.6 2.5 8 2.5s8-1.1 8-2.5"/>"#
        }
        "monitoring" => r#"<path d="M2.5 12.5h4l2.5-6 4.5 12 2.5-6h5.5"/>"#,
        "ml" => {
            r#"<rect x="6" y="6" width="12" height="12" rx="2"/><path d="M9.5 9.5h5v5h-5zM9 2.5V6M15 2.5V6M9 18v3.5M15 18v3.5M2.5 9H6M2.5 15H6M18 9h3.5M18 15h3.5"/>"#
        }
        "vault" => {
            r#"<rect x="4" y="10.5" width="16" height="10.5" rx="2.5"/><path d="M8 10.5V7a4 4 0 0 1 8 0v3.5M12 14.5v2.5"/>"#
        }
        "services" => {
            r#"<path d="m12 2.8 8.5 4.6v9.2L12 21.2l-8.5-4.6V7.4z"/><path d="M3.5 7.4 12 12l8.5-4.6M12 12v9.2"/>"#
        }
        "pool" => {
            r#"<rect x="3" y="3" width="7" height="5" rx="1.5"/><rect x="14" y="3" width="7" height="5" rx="1.5"/><rect x="8.5" y="16" width="7" height="5" rx="1.5"/><path d="M6.5 8v3.5h11V8M12 11.5V16"/>"#
        }
        "more" => {
            r#"<circle cx="5.5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="18.5" cy="12" r="1.6"/>"#
        }
        "copy" => {
            r#"<rect x="8.5" y="8.5" width="12" height="12" rx="2"/><path d="M15.5 8.5V5.5a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3"/>"#
        }
        "share" => {
            r#"<path d="M12 15V4m-4 4 4-4 4 4M5 13v6a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 19v-6"/>"#
        }
        "phone" => r#"<rect x="7" y="2.5" width="10" height="19" rx="2.2"/><path d="M11 18.3h2"/>"#,
        "screen" => {
            r#"<rect x="3" y="4" width="18" height="12" rx="1.6"/><path d="M8.5 20.5h7M12 16v4.5"/>"#
        }
        "play" => r#"<path d="M7.5 4.5v15l12-7.5z"/>"#,
        "stop" => r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "covered" => {
            r#"<path d="M3 3l18 18M10.6 6.2A9.8 9.8 0 0 1 12 6c5 0 8.5 4 9.5 6a13 13 0 0 1-2.9 3.6M6.5 7.6A13 13 0 0 0 2.5 12c1 2 4.5 6 9.5 6a9.6 9.6 0 0 0 4.3-1M9.9 9.9a3 3 0 0 0 4.2 4.2"/>"#
        }
        "close" => r#"<path d="M6 6l12 12M18 6 6 18"/>"#,
        "sun" => {
            r#"<circle cx="12" cy="12" r="4"/><path d="M12 2.5v2M12 19.5v2M4.6 4.6l1.4 1.4M18 18l1.4 1.4M2.5 12h2M19.5 12h2M4.6 19.4 6 18M18 6l1.4-1.4"/>"#
        }
        "moon" => r#"<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/>"#,
        "auto" => {
            r#"<circle cx="12" cy="12" r="9"/><path d="M12 3v18" /><path d="M12 3a9 9 0 0 1 0 18z" class="solid"/>"#
        }
        "globe" => {
            r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.6 3.7 5.6 3.7 9s-1.2 6.4-3.7 9c-2.5-2.6-3.7-5.6-3.7-9S9.5 5.6 12 3z"/>"#
        }
        "refresh" => {
            r#"<path d="M20 11a8 8 0 0 0-14.3-4.3L3.5 9M3.5 4v5h5M4 13a8 8 0 0 0 14.3 4.3l2.2-2.3M20.5 20v-5h-5"/>"#
        }
        "pause" => {
            r#"<rect x="6" y="5" width="4" height="14" rx="1"/><rect x="14" y="5" width="4" height="14" rx="1"/>"#
        }
        "user" => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21c.8-4 4-6 8-6s7.2 2 8 6"/>"#,
        "key" => {
            r#"<circle cx="8" cy="15" r="4.5"/><path d="m11.2 11.8 8.3-8.3M16.5 6.5l2.5 2.5M14 9l2 2"/>"#
        }
        "eye" => {
            r#"<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3"/>"#
        }
        "alert" => {
            r#"<path d="M10.3 4.2 2.6 17.6A2 2 0 0 0 4.3 20.6h15.4a2 2 0 0 0 1.7-3L13.7 4.2a2 2 0 0 0-3.4 0z"/><path d="M12 9.5v4M12 17h.01"/>"#
        }
        "download" => r#"<path d="M12 3.5v11M7.5 10l4.5 4.5 4.5-4.5M4 19.5h16"/>"#,
        "outside" => {
            r#"<path d="M9 6H6a1.5 1.5 0 0 0-1.5 1.5V18A1.5 1.5 0 0 0 6 19.5h10.5A1.5 1.5 0 0 0 18 18v-3M13 4.5h6.5V11M19 5l-8 8"/>"#
        }
        "check" => r#"<circle cx="12" cy="12" r="9"/><path d="m8 12.3 2.7 2.7L16.5 9"/>"#,
        "done" => r#"<path d="m5 12.5 4.6 4.6L19 7.5"/>"#,
        "forward" => r#"<path d="m9 5 7 7-7 7"/>"#,
        "shield" => r#"<path d="M12 3.5 5 6v5.5c0 4.3 2.8 7.3 7 9 4.2-1.7 7-4.7 7-9V6z"/>"#,
        "tv" => r#"<rect x="2.5" y="5" width="19" height="12.5" rx="1.6"/><path d="M7 21h10"/>"#,
        "plug" => r#"<path d="M9 2.5v5M15 2.5v5M6 7.5h12v4a6 6 0 0 1-12 0zM12 17.5v4"/>"#,
        "bell" => r#"<path d="M6 16.5V11a6 6 0 0 1 12 0v5.5l1.6 2H4.4zM10 21h4"/>"#,
        "inbox" => {
            r#"<path d="M3 13.5 5.5 5h13l2.5 8.5V19a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 19z"/><path d="M3 13.5h5l1.5 2.5h5l1.5-2.5h5"/>"#
        }
        "offline" => {
            r#"<path d="M2 8.8A16 16 0 0 1 8.4 5.2M12 5a16 16 0 0 1 10 3.8M5.2 12.4a11 11 0 0 1 5-2.6M15.5 10.5a11 11 0 0 1 3.3 1.9M8.6 15.8a6 6 0 0 1 6.8 0M12 19.5h.01M3 3l18 18"/>"#
        }
        "compass" => r#"<circle cx="12" cy="12" r="9"/><path d="m15.5 8.5-2 5-5 2 2-5z"/>"#,
        "restart" => r#"<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7"/>"#,
        "logout" => {
            r#"<path d="M15 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3M10 16l-4-4 4-4M6 12h10"/>"#
        }
        "devices" => {
            r#"<rect x="3" y="4" width="13" height="10" rx="1.5"/><path d="M6 18h7"/><rect x="16" y="9" width="5" height="11" rx="1.2"/>"#
        }
        "projects" => {
            r#"<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M7 9h5M7 15h2"/><circle cx="15.5" cy="9" r="1.6"/><circle cx="12.5" cy="15" r="1.6"/>"#
        }
        "updates" => {
            r#"<circle cx="12" cy="12" r="9"/><path d="M12 7.5v8M8.5 12l3.5 3.5 3.5-3.5"/>"#
        }
        _ => r#"<circle cx="12" cy="12" r="3"/>"#,
    }
}

/// A decorative line icon.
pub(crate) fn icon(name: &str) -> Html {
    html! {
        svg class="icon" viewBox="0 0 24 24" width="24" height="24" aria-hidden="true" focusable="false"
            fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" {
            (Html::from_already_escaped_const(shape(name)))
        }
    }
}

/// The icon of a module.
pub(crate) fn module(module: Module) -> Html {
    icon(module.slug())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_has_its_own_icon() {
        let fallback = shape("no such icon");
        for module in Module::ALL {
            assert_ne!(shape(module.slug()), fallback, "{}", module.slug());
        }
    }

    #[test]
    fn icons_carry_no_style_and_are_hidden_from_screen_readers() {
        let html = icon("vault").into_string();
        assert!(html.contains("aria-hidden=\"true\""));
        assert!(!html.contains("style="));
        assert!(!LOGO.contains("style=") && !LOGO.contains("<script"));
    }
}
