//! Server-side SVG. Breadth-first layers keep every wire between adjacent
//! rows or within one row, even when the network contains loops.

use crate::{percent_encode, views::Ctx};
use maud::{html, Markup};
use paapeos_core::model::Health;
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::topology::{Device, Layer, Link, Topology};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const STEP: usize = 262;
const HEIGHT: usize = 116;
const PAD: usize = 24;

#[derive(Clone, Copy)]
struct Point {
    x: usize,
    y: usize,
}

struct Layout<'a> {
    points: BTreeMap<&'a str, Point>,
    width: usize,
    height: usize,
    divider: Option<usize>,
    lateral: BTreeMap<usize, usize>,
}

fn layout<'a>(map: &'a Topology, focus: Option<&str>) -> Layout<'a> {
    let mut graph: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for link in &map.links {
        graph.entry(&link.from).or_default().push(&link.to);
        graph.entry(&link.to).or_default().push(&link.from);
    }
    let mut layers: Vec<Vec<&str>> = Vec::new();
    let mut seen = BTreeSet::new();
    let selected = map.devices.iter().find(|d| Some(d.name.as_str()) == focus);
    let roots = selected
        .into_iter()
        .map(|d| d.name.as_str())
        .chain(map.links.iter().map(|l| l.from.as_str()));
    for root in roots {
        if !graph.contains_key(root) || !seen.insert(root) {
            continue;
        }
        let mut queue = VecDeque::from([(root, 0)]);
        while let Some((name, depth)) = queue.pop_front() {
            if layers.len() == depth {
                layers.push(Vec::new());
            }
            layers[depth].push(name);
            for other in &graph[name] {
                if seen.insert(*other) {
                    queue.push_back((other, depth + 1));
                }
            }
        }
    }
    // A separate label lane for every parallel link into a device and
    // every lateral link on the row. Reserve room before placing cards.
    let depth: BTreeMap<_, _> = layers
        .iter()
        .enumerate()
        .flat_map(|(i, row)| row.iter().map(move |name| (*name, i)))
        .collect();
    let mut incoming = BTreeMap::<_, usize>::new();
    let mut lateral = vec![0; layers.len()];
    let mut rows = vec![0; layers.len()];
    for link in &map.links {
        let a = depth[link.from.as_str()];
        let b = depth[link.to.as_str()];
        if a == b {
            lateral[a] += 1;
        } else {
            let count = incoming
                .entry(if a < b { &link.to } else { &link.from })
                .or_default();
            *count += 1;
            rows[a.max(b)] = rows[a.max(b)].max(*count);
        }
    }
    let connected = layers.len();
    let loose: Vec<_> = map
        .devices
        .iter()
        .map(|d| d.name.as_str())
        .filter(|name| !seen.contains(name))
        .collect();
    layers.extend(loose.chunks(3).map(<[_]>::to_vec));
    let width = layers.iter().map(Vec::len).max().unwrap_or(1) * STEP + PAD;
    let mut y = PAD;
    let mut points = BTreeMap::new();
    let mut divider = None;
    let mut offsets = BTreeMap::new();
    for (index, row) in layers.iter().enumerate() {
        if index == connected && index > 0 {
            divider = Some(y + 10);
            y += 40;
        }
        if index > 0 && index < connected {
            y += 50 + (rows[index] + lateral[index]) * 28;
        }
        if index < connected {
            offsets.insert(y, rows[index]);
        }
        let start = (width - row.len() * STEP) / 2;
        for (col, name) in row.iter().enumerate() {
            points.insert(
                *name,
                Point {
                    x: start + col * STEP + STEP / 2,
                    y,
                },
            );
        }
        y += HEIGHT + PAD;
    }
    Layout {
        points,
        width,
        height: y,
        divider,
        lateral: offsets,
    }
}

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>())
    }
}

fn device(cx: &Ctx, d: &Device, p: Point, selected: bool) -> Markup {
    let colour = match d.health {
        Health::Up => "#58e6b0",
        Health::Degraded => "#ffd484",
        Health::Down => "#ff8d87",
        Health::Unknown => "#aabbcf",
    };
    let role = d
        .role
        .as_deref()
        .unwrap_or_else(|| cx.i18n.known(cx.lang, "topology.kind", &d.kind));
    let addr = d.address.as_deref().unwrap_or_default();
    let runs = if d.runs.is_empty() {
        d.sources
            .iter()
            .map(|s| {
                if s == "inventory" {
                    cx.t("topology.declared")
                } else {
                    s.as_str()
                }
            })
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        d.runs.join(" · ")
    };
    let status = cx.t(d.health.text_key());
    html! {
        g transform=(format!("translate({} {})", p.x - 119, p.y)) {
            title { (d.name) " · " (status) " " (role) " " (addr) " " (runs) }
            rect class="housing" width="238" height=(HEIGHT) rx="14" fill="#162839"
                stroke=(if selected { "#5de4d2" } else { "#375067" }) stroke-width=(if selected { 3 } else { 1 }) {}
            g transform="translate(15 14)" stroke="#76d9d0" fill="none" stroke-width="1.6" {
                @match d.kind.as_str() {
                    "address" | "dns" | "network" | "subnet" | "lease" | "interface" | "vlan" => {
                        circle cx="9.5" cy="9" r="8.5" {}
                        ellipse cx="9.5" cy="9" rx="3.4" ry="8.5" {}
                        path d="M1 9h17" {}
                    }
                    "disk" | "volume" | "claim" | "filesystem" | "pool" | "datastore" => {
                        ellipse cx="9.5" cy="3.5" rx="8" ry="3" {}
                        path d="M1.5 3.5v11a8 3 0 0 0 16 0v-11 M1.5 9a8 3 0 0 0 16 0" {}
                    }
                    "application" | "registered" | "backend" | "daemon" | "ingress" | "service" => {
                        rect width="19" height="17" rx="3" {}
                        path d="M0 5h19 M4 11h4 M11 11h4" {}
                    }
                    "unit" | "instance" | "virtual_machine" | "container" | "replicated" | "replica_set" => {
                        path d="M9.5 0 18 4.5v9L9.5 18 1 13.5v-9Z M1 4.5 9.5 9 18 4.5 M9.5 9v9" {}
                    }
                    _ => {
                        rect width="19" height="7" rx="2" {}
                        rect y="11" width="19" height="7" rx="2" {}
                        path d="M4 3.5h3 M4 14.5h3" {}
                    }
                }
            }
            text x="44" y="28" font-size="16" font-weight="700" fill="#f5faff" { (short(&d.caption, 19)) }
            text x="15" y="52" font-size="13" fill="#d1e1ef" { (short(&[role,addr].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "), 29)) }
            text x="15" y="73" font-size="12" fill="#a4b9ce" { (short(&runs, 31)) }
            circle cx="19" cy="96" r="4" fill=(colour) {}
            text x="31" y="100" fill=(colour) font-size="12" font-weight="600" { (status) }
        }
    }
}

fn wire(
    cx: &Ctx,
    link: &Link,
    index: usize,
    mut a: Point,
    mut b: Point,
    lane: usize,
) -> (Markup, Markup) {
    let colours = ["#52d6c6", "#88b5ff", "#ffa980", "#c1a0ff", "#f6d365"];
    let colour = colours[index % colours.len()];
    let mut ports = [
        link.from_port.as_deref().unwrap_or(""),
        link.to_port.as_deref().unwrap_or(""),
    ];
    if a.y > b.y || (a.y == b.y && a.x > b.x) {
        std::mem::swap(&mut a, &mut b);
        ports.reverse();
    }
    let (path, x, y) = if a.y == b.y {
        let y = a.y - 28 - lane * 28;
        (
            format!("M{} {} V{y} H{} V{}", a.x, a.y, b.x, b.y),
            (a.x + b.x) / 2,
            y,
        )
    } else {
        let start = a.y + HEIGHT;
        let y = b.y - 28 - lane * 28;
        let mid = (start + y) / 2;
        (
            format!(
                "M{} {start} C{} {mid} {} {mid} {} {y} V{}",
                a.x, a.x, b.x, b.x, b.y
            ),
            b.x,
            y,
        )
    };
    let label = link.label.as_deref().unwrap_or("");
    let label = if link.source.is_some() {
        cx.i18n.known(cx.lang, "topology.edge", label)
    } else {
        label
    };
    let detail = if ports == ["", ""] {
        label.to_owned()
    } else {
        let [left, right] = ports.map(|p| if p.is_empty() { "?" } else { p });
        if label.is_empty() {
            format!("{left} ↔ {right}")
        } else {
            format!("{left} · {label} · {right}")
        }
    };
    let caption = format!("#{:02}  {}", index + 1, short(&detail, 23));
    let half = (caption.chars().count() * 4 + 6).min(128);
    let line = html! { path d=(path) stroke=(colour) stroke-width="2.5" fill="none" {} };
    let badge = html! {
        g {
            title { (link.source.as_deref().unwrap_or_else(||cx.t("topology.declared"))) " · " (link.from) " " (link.from_port.as_deref().unwrap_or("")) " — " (label) " — " (link.to) " " (link.to_port.as_deref().unwrap_or("")) }
            rect x=(x-half) y=(y-11) width=(half*2) height="22" rx="8" fill="#0c1c2b" stroke=(colour) {}
            text x=(x) y=(y+4) font-family="monospace" font-size="12" fill=(colour) text-anchor="middle" { (caption.trim_end()) }
        }
    };
    (line, badge)
}

/// A standalone download contains no links back to the installation.
pub(crate) fn draw(
    cx: &Ctx,
    map: &Topology,
    focus: Option<&str>,
    view: Option<Layer>,
    standalone: bool,
) -> Markup {
    let Layout {
        points,
        width,
        height,
        divider,
        lateral,
    } = layout(map, focus);
    // Draw every cable first so another cable can never obscure a label.
    let query = view
        .map(|v| format!("&view={}", v.slug()))
        .unwrap_or_default();
    let mut lanes = BTreeMap::<_, usize>::new();
    let (lines, badges): (Vec<_>, Vec<_>) = map
        .links
        .iter()
        .enumerate()
        .map(|(i, link)| {
            let a = points[link.from.as_str()];
            let b = points[link.to.as_str()];
            let key = if a.y == b.y {
                (a.y, 0)
            } else if a.y < b.y {
                (b.y, b.x)
            } else {
                (a.y, a.x)
            };
            let lane = lanes
                .entry(key)
                .or_insert_with(|| if a.y == b.y { lateral[&a.y] } else { 0 });
            let parts = wire(cx, link, i, a, b, *lane);
            *lane += 1;
            parts
        })
        .unzip();
    html! {
        svg xmlns="http://www.w3.org/2000/svg" width=(width) height=(height)
            viewBox=(format!("0 0 {width} {height}")) font-family="system-ui, sans-serif" {
            title { (cx.t("topology.title")) }
            defs {
                pattern id="dots" width="18" height="18" patternUnits="userSpaceOnUse" {
                    circle cx="1" cy="1" r="1" fill="#203344" {}
                }
            }
            rect width="100%" height="100%" rx="16" fill="#0b1724" {}
            rect width="100%" height="100%" rx="16" fill="url(#dots)" {}
            @for layer in lines.iter().chain(&badges) { (layer) }
            @if let Some(y) = divider {
                text x=(PAD) y=(y+6) fill="#a4b9ce" font-size="13" { (cx.t("topology.isolated")) }
            }
            @for d in &map.devices {
                @let content = device(cx, d, points[d.name.as_str()], focus == Some(d.name.as_str()));
                @if standalone {
                    (content)
                } @else {
                    a href=(format!("/infra/topology?node={}{query}",percent_encode(&d.name))) { (content) }
                }
            }
        }
    }
}
