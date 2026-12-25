//! Routes the server needs for itself: the liveness probe, the files of the
//! interface (stylesheet, icons, the script that installs the service
//! worker), the service worker and the web app manifest.

use crate::Shared;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};

const STYLESHEET: &str = include_str!("../../assets/app.css");
/// Installs the service worker; the only script a page loads (ADR 5).
const INSTALLER: &str = include_str!("../../assets/pwa.js");
/// The service worker. `{version}` is replaced by the server's version, so
/// a new release installs a new worker and drops the old copies.
const SERVICE_WORKER: &str = include_str!("../../assets/sw.js");

/// One file of the interface: its name, type and bytes.
struct Asset {
    name: &'static str,
    content_type: &'static str,
    bytes: &'static [u8],
}

const ASSETS: &[Asset] = &[
    Asset {
        name: "app.css",
        content_type: "text/css; charset=utf-8",
        bytes: STYLESHEET.as_bytes(),
    },
    Asset {
        name: "pwa.js",
        content_type: "text/javascript; charset=utf-8",
        bytes: INSTALLER.as_bytes(),
    },
    // The pages of signing in (ADR 86).
    Asset {
        name: "gate.css",
        content_type: "text/css; charset=utf-8",
        bytes: include_bytes!("../../assets/gate.css"),
    },
    Asset {
        name: "gate.js",
        content_type: "text/javascript; charset=utf-8",
        bytes: include_bytes!("../../assets/gate.js"),
    },
    // Archivo, under the SIL Open Font License: the television's copy.
    Asset {
        name: "archivo.woff2",
        content_type: "font/woff2",
        bytes: include_bytes!("../../../paapeos-tv/app/archivo.woff2"),
    },
    Asset {
        name: "archivo-OFL.txt",
        content_type: "text/plain; charset=utf-8",
        bytes: include_bytes!("../../../paapeos-tv/app/archivo-OFL.txt"),
    },
    // What is lit in a figure (ADR 88), cut from the approved picture.
    Asset {
        name: "moon.webp",
        content_type: "image/webp",
        bytes: include_bytes!("../../assets/shell/moon.webp"),
    },
    Asset {
        name: "icon.svg",
        content_type: "image/svg+xml",
        bytes: crate::icons::LOGO.as_bytes(),
    },
    // How the sign-in of an application stands (ADR 85): the ring is the
    // sign-in, the disc the application, the line the way in.
    Asset {
        name: "sign-in-required.svg",
        content_type: "image/svg+xml",
        bytes: include_bytes!("../../assets/sign-in-required.svg"),
    },
    Asset {
        name: "sign-in-beside.svg",
        content_type: "image/svg+xml",
        bytes: include_bytes!("../../assets/sign-in-beside.svg"),
    },
    Asset {
        name: "sign-in-unknown.svg",
        content_type: "image/svg+xml",
        bytes: include_bytes!("../../assets/sign-in-unknown.svg"),
    },
    Asset {
        name: "icon-maskable.svg",
        content_type: "image/svg+xml",
        bytes: crate::icons::LOGO_MASKABLE.as_bytes(),
    },
    Asset {
        name: "icon-192.png",
        content_type: "image/png",
        bytes: include_bytes!("../../assets/icon-192.png"),
    },
    Asset {
        name: "icon-512.png",
        content_type: "image/png",
        bytes: include_bytes!("../../assets/icon-512.png"),
    },
    Asset {
        name: "icon-maskable-512.png",
        content_type: "image/png",
        bytes: include_bytes!("../../assets/icon-maskable-512.png"),
    },
    Asset {
        name: "apple-touch-icon.png",
        content_type: "image/png",
        bytes: include_bytes!("../../assets/apple-touch-icon.png"),
    },
];

/// `GET /shell/wallpapers/night-city.webp`: the city behind the pages of who
/// is not in yet, whether or not the shell is on.
pub(crate) async fn night_city() -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/webp"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../../assets/night-city.webp").as_slice(),
    )
        .into_response()
}

pub(crate) async fn healthz() -> &'static str {
    "ok"
}

/// A file of the interface. Pages ask for them with `?v=<version>`, so they
/// can be kept for a day. The type is kept for a year: a new one gets a new
/// name.
pub(crate) async fn asset(Path(name): Path<String>) -> Response {
    match ASSETS.iter().find(|asset| asset.name == name) {
        Some(asset) => (
            [
                (header::CONTENT_TYPE, asset.content_type),
                (
                    header::CACHE_CONTROL,
                    if asset.content_type == "font/woff2" {
                        "public, max-age=31536000, immutable"
                    } else {
                        "public, max-age=86400"
                    },
                ),
            ],
            asset.bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A television page file from the explicitly configured `PAAPEOS_TV_ASSETS`
/// directory. Only the files the page loads are reachable here.
pub(crate) async fn tv_asset(Path(name): Path<String>) -> Response {
    use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE};
    use std::path::Path;

    let (file, kind) = match name.as_str() {
        "index.html" => ("index.html", "text/html; charset=utf-8"),
        "archivo.woff2" => ("archivo.woff2", "font/woff2"),
        "night-city.png" => ("night-city.png", "image/png"),
        "tv.css" => ("tv.css", "text/css; charset=utf-8"),
        "paapeos_tv.js" => ("paapeos_tv.js", "text/javascript; charset=utf-8"),
        "paapeos_tv_bg.wasm" => ("paapeos_tv_bg.wasm", "application/wasm"),
        "tv-bootstrap.js" => ("tv-bootstrap.js", "text/javascript; charset=utf-8"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let Some(root) = std::env::var_os("PAAPEOS_TV_ASSETS") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let root = Path::new(&root);
    let Ok(root) = root.canonicalize() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(path) = root.join(file).canonicalize() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !path.starts_with(&root) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut response = bytes.into_response();
    response
        .headers_mut()
        .insert(CONTENT_TYPE, axum::http::HeaderValue::from_static(kind));
    response.headers_mut().insert(CONTENT_SECURITY_POLICY, axum::http::HeaderValue::from_static(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; img-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"
    ));
    response
}

pub(crate) async fn tv_index() -> Response {
    tv_asset(Path("index.html".to_owned())).await
}

/// The service worker, at the root so that its scope is the whole site.
/// Browsers must check it for updates on every visit.
pub(crate) async fn service_worker(State(state): State<Shared>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        SERVICE_WORKER.replace("{version}", state.version),
    )
        .into_response()
}

/// The web app manifest: what a phone needs to install paapeOS as an app.
pub(crate) async fn manifest(State(state): State<Shared>) -> Response {
    let title = state.server.title.as_str();
    let short: String = title.chars().take(12).collect();
    let i18n = &state.i18n;
    let lang = state.server.default_lang;
    let shortcut = |module: paapeos_core::model::Module| {
        use paapeos_core::presentation::i18n::TextKey;
        serde_json::json!({
            "name": i18n.t(lang, module.text_key()),
            "url": crate::routes::page_path(module),
            "icons": [{ "src": "/assets/icon-192.png", "sizes": "192x192", "type": "image/png" }],
        })
    };
    let shell = state.server.shell;
    // The shortcuts are pages of the operator, and the manifest is the same
    // file for everybody: with the shell on there are none.
    let shortcuts: Vec<serde_json::Value> = if shell {
        Vec::new()
    } else {
        use paapeos_core::model::Module;
        [Module::Infra, Module::Monitoring, Module::Apps]
            .map(shortcut)
            .to_vec()
    };
    // The ground of the server's theme, so an installed home opens in it.
    let ground = crate::shell::Look::of(
        &paapeos_core::shell::prefs::Prefs::default(),
        crate::shell::server_theme(&state),
    )
    .day
    .1
    .to_string();
    let manifest = serde_json::json!({
        "id": "/",
        "name": title,
        "short_name": short,
        "description": i18n.t(lang, "app.description"),
        "lang": lang.code(),
        "start_url": if shell { "/shell" } else { "/" },
        "scope": "/",
        "display": "standalone",
        "orientation": "any",
        "background_color": ground,
        "theme_color": ground,
        "categories": ["utilities", "productivity"],
        "icons": [
            { "src": "/assets/icon.svg", "sizes": "any", "type": "image/svg+xml", "purpose": "any" },
            { "src": "/assets/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any" },
            { "src": "/assets/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any" },
            { "src": "/assets/icon-maskable-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable" },
        ],
        "shortcuts": shortcuts,
    });
    (
        [
            (header::CONTENT_TYPE, "application/manifest+json"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        manifest.to_string(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_worker_names_every_file_it_keeps() {
        for name in ["/offline", "/assets/app.css", "/assets/icon.svg"] {
            assert!(SERVICE_WORKER.contains(name), "{name}");
        }
        assert!(SERVICE_WORKER.contains("{version}"));
    }

    /// The worker keeps the files it names at install and nothing else: no
    /// page, no JSON and no answer that could carry a session's secret
    /// (ADR 5, ADR 12).
    #[test]
    fn the_service_worker_keeps_no_page_and_no_data() {
        let start = SERVICE_WORKER
            .find("const FILES = [")
            .expect("a list of files");
        let end = start + SERVICE_WORKER[start..].find("];").expect("its end");
        let files: Vec<&str> = SERVICE_WORKER[start..end]
            .lines()
            .skip(1)
            .map(|line| line.trim().trim_end_matches(',').trim_matches('"'))
            .filter(|line| !line.is_empty())
            .collect();
        assert!(!files.is_empty());
        for file in &files {
            assert!(
                // The picture behind the offline page is the same for all.
                ["/offline", "/shell/wallpapers/night-city.webp"].contains(file)
                    || file.starts_with("/assets/"),
                "the worker keeps {file}"
            );
        }
        // Only `addAll(FILES)` at install writes to the cache.
        assert_eq!(SERVICE_WORKER.matches(".addAll(").count(), 1);
        for writer in [
            ".put(",
            ".add(",
            "theme.css",
            "/api/",
            "/login",
            "/device",
            "/sessions",
        ] {
            assert!(!SERVICE_WORKER.contains(writer), "{writer}");
        }
    }

    #[test]
    fn every_asset_is_served_with_a_type() {
        for asset in ASSETS {
            assert!(!asset.bytes.is_empty(), "{}", asset.name);
            assert!(!asset.content_type.is_empty());
        }
        let png = ASSETS
            .iter()
            .find(|asset| asset.name == "icon-512.png")
            .unwrap();
        assert!(png.bytes.starts_with(b"\x89PNG"));
    }
}
