//! The visual shell (ADR 27): a desktop and a phone drawn from the API,
//! at `/shell`, behind `[server] shell`, which is off by default so the
//! current interface stays as it is.
//!
//! The server draws what it can in Rust: the page itself, the theme as a
//! stylesheet of variables computed by the core, the wallpapers as SVG. The
//! browser script (`/shell/assets/shell.js`) only does what interaction
//! needs, and reads everything else from the API: sections, module screens
//! (`/api/v1/ui/{module}`), places (`/api/v1/ui/open`), commands
//! (`/api/v1/commands`), notifications and events.
//!
//! The only data the shell keeps of its own is each person's preferences
//! (their theme and the arrangement of their home screen), checked by the
//! core and kept by the server.

mod bar;
mod dials;
mod dock;
mod explorer;
pub(crate) mod figures;
mod folder;
mod glasses;
pub(crate) mod home;
pub(crate) mod icons;
mod launcher;
pub(crate) mod page;
mod state;
pub(crate) mod wallpapers;

use crate::auth::{Caller, Via};
use crate::controllers::second_factor::offered_first;
use crate::{AppState, Shared};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Json};
use maud::{html, Html};
use paapeos_core::model::{Module, Principal};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::palette::Rgb;
use paapeos_core::presentation::ui::{Screen, Target};
use paapeos_core::shell::launcher::{CodeTab, NetworkTab};
use paapeos_core::shell::prefs::{Prefs, PrefsError, SERVER_THEME};
use paapeos_core::shell::theme::{self, Base, Role, Theme, ThemeError, WallpaperName};
use serde::Deserialize;
use serde_json::{json, Map, Value};

/// Whether the shell is on.
pub(crate) fn enabled(state: &Shared) -> bool {
    state.server.shell
}

fn off() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "the visual shell is off: set shell = true in [server]" })),
    )
        .into_response()
}

fn refused(status: StatusCode, error: &str, code: &str, field: Option<&str>) -> Response {
    (
        status,
        Json(json!({ "error": error, "code": code, "field": field })),
    )
        .into_response()
}

fn theme_refused(error: &ThemeError) -> Response {
    refused(
        StatusCode::UNPROCESSABLE_ENTITY,
        &error.to_string(),
        error.code(),
        error.field(),
    )
}

fn prefs_refused(error: &PrefsError) -> Response {
    match error {
        PrefsError::Theme { error, .. } => theme_refused(error),
        other => refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            &other.to_string(),
            "prefs",
            None,
        ),
    }
}

/// The person calling, if it is one.
fn person(caller: &Caller) -> Option<&Principal> {
    caller.principal.as_ref().filter(|_| caller.is_person())
}

/// The id of the server's default theme: what every page starts from, and
/// the only one drawn before the sign-in (ADR 86).
pub(crate) fn server_theme(state: &AppState) -> &str {
    state.service.interface().default_theme()
}

/// The preferences as the API serves them: the document, and what its
/// `default` stands for.
fn told(prefs: &Prefs, server: &str) -> Value {
    let mut value = prefs.to_value();
    value["server_theme"] = json!(server);
    value
}

/// What a page says of its theme before any stylesheet arrives: the base
/// and the ground, by day and, when the device decides, by night.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) day: (Base, Rgb),
    pub(crate) night: Option<(Base, Rgb)>,
}

impl Look {
    fn ground(theme: &Theme) -> (Base, Rgb) {
        (theme.base, theme.colors.get(Role::Background))
    }

    /// The look of `prefs` on a server whose default theme is `server`.
    pub(crate) fn of(prefs: &Prefs, server: &str) -> Look {
        Look {
            day: Look::ground(&prefs.effective(server, false)),
            night: prefs
                .follows_device(server)
                .then(|| Look::ground(&prefs.effective(server, true))),
        }
    }

    /// The look of the built-in theme of a base.
    pub(crate) fn plain(base: Base) -> Look {
        Look {
            day: Look::ground(&theme::default_of(base)),
            night: None,
        }
    }

    /// The marks of a page's head: the colour scheme, and the colour of the
    /// browser's own bars.
    pub(crate) fn marks(self) -> Html {
        html! {
            @match self.night {
                Some(night) => {
                    meta name="color-scheme" content="light dark";
                    meta name="theme-color" media="(prefers-color-scheme: light)" content=(self.day.1);
                    meta name="theme-color" media="(prefers-color-scheme: dark)" content=(night.1);
                }
                None => {
                    meta name="color-scheme" content=(self.day.0.slug());
                    meta name="theme-color" content=(self.day.1);
                }
            }
        }
    }
}

/// The look of the pages `caller` reads: their theme, or the server's.
pub(crate) async fn look_of(state: &Shared, caller: &Caller) -> Look {
    let (prefs, _) = prefs_of(state, caller).await;
    Look::of(&prefs, server_theme(state))
}

/// What `caller` keeps; the defaults for nobody, or without a store.
pub(crate) async fn prefs_of(state: &Shared, caller: &Caller) -> (Prefs, bool) {
    let (Some(who), Some(shell)) = (person(caller), state.service.shell()) else {
        return (Prefs::default(), false);
    };
    let owner = paapeos_core::roster::state_key(&who.name, caller.generation);
    match shell.load(&owner).await {
        Ok(prefs) => (prefs, true),
        Err(_) => (Prefs::default(), false),
    }
}

/// `GET /api/v1/shell/prefs`: the caller's own preferences.
pub(crate) async fn get_prefs(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    if !enabled(&state) {
        return off();
    }
    let Some(who) = person(&caller) else {
        return refused(
            StatusCode::UNAUTHORIZED,
            "only a person who signed in keeps preferences",
            "nobody",
            None,
        );
    };
    let Some(shell) = state.service.shell() else {
        return Json(told(&Prefs::default(), server_theme(&state))).into_response();
    };
    let owner = paapeos_core::roster::state_key(&who.name, caller.generation);
    match shell.load(&owner).await {
        Ok(prefs) => Json(told(&prefs, server_theme(&state))).into_response(),
        Err(error) => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            &error.to_string(),
            "store",
            None,
        ),
    }
}

/// `GET /api/v1/menu`: the caller's menu (ADR 92): the places they are
/// shown, in few groups, as they arranged them. Every front end draws this,
/// so it is served whether or not the visual shell is on.
pub(crate) async fn get_menu(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = crate::lang_from(&headers, state.server.default_lang);
    let read = read_home(&state, &caller, lang).await;
    let name = |area: paapeos_core::shell::launcher::Area| {
        let key = format!("shell.area.{area}");
        state.i18n.t(lang, &key).to_string()
    };
    Json(home::menu::view(&read.home.menu, name)).into_response()
}

/// `PUT /api/v1/shell/prefs`: replaces the caller's preferences with the
/// document sent, read by the core as untrusted.
pub(crate) async fn put_prefs(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !enabled(&state) {
        return off();
    }
    let who = match crate::controllers::pool::person(&caller, &headers) {
        Ok(who) => who,
        Err(response) => return response,
    };
    let Some(shell) = state.service.shell() else {
        return refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "this server keeps no preferences",
            "store",
            None,
        );
    };
    let Ok(text) = std::str::from_utf8(&body) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "the preferences are not UTF-8",
            "prefs",
            None,
        );
    };
    let owner = paapeos_core::roster::state_key(&who.name, caller.generation);
    match shell.replace(&owner, text).await {
        Ok(prefs) => Json(told(&prefs, server_theme(&state))).into_response(),
        Err(paapeos_app::shell::ShellError::Invalid(error)) => prefs_refused(&error),
        Err(error) => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            &error.to_string(),
            "store",
            None,
        ),
    }
}

/// `GET /api/v1/shell/themes`: the built-in themes, the accents and the
/// wallpapers a person chooses from.
pub(crate) async fn themes(State(state): State<Shared>) -> Response {
    if !enabled(&state) {
        return off();
    }
    let built_in: Vec<Value> = theme::BUILT_IN_IDS
        .iter()
        .filter_map(|id| theme::builtin(id).map(|t| json!({ "id": id, "doc": t.to_value() })))
        .collect();
    let accents: Vec<Value> = theme::accents()
        .into_iter()
        .map(|(id, colour)| json!({ "id": id, "color": colour.to_string() }))
        .collect();
    let wallpapers: Vec<&str> = WallpaperName::ALL.iter().map(|w| w.slug()).collect();
    Json(json!({ "built_in": built_in, "accents": accents, "wallpapers": wallpapers }))
        .into_response()
}

#[derive(Deserialize)]
struct CheckRequest {
    /// A theme document; without it, the caller's own theme as drawn.
    #[serde(default)]
    theme: Option<Value>,
    /// With no `theme`: the night theme of `auto` rather than the day one.
    #[serde(default)]
    night: bool,
    #[serde(default)]
    accent: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    fix: bool,
}

/// A theme as JSON with what the editor shows of it: its style variables
/// and the contrast of each pair.
pub(crate) fn checked(theme: &Theme) -> Value {
    let variables: Map<String, Value> = theme
        .variables()
        .into_iter()
        .map(|(name, value)| (name.to_string(), Value::String(value)))
        .collect();
    let contrast: Vec<Value> = theme::measure(theme)
        .into_iter()
        .map(|m| {
            json!({
                "pair": pair_slug(m.pair),
                "ratio": (m.ratio * 100.0).round() / 100.0,
                "passes": m.passes(),
            })
        })
        .collect();
    json!({
        "theme": theme.to_value(),
        "variables": variables,
        "passes": theme::failures(theme).is_empty(),
        "contrast": contrast,
    })
}

pub(crate) fn pair_slug(pair: theme::Pair) -> &'static str {
    match pair {
        theme::Pair::Text => "text",
        theme::Pair::TextSecondary => "text_secondary",
        theme::Pair::AccentText => "accent_text",
        theme::Pair::OnAccent => "on_accent",
        theme::Pair::TextOnWallpaper => "text_on_wallpaper",
    }
}

/// `POST /api/v1/shell/themes/check`: reads a theme document as the core
/// does (or takes the caller's own theme, as drawn, when none is sent),
/// applies an accent or a base when asked (the four colours that go with an
/// accent come from it), fixes it when asked, and answers the theme with
/// its variables and contrast. Nothing is kept.
pub(crate) async fn check(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Response {
    if !enabled(&state) {
        return off();
    }
    if body.len() > theme::TEXT_MAX * 2 {
        return theme_refused(&ThemeError::TooLarge);
    }
    let request: CheckRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => return theme_refused(&ThemeError::NotJson),
    };
    let mut theme = match &request.theme {
        Some(doc) => match Theme::from_value(doc) {
            Ok(theme) => theme,
            Err(error) => return theme_refused(&error),
        },
        None => prefs_of(&state, &caller)
            .await
            .0
            .effective(server_theme(&state), request.night),
    };
    if let Some(base) = request.base.as_deref() {
        let base = match base {
            "light" => Base::Light,
            "dark" => Base::Dark,
            _ => {
                return theme_refused(&ThemeError::OneOf {
                    field: "base".into(),
                    allowed: "light, dark".into(),
                })
            }
        };
        theme::set_base(&mut theme, base);
    }
    if let Some(accent) = request.accent.as_deref() {
        match Rgb::parse(accent).filter(|_| accent.starts_with('#') && accent.len() == 7) {
            Some(colour) => theme::set_accent(&mut theme, colour),
            None => return theme_refused(&ThemeError::Colour("accent".into())),
        }
    }
    if request.fix {
        theme = theme::fix(&theme);
    }
    Json(checked(&theme)).into_response()
}

fn css_block(variables: Vec<(&'static str, String)>) -> String {
    let mut out = String::new();
    for (name, value) in variables {
        out.push_str(name);
        out.push(':');
        out.push_str(&value);
        out.push(';');
    }
    out
}

/// The rule that draws a page: `day`, and `night` when the device prefers
/// dark and decides.
fn root_rules(day: &str, night: Option<&str>) -> String {
    let mut out = format!(":root{{{day}}}\n");
    if let Some(night) = night {
        out.push_str(&format!(
            "@media (prefers-color-scheme: dark){{:root{{{night}}}}}\n"
        ));
    }
    out
}

/// The stylesheet of a person's theme: the variables of the theme they
/// chose, else of `server`, the server's default; and in `auto` those of
/// the night theme when the device prefers dark.
pub(crate) fn theme_css(prefs: &Prefs, server: &str) -> String {
    let drawn = |night| css_block(prefs.effective(server, night).variables());
    let night = prefs.follows_device(server).then(|| drawn(true));
    let mut out = root_rules(&drawn(false), night.as_deref());
    // The thumbnails of Settings: every theme the person may choose, as it
    // is, the server's, and the two of "Automatic".
    let mut thumbs: Vec<(String, Theme)> = theme::BUILT_IN_IDS
        .iter()
        .filter_map(|id| theme::builtin(id).map(|t| ((*id).to_string(), t)))
        .collect();
    thumbs.extend(prefs.themes.iter().map(|t| (t.id.clone(), t.theme.clone())));
    let unset = Prefs::default();
    for (id, name) in [
        (SERVER_THEME, unset.chosen(server, false)),
        ("default-night", unset.chosen(server, true)),
        ("auto", &prefs.auto_light),
        ("auto-night", &prefs.auto_dark),
    ] {
        if let Some(t) = prefs.theme_by_id(name) {
            thumbs.push((id.to_string(), t));
        }
    }
    for (id, t) in thumbs {
        out.push_str(&format!(".th-{id}{{{}}}\n", css_block(t.variables())));
    }
    out
}

/// `GET /shell/theme.css`: the caller's theme as style variables.
pub(crate) async fn theme_stylesheet(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    if !enabled(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (prefs, _) = prefs_of(&state, &caller).await;
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        theme_css(&prefs, server_theme(&state)),
    )
        .into_response()
}

#[derive(Deserialize)]
pub(crate) struct PageTheme {
    /// The reader of the classic pages asked for light or dark there.
    base: Option<String>,
}

/// `GET /theme.css`: the theme as the style variables of every page outside
/// the shell: the signed-in person's, and for anybody else the server's,
/// so a page before the sign-in tells nobody who uses the device (ADR 86).
pub(crate) async fn page_stylesheet(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(asked): Query<PageTheme>,
    headers: HeaderMap,
) -> Response {
    let css = match asked.base.as_deref().and_then(plain_base) {
        Some(base) => root_rules(&css_block(theme::default_of(base).page_variables()), None),
        None => {
            let (prefs, _) = prefs_of(&state, &caller).await;
            let server = server_theme(&state);
            let drawn = |night| css_block(prefs.effective(server, night).page_variables());
            let night = prefs.follows_device(server).then(|| drawn(true));
            root_rules(&drawn(false), night.as_deref())
        }
    };
    let etag = format!("\"{}\"", &crate::auth::hash_token(&css)[..32]);
    let kept = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|known| known.trim() == etag));
    let rules = [
        // One address for every person: only their browser keeps it, and
        // asks again each time.
        (header::CACHE_CONTROL, "private, no-cache".to_string()),
        (header::ETAG, etag),
        (header::CONTENT_TYPE, "text/css; charset=utf-8".to_string()),
    ];
    if kept {
        return (StatusCode::NOT_MODIFIED, rules).into_response();
    }
    (rules, css).into_response()
}

fn plain_base(text: &str) -> Option<Base> {
    [Base::Light, Base::Dark]
        .into_iter()
        .find(|base| base.slug() == text)
}

/// A built-in wallpaper, served only by its exact name, whether or not the
/// shell is on: the pages before the sign-in stand on one too.
pub(crate) async fn wallpaper(Path(file): Path<String>) -> Response {
    let painted: Option<(&str, &[u8])> = match file.as_str() {
        "night-city.png" => Some((
            "image/png",
            include_bytes!("../../../paapeos-tv/app/night-city.png").as_slice(),
        )),
        // The same picture in the light of the three other themes.
        "city-day.webp" => Some((
            "image/webp",
            include_bytes!("../../assets/shell/city-day.webp").as_slice(),
        )),
        "city-blue.webp" => Some((
            "image/webp",
            include_bytes!("../../assets/shell/city-blue.webp").as_slice(),
        )),
        "city-graphite.webp" => Some((
            "image/webp",
            include_bytes!("../../assets/shell/city-graphite.webp").as_slice(),
        )),
        _ => None,
    };
    if let Some((kind, picture)) = painted {
        return (
            [
                (header::CONTENT_TYPE, kind),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            picture,
        )
            .into_response();
    }
    match wallpapers::from_file(&file) {
        Some((name, dark)) => (
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            wallpapers::svg(name, dark),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const SCRIPT: &str = include_str!("../../assets/shell/shell.js");
const STYLESHEET: &str = include_str!("../../assets/shell/shell.css");
const LAUNCHER_SCRIPT: &str = include_str!("../../assets/shell/launcher.js");
const LAUNCHER_STYLESHEET: &str = include_str!("../../assets/shell/launcher.css");
const LENS_SCRIPT: &str = include_str!("../../assets/shell/lens.js");
const DESK_SCRIPT: &str = include_str!("../../assets/shell/desk.js");
const GLASS_STYLESHEET: &str = include_str!("../../assets/shell/glass.css");

/// Where the controls of glass are served: `GlassKit` as it was published (see
/// `assets/shell/glasskit/NOTICE.md`), kept by the browser until its version,
/// which is in the name, is another.
pub(crate) const GLASSKIT: &str = "/shell/assets/glasskit-1.50.0.css";
/// How long a browser keeps a file whose name changes with what it holds.
const FOR_GOOD: &str = "public, max-age=31536000, immutable";

/// A piece of the map of the lens (see `assets/shell/lens/LICENSE`): how far
/// each point of an edge or of a corner of the glass bends what is behind it.
fn lens(file: &str) -> Option<&'static [u8]> {
    Some(match file.strip_prefix("lens-")?.strip_suffix(".png")? {
        "corner-tl" => include_bytes!("../../assets/shell/lens/corner-tl.png").as_slice(),
        "corner-tr" => include_bytes!("../../assets/shell/lens/corner-tr.png").as_slice(),
        "corner-bl" => include_bytes!("../../assets/shell/lens/corner-bl.png").as_slice(),
        "corner-br" => include_bytes!("../../assets/shell/lens/corner-br.png").as_slice(),
        "edge-t" => include_bytes!("../../assets/shell/lens/edge-t.png").as_slice(),
        "edge-b" => include_bytes!("../../assets/shell/lens/edge-b.png").as_slice(),
        "edge-l" => include_bytes!("../../assets/shell/lens/edge-l.png").as_slice(),
        "edge-r" => include_bytes!("../../assets/shell/lens/edge-r.png").as_slice(),
        _ => return None,
    })
}

/// `GET /shell/assets/{file}`: the shell's scripts, its stylesheets, the icons
/// a row may name and the picture behind the launcher.
pub(crate) async fn asset(State(state): State<Shared>, Path(file): Path<String>) -> Response {
    if !enabled(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (kind, kept, body) = match file.as_str() {
        "shell.js" => (JS, "no-cache", SCRIPT.as_bytes()),
        "launcher.js" => (JS, "no-cache", LAUNCHER_SCRIPT.as_bytes()),
        "lens.js" => (JS, "no-cache", LENS_SCRIPT.as_bytes()),
        "desk.js" => (JS, "no-cache", DESK_SCRIPT.as_bytes()),
        "shell.css" => (CSS, "no-cache", STYLESHEET.as_bytes()),
        "launcher.css" => (CSS, "no-cache", LAUNCHER_STYLESHEET.as_bytes()),
        "glass.css" => (CSS, "no-cache", GLASS_STYLESHEET.as_bytes()),
        "glasskit-1.50.0.css" => (
            CSS,
            FOR_GOOD,
            include_bytes!("../../assets/shell/glasskit/glasskit.min.css").as_slice(),
        ),
        "icons.svg" => ("image/svg+xml", "no-cache", icons::sheet().as_bytes()),
        // The city of the approved picture, blurred beforehand: 1.5 kB, and
        // nothing for a telephone to blur.
        "city-soft.webp" => (
            "image/webp",
            FOR_GOOD,
            include_bytes!("../../assets/shell/city-soft.webp").as_slice(),
        ),
        "city-day-soft.webp" => (
            "image/webp",
            FOR_GOOD,
            include_bytes!("../../assets/shell/city-day-soft.webp").as_slice(),
        ),
        "city-blue-soft.webp" => (
            "image/webp",
            FOR_GOOD,
            include_bytes!("../../assets/shell/city-blue-soft.webp").as_slice(),
        ),
        "city-graphite-soft.webp" => (
            "image/webp",
            FOR_GOOD,
            include_bytes!("../../assets/shell/city-graphite-soft.webp").as_slice(),
        ),
        other => match (lens(other), explorer::asset(other)) {
            (Some(piece), _) => ("image/png", FOR_GOOD, piece),
            (None, Some((kind, body))) => (kind, "no-cache", body),
            (None, None) => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    (
        [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, kept)],
        body,
    )
        .into_response()
}

/// The policy of an SVG served as a file: its own styles, and nothing else.
const SVG_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'";

/// `GET /shell/logos/{file}`: a logo of the dashboard-icons collection, for
/// the shell and for the pages that draw the same icons. An SVG drawn as an
/// image runs no script; its own styles are allowed.
pub(crate) async fn logo(Path(file): Path<String>) -> Response {
    match file.strip_suffix(".svg").and_then(icons::logo_file) {
        Some(svg) => (
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
                (header::CONTENT_SECURITY_POLICY, SVG_POLICY),
            ],
            svg,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Whose figure is asked for: a module's, that of a screen of an app, that
/// of one machine, or the ring of the home.
#[derive(Deserialize)]
pub(crate) struct FigureQuery {
    home: Option<Part>,
    module: Option<String>,
    app: Option<String>,
    screen: Option<String>,
    item: Option<String>,
    machine: Option<String>,
    measure: Option<String>,
    network: Option<NetworkTab>,
    /// One repository of packages (ADR 91), and one thing of it.
    repository: Option<String>,
    package: Option<String>,
    /// A tab of the code.
    code: Option<CodeTab>,
    /// A section of the system, such as the updates.
    section: Option<String>,
    #[serde(default)]
    frame: figures::Frame,
    /// The width and the height of the box a wide one is shown in.
    w: Option<u32>,
    h: Option<u32>,
}

/// A drawing of the home that is asked for by itself.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Part {
    /// The state of everything it watches.
    Ring,
    /// Its glasses, and what plays: a piece of the page rather than a figure.
    Glasses,
}

impl FigureQuery {
    /// The box that was told, within what a window can be.
    fn room(&self) -> Option<(u32, u32)> {
        Some((self.w?.clamp(560, 2400), self.h?.clamp(320, 1600)))
    }

    fn target(self) -> Option<Target> {
        if let Some(tab) = self.network {
            return Some(Target::Network { tab });
        }
        if self.repository.is_some() {
            return Some(Target::Packages {
                repository: self.repository,
                package: self.package,
            });
        }
        if let Some(tab) = self.code {
            return Some(Target::Code { tab, q: None });
        }
        match (self.module, self.app, self.screen, self.machine) {
            (Some(module), None, None, None) => Some(Target::Module {
                module: Module::from_slug(&module)?,
            }),
            (None, Some(app), Some(screen), None) => Some(Target::AppScreen {
                app,
                screen,
                item: self.item,
            }),
            (None, None, None, Some(machine)) => Some(Target::Machine {
                machine,
                measure: self.measure,
            }),
            _ => None,
        }
    }
}

/// `GET /shell/figure?module=`, `?section=`, `?app=&screen=&item=`,
/// `?network=`, `?repository=&package=` or `?machine=&measure=`, with `&frame=` and, for a wide one, the box it is
/// shown in (`&w=&h=`): the
/// figure of that screen (ADR 88), built for whoever asks and refused as the
/// screen is. With `?home=ring`, the ring of their home.
pub(crate) async fn figure(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(asked): Query<FigureQuery>,
) -> Response {
    if !enabled(&state) {
        return off();
    }
    let lang = crate::lang_from(&headers, state.server.default_lang);
    if let (Some(Part::Glasses), None, None) = (asked.home, &asked.module, &asked.app) {
        return glasses_alone(&state, &caller, lang).await;
    }
    if let (Some(Part::Ring), None, None) = (asked.home, &asked.module, &asked.app) {
        let Read { overview, home, .. } = read_home(&state, &caller, lang).await;
        let watched = home.watched();
        let attention = overview
            .as_ref()
            .map_or(&[][..], |all| all.attention.as_slice());
        let states = state::ring_states(&watched, attention, overview.is_some());
        let name = state::state_of(&state.i18n, lang, &states);
        return svg(figures::ring(&states, &name));
    }
    let (frame, room) = (asked.frame, asked.room());
    let words = figures::Words {
        i18n: &state.i18n,
        lang,
    };
    if let (Some(section), None, None) = (&asked.section, &asked.module, &asked.app) {
        let screen = crate::controllers::personal::section_screen(&state, &caller, lang, section);
        return match Box::pin(screen).await {
            Some((_, screen)) => drawn(&screen, frame, &words),
            None => no_figure(),
        };
    }
    let Some(target) = asked.target() else {
        return no_figure();
    };
    let who = caller.principal.as_ref();
    let shown = match &target {
        Target::Module { module } => state.service.shows(*module, who),
        other => other.audience().admits(who),
    };
    if !shown {
        return crate::controllers::api::not_shown();
    }
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let place = crate::controllers::pages::place_screen(&state, &caller, &texts, &target);
    let Some((_, screen)) = Box::pin(place).await else {
        return no_figure();
    };
    if let (figures::Frame::Wide, Target::Machine { machine, .. }) = (frame, &target) {
        // The machines it is one of stand beside it.
        let all = Box::pin(state.service.screen(Module::Infra, &texts)).await;
        return figures::chosen(&screen, &all, machine, &words).map_or_else(no_figure, svg);
    }
    if let (figures::Frame::Wide, Some(room)) = (frame, room) {
        return figures::fitted(&screen, room, &words).map_or_else(no_figure, svg);
    }
    drawn(&screen, frame, &words)
}

/// The glasses of the home of `caller` and the line of the bar that says what
/// plays, as they are now.
async fn glasses_alone(state: &Shared, caller: &Caller, lang: Lang) -> Response {
    let Read {
        overview, mut home, ..
    } = read_home(state, caller, lang).await;
    let (seen, playing) = tokio::join!(
        dials::read(state, caller, lang, &home),
        glasses::playing(state, caller),
    );
    (home.dials, home.numbers) = (seen.dials, seen.numbers);
    let lab = paapeos_core::model::Audience::Viewer.admits(caller.principal.as_ref());
    let tx = page::Tx::new(&state.i18n, lang);
    let overview = overview.as_ref().filter(|_| lab);
    let markup = html! {
        (glasses::draw(&glasses::all(&tx, &home, overview, playing.as_ref())))
        (glasses::island(&tx, &home, playing.as_ref()))
        (dials::sheet(&home))
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        axum::response::Html(markup.into_string()),
    )
        .into_response()
}

/// The figure of `screen` as the answer to a request.
pub(crate) fn drawn(screen: &Screen, frame: figures::Frame, words: &figures::Words) -> Response {
    figures::of(screen, frame, words).map_or_else(no_figure, svg)
}

fn svg(drawing: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, SVG_POLICY),
        ],
        drawing,
    )
        .into_response()
}

/// One answer for a screen without a figure and for one that is not there.
fn no_figure() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "this screen has no figure" })),
    )
        .into_response()
}

/// What the shell does about other devices and people, for the holder of a
/// browser session (ADR 86). A program answers no request.
async fn devices_of(state: &Shared, caller: &Caller, headers: &HeaderMap) -> Option<page::Devices> {
    let who = person(caller)?;
    let session = caller.session.as_deref()?;
    if caller.via != Via::Session || !state.auth.has_device_login() {
        return None;
    }
    let (remembered, just_in) = state.auth.standing_of(session).await;
    let android = just_in
        && crate::controllers::device::reader(headers)
            == Some(paapeos_app::screens::programs::Reader::Android);
    Some(page::Devices {
        operator: who.role.may_act(),
        roles: crate::gate_view::known::roles(
            &state.ctx(headers, caller, None),
            who.role,
            caller.first_day.is_some(),
            "invite.qr_only",
        ),
        welcome: android && crate::controllers::updates::has_android(state).await,
        remembered,
    })
}

/// What the home of one caller is drawn from.
struct Read {
    prefs: Prefs,
    kept: bool,
    services: Vec<paapeos_core::service::ServiceStatus>,
    certificates: std::sync::Arc<paapeos_core::exposure::Certificates>,
    overview: Option<paapeos_core::api::Overview>,
    home: home::Home,
}

/// Reads what the home of `caller` shows. Each source has the page's
/// deadline; one that does not answer in time is unknown, never made up.
async fn read_home(state: &Shared, caller: &Caller, lang: Lang) -> Read {
    let deadline = state.server.deadline();
    let in_time = |future| tokio::time::timeout(deadline, future);
    let installed = async {
        match state.service.installed_apps() {
            Some(apps) if apps.enabled() => apps
                .list(caller.principal.as_ref())
                .await
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    };
    // Read in a task of its own, and not waited for: a proxy that does not
    // answer, or an address that is closed to this server, may take longer
    // than the page has, and the overview of the next page finds it read.
    tokio::spawn({
        let state = state.clone();
        async move { state.service.sign_ins().await }
    });
    // So are the clusters and the proxies, which say where each thing runs: a
    // reading that is late goes on, and the last one tells until it ends.
    let clues = tokio::spawn({
        let state = state.clone();
        async move { state.service.whereabouts().await }
    });
    let ((prefs, kept), services, clues, apps, overview, installed, certificates) = tokio::join!(
        prefs_of(state, caller),
        in_time(state.service.listed_services()),
        tokio::time::timeout(deadline, clues),
        tokio::time::timeout(deadline, state.service.listed_apps()),
        tokio::time::timeout(deadline, state.service.overview()),
        tokio::time::timeout(deadline, installed),
        tokio::time::timeout(deadline, state.service.certificate_issuers()),
    );
    // The registry is known without asking anyone; only health takes time.
    let services = services.unwrap_or_else(|_| {
        state
            .service
            .registry()
            .iter()
            .map(|info| paapeos_core::service::ServiceStatus {
                service: info.clone(),
                health: paapeos_core::model::Health::Unknown,
                found: Default::default(),
                checked_at: None,
                on_purpose: false,
            })
            .collect()
    });
    let apps = match apps {
        Ok(paapeos_core::Section::Ready(apps)) => apps,
        _ => Vec::new(),
    };
    let clues = match clues {
        Ok(Ok(clues)) => clues,
        _ => state.service.last_whereabouts(),
    };
    let services = state.service.located(services, &clues);
    let apps = state.service.located_apps(apps, &clues);
    let installed = installed.unwrap_or_default();
    let certificates = certificates.unwrap_or_default();
    let i18n = &state.i18n;
    let overview = overview.ok();
    let marks = overview.as_ref().map_or(&[][..], |all| &all.on_purpose);
    let apps = state.service.calm(apps, marks);
    let mut home = home::build(
        &home::Sources {
            lang: lang.code(),
            sections: &state.sections,
            services: &services,
            apps: &apps,
            installed: &installed,
            attention: overview.as_ref().map(|all| all.attention.as_slice()),
            sites: &state.service.app_sites(),
            network_names: (
                i18n.t(lang, "nav.network"),
                NetworkTab::ALL.map(|tab| i18n.known(lang, "map.tab", tab.slug())),
            ),
            folders: &state.service.folders_of(&caller.asker()),
            titles_name: state
                .service
                .has_titles(&caller.asker())
                .then(|| i18n.t(lang, "titles.title")),
            requests_name: state
                .service
                .has_requests(&caller.asker())
                .then(|| i18n.t(lang, "requests.title")),
            own_names: (
                i18n.t(lang, "shell.tools"),
                i18n.t(lang, "shell.settings"),
                i18n.t(lang, "sessions.title"),
                i18n.t(lang, "device.approve_title"),
            ),
            caller: caller.principal.as_ref(),
        },
        &prefs.arrangement,
    );
    home.tells_machines = state.service.tells_machines();
    Read {
        prefs,
        kept,
        services,
        certificates,
        overview,
        home,
    }
}

#[derive(Deserialize)]
pub(crate) struct Entered {
    /// Present on the first page that an application opens once its person
    /// signed in.
    entered: Option<String>,
}

/// `GET /shell`: the shell, drawn from what the API knows for this caller.
pub(crate) async fn shell_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<Entered>,
) -> Response {
    if !enabled(&state) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // An application whose person has just signed in: a browser is sent on to
    // the offer of a second factor by the answer to its form.
    if let (Some(_), Some(who)) = (&query.entered, &caller.principal) {
        let home = "/shell";
        let day = caller.first_day;
        let own = caller.person_in_session().is_some();
        let to = match own {
            true => offered_first(&state, who, day, home, home.to_string()).await,
            false => home.to_string(),
        };
        return Redirect::to(&to).into_response();
    }
    let lang = crate::lang_from(&headers, state.server.default_lang);
    let Read {
        prefs,
        kept,
        services,
        certificates,
        overview,
        home: mut built,
    } = read_home(&state, &caller, lang).await;
    let (seen, playing) = tokio::join!(
        dials::read(&state, &caller, lang, &built),
        glasses::playing(&state, &caller),
    );
    (built.dials, built.numbers) = (seen.dials, seen.numbers);
    // A click on what is stopped says since when, before anything is opened.
    for status in &services {
        if status.health != paapeos_core::model::Health::Down {
            continue;
        }
        let id = &status.service.id;
        let item = built.items.iter().find(|item| home::is_service(item, id));
        let Some(key) = item.map(|item| item.key.clone()) else {
            continue;
        };
        if let Some(since) = state.service.stopped_since(id).await {
            built.stopped.insert(key, since);
        }
    }
    let i18n = &state.i18n;
    let server = server_theme(&state);
    let theme = prefs.effective(server, false);
    // The lab's health is for viewers and operators; a member sees the
    // health of their own apps only (ADR 22).
    let lab = paapeos_core::model::Audience::Viewer.admits(caller.principal.as_ref());
    let (health, attention) = match &overview {
        Some(overview) if lab => (Some(overview.health), overview.attention.as_slice()),
        _ if lab => (None, &[][..]),
        _ => (
            home::worst(built.items.iter().filter_map(|i| i.health)).or_else(|| {
                built
                    .items
                    .iter()
                    .any(|i| i.health.is_some())
                    .then_some(paapeos_core::model::Health::Up)
            }),
            &[][..],
        ),
    };
    let services: &[paapeos_core::service::ServiceStatus] = if lab { &services } else { &[] };
    let jobs = if lab {
        let deadline = state.server.deadline();
        match tokio::time::timeout(deadline, state.service.infra()).await {
            Ok(infra) => match infra.jobs {
                paapeos_core::Section::Ready(jobs) => jobs.scheduled,
                _ => Vec::new(),
            },
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let devices = devices_of(&state, &caller, &headers).await;
    // As the Devices page offers it: to a person, from a session of their own.
    let password = caller
        .person_in_session()
        .filter(|(who, _)| state.auth.may_choose_password(who, caller.first_day))
        .and_then(|(who, _)| state.auth.has_password(&who.name));
    let two_steps = state.auth.two_steps_of(&caller).await;
    let asker = caller.asker();
    let request_texts = state.texts_as(lang, &asker);
    let app_requests = state.service.app_requests(&request_texts).await;
    let markup = page::render(&page::PageInput {
        devices,
        password,
        two_steps,
        lang,
        i18n,
        site: &state.server.title,
        home: &built,
        health,
        attention,
        app_requests: &app_requests,
        overview: overview.as_ref().filter(|_| lab),
        jobs: &jobs,
        playing: playing.as_ref(),
        moon: theme::has_moon(&theme),
        theme: &theme,
        csrf: caller.csrf.as_deref(),
        person: caller.principal.as_ref().map(|who| who.name.as_str()),
        bearer: caller.via == Via::Token && caller.is_person(),
        kept,
        centre: caller.is_person() && state.service.notifier().is_some(),
        its_own: paapeos_app::notices::has_its_own_notices(&caller.asker()),
        lab,
        server_settings: state.service.settings().is_some()
            && caller
                .principal
                .as_ref()
                .is_some_and(|p| p.role.may_read() && p.role >= paapeos_core::model::Role::Viewer),
        pool: state.pool().is_some(),
        outbox: lab && state.service.comms().is_some(),
        look: Look::of(&prefs, server),
        server_follows_device: Prefs::default().follows_device(server),
        prefs: told(&prefs, server),
        services,
        certificates: &certificates,
        sections: &state.sections,
        own_themes: prefs
            .themes
            .iter()
            .map(|t| (t.id.clone(), t.theme.name.clone()))
            .collect(),
        version: state.version,
    });
    axum::response::Html(markup.into_string()).into_response()
}
