//! Read-only lab map and its self-contained SVG export.

use crate::figure_view::figured;
use crate::{auth::Caller, diagram, page, percent_encode, render, views, Shared};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use maud::html;
use paapeos_app::screens::topology;
use paapeos_core::model::Module;
use paapeos_core::shell::launcher::NetworkTab;
use paapeos_core::topology::Layer;
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Options {
    node: Option<String>,
    view: Option<Layer>,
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
    let view = options.view;
    let tabs: Vec<_> = Layer::ALL
        .into_iter()
        .map(|layer| {
            let count = map
                .devices
                .iter()
                .filter(|d| d.layers.contains(&layer))
                .count();
            (layer, count)
        })
        .collect();
    if let Some(layer) = view {
        map.select(layer);
    }
    let reset = view.map_or_else(
        || "/infra/topology".to_owned(),
        |l| format!("?view={}", l.slug()),
    );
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
            diagram::draw(&cx, &map, focus, view, true).into_string(),
        )
            .into_response();
    }
    let screen = topology::screen(&tx, &map, view.is_some());
    let download = format!(
        "?svg=true{}{}",
        view.map(|v| format!("&view={}", v.slug()))
            .unwrap_or_default(),
        focus
            .map(|n| format!("&node={}", percent_encode(n)))
            .unwrap_or_default()
    );
    // The map first, of what is known of the machines and what runs on them;
    // under it every relation that was read, one layer at a time.
    let first = view.is_none() && focus.is_none();
    let drawn = if first {
        let place = state
            .service
            .network_place(NetworkTab::Map, &state.config, &tx);
        Some(Box::pin(place).await)
    } else {
        None
    };
    // It is called as its tab is; the diagram under it, as what it draws.
    let title = cx.i18n.known(cx.lang, "map.tab", NetworkTab::Map.slug());
    let body = html! {
        (views::page_head(title, Some(Module::Infra)))
        @if let Some((head, _)) = drawn.as_ref().and_then(|map| figured(&cx.words(), &map.blocks)) {
            (head)
        }
        nav class="map-tabs" aria-label=(cx.t("topology.layer")) {
            a class="chip" href="/infra/topology" aria-current=[view.is_none().then_some("page")] { (cx.t("topology.everything")) }
            @for (layer,count) in tabs {
                a class="chip" href=(format!("?view={}",layer.slug())) aria-current=[(view==Some(layer)).then_some("page")] {
                    (cx.i18n.known(cx.lang, "topology.view", layer.slug())) " " (count)
                }
            }
        }
        @if !map.devices.is_empty() {
            section class="topology" {
                div class="map-bar" {
                    @if let Some(name) = focus {
                        a class="chip" href=(reset) { (cx.t("topology.all")) }
                        strong { (name) }
                    }
                    span { (cx.t("topology.devices")) " " strong { (map.devices.len()) } }
                    span { (cx.t("topology.links")) " " strong { (map.links.len()) } }
                    a class="button" href=(download) download="topology.svg" { "↓ " (cx.t("topology.download")) }
                }
                p class="note" { (cx.t("topology.hint")) }
                @if focus.is_none() && map.devices.len() > 1 {
                    form class="map-lookup" method="get" action="/infra/topology" {
                        @if let Some(layer) = view {
                            input type="hidden" name="view" value=(layer.slug());
                        }
                        select name="node" aria-label=(cx.t("topology.devices")) {
                            @for d in &map.devices {
                                option value=(d.name) { (d.caption) @if d.name != d.caption { " · " (d.name) } }
                            }
                        }
                        button type="submit" { (cx.t("topology.focus")) }
                    }
                }
                input id="map-fit" type="checkbox" checked[map.devices.len()>10];
                label for="map-fit" { (cx.t("topology.fit")) }
                div class="map-viewport" role="region" tabindex="0" aria-label=(screen.title) {
                    (diagram::draw(&cx, &map, focus, view, false))
                }
            }
        }
        @for block in &screen.blocks { (render::block(&cx, block)) }
    };
    page(views::layout(&cx, title, body))
}
