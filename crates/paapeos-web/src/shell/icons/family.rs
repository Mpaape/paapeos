//! The drawings of the family of icons (one rounded shape of glass, a figure
//! of its own inside): each is made of layers on a grid of 64, over the plate
//! whose two colours are of the same name in `shell.css`.
//!
//! The classes are `f` the front, `b` what is behind it, translucent, `d` a
//! hole, `s` a line of light and `t` a line cut in the front.

/// The figure of a glyph's canonical name, for those of the family; any other
/// has its glyph, on the same plate.
#[allow(clippy::too_many_lines)]
pub(super) fn figure(canonical: &str) -> Option<&'static str> {
    Some(match canonical {
        "agents" => {
            r#"<path class="f" d="M29 13.5c1.7 10 6 14.3 16 16-10 1.7-14.3 6-16 16-1.7-10-6-14.3-16-16 10-1.7 14.3-6 16-16z"/><path class="b" d="M45.5 36.5c.9 4.5 2.5 6.1 7 7-4.5.9-6.1 2.5-7 7-.9-4.5-2.5-6.1-7-7 4.5-.9 6.1-2.5 7-7z"/>"#
        }
        "board" => {
            r#"<rect class="b" x="12.5" y="15" width="18" height="9.6" rx="3.2"/><rect class="f" x="12.5" y="27.2" width="18" height="9.6" rx="3.2"/><rect class="b" x="12.5" y="39.4" width="18" height="9.6" rx="3.2"/><rect class="b" x="33.5" y="15" width="18" height="14" rx="3.8"/><rect class="f" x="33.5" y="33.5" width="18" height="14" rx="3.8" transform="rotate(9 42.5 40.5)"/><path class="t" d="m38 40.6 3 3 5.6-6" transform="rotate(9 42.5 40.5)"/>"#
        }
        "code" => {
            r#"<rect class="f" x="12.5" y="16.5" width="39" height="31" rx="7.5"/><path class="t" d="m20.5 26.5 6.5 5.5-6.5 5.5M31.5 38.5h11"/>"#
        }
        "files" => {
            r#"<path class="b" d="M13.5 21.5a4.5 4.5 0 0 1 4.5-4.5h8.7a4.5 4.5 0 0 1 3.4 1.6l2 2.4H46a4.5 4.5 0 0 1 4.5 4.5V31h-37z"/><rect class="f" x="13.5" y="26" width="37" height="23" rx="5.5"/>"#
        }
        "finance" => {
            r#"<rect class="b" x="19" y="15.5" width="26" height="16" rx="4" transform="rotate(-9 32 24)"/><rect class="f" x="13.5" y="23" width="37" height="26" rx="6.5"/><path class="d" d="M50.5 31.5H42a4.5 4.5 0 0 0 0 9h8.5z"/><circle cx="42.3" cy="36" r="1.7" class="f"/>"#
        }
        "games" => {
            r#"<path class="f" d="M22.5 21.5h19a10.5 10.5 0 0 1 10.3 8.5l1.9 10a5.3 5.3 0 0 1-9.1 4.6L40.9 41H23.1l-3.7 3.6a5.3 5.3 0 0 1-9.1-4.6l1.9-10a10.5 10.5 0 0 1 10.3-8.5z"/><path class="t" d="M22.5 27.5v8M18.5 31.5h8"/><circle class="d" cx="40" cy="29" r="2.3"/><circle class="d" cx="45.3" cy="33.8" r="2.3"/>"#
        }
        "health" => {
            r#"<path class="f" d="M32 49.5C18.5 41.5 13.5 34 13.5 26.3a9.3 9.3 0 0 1 18.5-1.8 9.3 9.3 0 0 1 18.5 1.8C50.5 34 45.5 41.5 32 49.5z"/><path class="t" d="M19.5 32h6.3l3-6.2 5 11.4 3.2-5.2h7.5"/>"#
        }
        "history" => {
            r#"<circle class="b" cx="26" cy="27" r="12"/><circle class="f" cx="37" cy="37" r="12.5"/><path class="t" d="M37 30.5v7l4.5 3"/>"#
        }
        "infra" => {
            r#"<path class="s" opacity=".6" d="M24 13.5v7M32 13.5v7M40 13.5v7M24 43.5v7M32 43.5v7M40 43.5v7M13.5 24h7M13.5 32h7M13.5 40h7M43.5 24h7M43.5 32h7M43.5 40h7"/><rect class="f" x="18.5" y="18.5" width="27" height="27" rx="6"/><rect class="d" x="26" y="26" width="12" height="12" rx="3"/>"#
        }
        "interface" => {
            r#"<rect class="b" x="13.5" y="17.5" width="31" height="22" rx="4.5"/><path class="s" d="M10.5 43.5h30"/><rect class="f" x="36.5" y="23.5" width="15" height="26" rx="4.5"/><circle class="d" cx="44" cy="45" r="1.4"/>"#
        }
        "language" => {
            r#"<path class="b" d="M26.5 15.5h19.5a5.5 5.5 0 0 1 5.5 5.5v10.5a5.5 5.5 0 0 1-5.5 5.5h-1.5v6.2l-7.2-6.2h-10.8a5.5 5.5 0 0 1-5.5-5.5V21a5.5 5.5 0 0 1 5.5-5.5z"/><path class="f" d="M18 25.5h18a5.5 5.5 0 0 1 5.5 5.5v9a5.5 5.5 0 0 1-5.5 5.5h-8.3L20.5 51.7v-6.2H18a5.5 5.5 0 0 1-5.5-5.5v-9a5.5 5.5 0 0 1 5.5-5.5z"/><path class="t" d="M19.5 33h13M19.5 38.5h8"/>"#
        }
        "library" => {
            r#"<path class="f" d="M32 21c-4.2-3.5-9.8-4.5-17.5-4.1v27.6c7.7-.4 13.3.6 17.5 4.1 4.2-3.5 9.8-4.5 17.5-4.1V16.9c-7.7-.4-13.3.6-17.5 4.1z"/><path class="t" d="M32 21v27.6" opacity=".7"/>"#
        }
        "media" => {
            r#"<rect class="b" x="12.5" y="17.5" width="39" height="29" rx="8"/><path class="f" d="M27 24.3v15.4a1.7 1.7 0 0 0 2.6 1.5l12.8-7.7a1.7 1.7 0 0 0 0-3l-12.8-7.7a1.7 1.7 0 0 0-2.6 1.5z"/>"#
        }
        "messages" => {
            r#"<path class="f" d="M19 16.5h26a6.5 6.5 0 0 1 6.5 6.5v14a6.5 6.5 0 0 1-6.5 6.5H31.5l-9.5 7.3v-7.3h-3a6.5 6.5 0 0 1-6.5-6.5V23a6.5 6.5 0 0 1 6.5-6.5z"/><circle class="d" cx="24" cy="30" r="2.1"/><circle class="d" cx="32" cy="30" r="2.1"/><circle class="d" cx="40" cy="30" r="2.1"/>"#
        }
        "ml" => {
            r#"<path class="b" d="m32 31.5 18 8.3-18 8.3-18-8.3z" opacity=".7"/><path class="b" d="m32 23 18 8.3L32 39.6 14 31.3z"/><path class="f" d="m32 14.5 18 8.3-18 8.3-18-8.3z"/>"#
        }
        "monitoring" => {
            r#"<rect class="b" x="12.5" y="16" width="39" height="32" rx="8"/><path class="s" d="M17.5 33.5h6l4-9 7.5 16 4-7h7.5"/>"#
        }
        "network" => {
            r#"<path class="s" opacity=".62" d="M32 21 19.5 42.5M32 21l12.5 21.5M19.5 42.5h25"/><circle class="f" cx="32" cy="20.5" r="6.8"/><circle class="f" cx="19.5" cy="43" r="5.8"/><circle class="f" cx="44.5" cy="43" r="5.8"/>"#
        }
        "networking" => {
            r#"<path class="s" opacity=".62" d="M16 43.5a18.5 18.5 0 1 1 32 0"/><path class="f" d="M44.5 21.5 36 38.7a4.6 4.6 0 1 1-6.6-5z"/>"#
        }
        "news" => {
            r#"<path class="b" d="M43 24h5a4 4 0 0 1 4 4v15.5a5 5 0 0 1-10 0V25z"/><path class="f" d="M18 15h22a5 5 0 0 1 5 5v24a6 6 0 0 0 1.4 4.5H18a6 6 0 0 1-6-6V21a6 6 0 0 1 6-6z"/><path class="t" d="M19.5 24h18M19.5 32h18M19.5 40h10"/>"#
        }
        "packages" => {
            r#"<path class="f" d="M32 14.5 48.5 22.8v18.4L32 49.5l-16.5-8.3V22.8z"/><path class="t" d="M15.5 22.8 32 31.1l16.5-8.3M32 31.1v18.4" opacity=".8"/>"#
        }
        "people" => {
            r#"<circle class="b" cx="42" cy="24" r="6"/><path class="b" d="M38 46.5a10.5 10.5 0 0 1 14.5-9.7v7.7a2 2 0 0 1-2 2z"/><circle class="f" cx="26.5" cy="23.5" r="8"/><path class="f" d="M12.5 47.5a14 14 0 0 1 28 0 2 2 0 0 1-2 2h-24a2 2 0 0 1-2-2z"/>"#
        }
        "photos" => {
            r#"<rect class="f" x="12.5" y="16.5" width="39" height="31" rx="7.5"/><path class="d" d="m17.5 42.5 9.3-10.7 6.2 6.4 5-5.2 8.5 9.5z"/><circle class="d" cx="40.5" cy="25.5" r="3.2"/>"#
        }
        "pool" => {
            r#"<rect class="f" x="14.5" y="15.5" width="35" height="33" rx="7.5"/><path class="t" d="m20.8 26.5 3.2 3.2 5.4-6M34 27h10M21.5 38.5H44"/>"#
        }
        "projects" => {
            r#"<rect class="b" x="13" y="15.5" width="38" height="33" rx="7"/><rect class="f" x="17.5" y="20" width="8.3" height="19" rx="2.8"/><rect class="f" x="27.85" y="20" width="8.3" height="11.5" rx="2.8"/><rect class="f" x="38.2" y="20" width="8.3" height="24" rx="2.8"/>"#
        }
        "security" => {
            r#"<path class="f" d="M32 14 47.5 19.8v11.7c0 9.2-6.2 15.8-15.5 18.9-9.3-3.1-15.5-9.7-15.5-18.9V19.8z"/><path class="t" d="m24.8 32 5.2 5.2 9.7-10.4"/>"#
        }
        "settings" => {
            r#"<path class="s" opacity=".55" d="M15.5 22.5h33M15.5 32h33M15.5 41.5h33"/><circle class="f" cx="38.5" cy="22.5" r="5.3"/><circle class="f" cx="24" cy="32" r="5.3"/><circle class="f" cx="42" cy="41.5" r="5.3"/>"#
        }
        "shopping" => {
            r#"<path class="s" d="M23 26a9 9 0 0 1 18 0"/><path class="f" d="M17.6 25.5h28.8l2.2 19.4a4.5 4.5 0 0 1-4.5 5.1H19.9a4.5 4.5 0 0 1-4.5-5.1z"/><circle class="d" cx="25.5" cy="32" r="1.9"/><circle class="d" cx="38.5" cy="32" r="1.9"/>"#
        }
        "sign-out" => {
            r#"<path class="b" d="M31 15h13a6 6 0 0 1 6 6v22a6 6 0 0 1-6 6H31z"/><path class="s" d="M37.5 32H15M24 23l-9 9 9 9"/>"#
        }
        "smart-home" => {
            r#"<path class="b" d="M41 16.5h6v12l-6-5.5z"/><path class="f" d="M29.2 15.8a4.2 4.2 0 0 1 5.6 0l15 13.6a2.2 2.2 0 0 1-1.5 3.9H46v11.2a5 5 0 0 1-5 5H23a5 5 0 0 1-5-5V33.3h-2.3a2.2 2.2 0 0 1-1.5-3.9z"/><path class="d" d="M32 28.5a5.2 5.2 0 0 0-2.7 9.7v4.3h5.4v-4.3a5.2 5.2 0 0 0-2.7-9.7z"/>"#
        }
        "storage" => {
            r#"<rect class="f" x="14.5" y="16" width="35" height="9.6" rx="4.8"/><rect class="b" x="14.5" y="27.2" width="35" height="9.6" rx="4.8"/><rect class="f" x="14.5" y="38.4" width="35" height="9.6" rx="4.8"/><circle class="d" cx="43.5" cy="20.8" r="1.7"/><circle class="d" cx="43.5" cy="43.2" r="1.7"/>"#
        }
        "studio" => {
            r#"<path class="f" d="M32 14a18 18 0 0 0 0 36c3 0 4.5-1.9 4.5-4 0-2.8-2.2-3.4-2.2-5.5 0-1.9 1.5-3.2 3.4-3.2H42a8 8 0 0 0 8-8C50 20.5 42 14 32 14z"/><circle class="d" cx="22.5" cy="31" r="3"/><circle class="d" cx="27.5" cy="22.5" r="3"/><circle class="d" cx="37.5" cy="22" r="3"/>"#
        }
        "study" => {
            r#"<rect class="b" x="21" y="14.5" width="25" height="31" rx="5.5" transform="rotate(12 33 30)"/><rect class="f" x="16.5" y="19" width="27" height="31.5" rx="5.5" transform="rotate(-6 30 35)"/><path class="t" d="M22.5 30.5h14M23 37h9" transform="rotate(-6 30 35)"/>"#
        }
        "target" => {
            r#"<circle class="b" cx="30" cy="35" r="15.5"/><circle class="f" cx="30" cy="35" r="10"/><circle class="d" cx="30" cy="35" r="4.2"/><path class="s" d="M30 35 46.5 18.5M40.5 17.5h7v7"/>"#
        }
        "updates" => {
            r#"<path class="s" d="M46.5 32.5a14.5 14.5 0 1 1-4.8-11"/><path class="f" d="M47.5 15.5v10.3H37.2z"/><path class="s" d="M32 25.5v12.8m-5.2-5.2 5.2 5.2 5.2-5.2"/>"#
        }
        "vault" => {
            r#"<path class="s" d="M32 32h18.5v6.5M43.5 32v5"/><circle class="f" cx="24" cy="32" r="10"/><circle class="d" cx="24" cy="32" r="3.7"/>"#
        }
        _ => return None,
    })
}
