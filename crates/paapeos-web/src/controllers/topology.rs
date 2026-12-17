//! Read-only lab map and its self-contained SVG export.

use crate::{auth::Caller, diagram, page, percent_encode, render, views, Shared};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use maud::html;
use paapeos_app::screens::topology;
use paapeos_core::model::Module;
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Options {
    node: Option<String>,
    #[serde(default)]
    svg: bool,
}

pub(crate) async fn show(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(options): Query<Options>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let mut map = state.service.topology(&state.config).await;
    let focus = options.node.as_deref();
    if focus.is_some_and(|name| !map.focus(name)) {
        return (StatusCode::NOT_FOUND, cx.t("topology.missing").to_owned()).into_response();
    }
    if options.svg {
        if map.devices.is_empty() {
            return StatusCode::NO_CONTENT.into_response();
        }
        return (
            [
                (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"topology.svg\"",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            diagram::draw(&cx, &map, focus, true).into_string(),
        )
            .into_response();
    }
    let screen = topology::screen(&tx, &map);
    let download = format!(
        "?svg=true{}",
        focus
            .map(|n| format!("&node={}", percent_encode(n)))
            .unwrap_or_default()
    );
    let body = html! {
        a class="chip" href="/infra" { "← " (cx.t("nav.infra")) }
        (views::page_head(&screen.title, Some(Module::Infra)))
        @if !map.devices.is_empty() {
            section class="topology" {
                div class="map-bar" {
                    @if let Some(name) = focus {
                        a class="chip" href="/infra/topology" { (cx.t("topology.all")) }
                        strong { (name) }
                    }
                    span { (cx.t("topology.devices")) " " strong { (map.devices.len()) } }
                    span { (cx.t("topology.links")) " " strong { (map.links.len()) } }
                    a class="button" href=(download) download="topology.svg" { "↓ " (cx.t("topology.download")) }
                }
                p class="note" { (cx.t("topology.hint")) }
                input id="map-fit" type="checkbox";
                label for="map-fit" { (cx.t("topology.fit")) }
                div class="map-viewport" role="region" tabindex="0" aria-label=(screen.title) {
                    (diagram::draw(&cx, &map, focus, false))
                }
            }
        }
        @for block in &screen.blocks { (render::block(&cx, block)) }
    };
    page(views::layout(&cx, &screen.title, body))
}
