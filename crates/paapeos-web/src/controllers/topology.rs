//! Read-only lab map and its self-contained SVG export.

use crate::{auth::Caller, diagram, page, percent_encode, render, views, Shared};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use maud::html;
use paapeos_app::screens::topology;
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::Block;
use paapeos_core::topology::Layer;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    All,
    Layer(Layer),
}

impl View {
    fn parse(text: &str) -> Option<Self> {
        if text == "all" {
            Some(Self::All)
        } else {
            Layer::ALL
                .into_iter()
                .find(|layer| layer.slug() == text)
                .map(Self::Layer)
        }
    }

    fn layer(self) -> Option<Layer> {
        match self {
            Self::All => None,
            Self::Layer(layer) => Some(layer),
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Layer(layer) => layer.slug(),
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct Options {
    node: Option<String>,
    view: Option<String>,
    page: Option<usize>,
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
    let selected = match options.view.as_deref() {
        None => View::Layer(Layer::Physical),
        Some(text) => match View::parse(text) {
            Some(view) => view,
            None => return (StatusCode::BAD_REQUEST, "unknown view").into_response(),
        },
    };
    let view = selected.layer();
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
    let reset = format!("?view={}", selected.slug());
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
    let pages = map.links.len().div_ceil(topology::LINKS_PER_PAGE).max(1);
    let shown = options
        .page
        .unwrap_or(1)
        .max(1)
        .saturating_sub(1)
        .min(pages - 1);
    let screen = topology::screen_page(&tx, &map, options.view.is_some() && view.is_some(), shown);
    let download = format!(
        "?svg=true&view={}{}",
        selected.slug(),
        focus
            .map(|n| format!("&node={}", percent_encode(n)))
            .unwrap_or_default()
    );
    let links_title = tx.t("topology.links");
    let page_label = tx
        .t("topology.page")
        .replace("{page}", &(shown + 1).to_string())
        .replace("{pages}", &pages.to_string());
    let page_href = |number: usize| {
        let mut pairs = vec![format!("view={}", selected.slug())];
        if let Some(name) = focus {
            pairs.push(format!("node={}", percent_encode(name)));
        }
        if number > 1 {
            pairs.push(format!("page={number}"));
        }
        format!("/infra/topology?{}#topology-links", pairs.join("&"))
    };
    let previous = (shown > 0).then(|| page_href(shown));
    let next = (shown + 1 < pages).then(|| page_href(shown + 2));
    let title = cx.t("topology.title");
    let body = html! {
        (views::page_head(&title, Some(Module::Infra)))
        p class="note" { (cx.t("topology.subtitle")) }
        nav class="map-tabs" aria-label=(cx.t("topology.layer")) {
            a class="chip" href="/infra/topology?view=all" aria-current=[(selected == View::All).then_some("page")] { (cx.t("topology.everything")) }
            @for (layer,count) in tabs {
                a class="chip" href=(format!("?view={}",layer.slug())) aria-current=[(selected==View::Layer(layer)).then_some("page")] {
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
                        input type="hidden" name="view" value=(selected.slug());
                        select name="node" aria-label=(cx.t("topology.devices")) {
                            @for d in &map.devices {
                                option value=(d.name) { (d.caption) @if d.name != d.caption { " · " (d.name) } }
                            }
                        }
                        button class="button small" type="submit" { (cx.t("topology.focus")) }
                    }
                }
                div class="map-viewport" role="region" tabindex="0" aria-label=(screen.title) {
                    (diagram::draw(&cx, &map, focus, view, false))
                }
            }
        }
        @for block in &screen.blocks {
            @if matches!(block, Block::Table { title, .. } if title == &links_title) {
                details class="fold topology-links" id="topology-links" {
                    summary { (links_title) " · " (map.links.len()) }
                    (render::block(&cx, block))
                    @if pages > 1 {
                        nav class="map-tabs topology-pages" aria-label=(links_title) {
                            @if let Some(href) = &previous {
                                a class="chip" href=(href) rel="prev" { (cx.t("topology.previous")) }
                            }
                            span class="note" { (page_label) }
                            @if let Some(href) = &next {
                                a class="chip" href=(href) rel="next" { (cx.t("topology.next")) }
                            }
                        }
                    }
                }
            } @else {
                (render::block(&cx, block))
            }
        }
    };
    page(views::layout(&cx, &title, body))
}
