//! The repositories of packages of the lab (ADR 91): the ones an organization
//! keeps on the code host, and two images in a registry of a cloud. The rows
//! and the files have the form the products answer with.

use super::{Asked, Reply};
use serde_json::{json, Value};

const MIB: u64 = 1 << 20;

/// The layer the images on the same base share.
const BASE: (u8, u64) = (0xb0, 78 * MIB);

/// Name, version, when it was sent, and the layers of its own.
type Image = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(u8, u64)],
);

const IMAGES: &[Image] = &[
    (
        "photos",
        "2.4.0",
        "2026-12-20T09:12:00Z",
        &[(0x11, 610 * MIB)],
    ),
    (
        "photos",
        "2.3.1",
        "2026-11-02T10:05:00Z",
        &[(0x12, 588 * MIB)],
    ),
    ("site", "1.4.2", "2026-12-28T18:40:00Z", &[(0x21, 96 * MIB)]),
    ("site", "1.4.1", "2026-12-11T08:30:00Z", &[(0x22, 95 * MIB)]),
    (
        "site",
        "latest",
        "2026-12-28T18:40:00Z",
        &[(0x21, 96 * MIB)],
    ),
    (
        "tools/backup",
        "0.9.0",
        "2026-10-14T21:00:00Z",
        &[(0x31, 214 * MIB)],
    ),
    (
        "tools/indexer",
        "3.1.0",
        "2026-12-05T07:15:00Z",
        &[(0x41, 342 * MIB)],
    ),
    (
        "game-server",
        "7.0",
        "2026-09-30T16:20:00Z",
        &[(0x51, 803 * MIB)],
    ),
];

/// The images of the cloud.
const CLOUD: &[Image] = &[
    ("example/site", "1.4.2", "", &[(0x21, 96 * MIB)]),
    ("example/reader", "5.2", "", &[(0x61, 455 * MIB)]),
];

/// Name, version, when it was sent, and its files.
type Package = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, u64)],
);

const DEBIAN: &[Package] = &[
    (
        "lab-agent",
        "2.1.0-1",
        "2026-12-18T12:00:00Z",
        &[
            ("lab-agent_2.1.0-1_amd64.deb", 14 * MIB),
            ("lab-agent_2.1.0-1_arm64.deb", 13 * MIB),
        ],
    ),
    (
        "lab-agent",
        "2.0.3-1",
        "2026-11-21T12:00:00Z",
        &[("lab-agent_2.0.3-1_amd64.deb", 14 * MIB)],
    ),
];

const RPM: &[Package] = &[(
    "lab-agent",
    "2.1.0-1",
    "2026-12-18T12:02:00Z",
    &[("lab-agent-2.1.0-1.x86_64.rpm", 15 * MIB)],
)];

const NUGET: &[Package] = &[
    (
        "Lab.Agent",
        "2.1.0",
        "2026-12-18T12:04:00Z",
        &[("lab.agent.2.1.0.nupkg", 41 * MIB)],
    ),
    (
        "Lab.Fonts",
        "1.0.0",
        "2026-08-09T09:00:00Z",
        &[("lab.fonts.1.0.0.nupkg", 23 * MIB)],
    ),
];

fn digits(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

fn rows<'a>(kind: &str, things: impl Iterator<Item = (&'a str, &'a str, &'a str)>) -> Vec<Value> {
    let row = |(id, (name, version, sent)): (usize, (&str, &str, &str))| {
        json!({ "id": id + 1, "type": kind, "name": name, "version": version,
            "owner": { "login": "lab" }, "creator": { "login": "ana" },
            "html_url": format!("https://git.example.org/lab/-/packages/{kind}/{name}/{version}"),
            "created_at": sent })
    };
    things.enumerate().map(row).collect()
}

fn of(kind: &str) -> Option<&'static [Package]> {
    match kind {
        "debian" => Some(DEBIAN),
        "rpm" => Some(RPM),
        "nuget" => Some(NUGET),
        _ => None,
    }
}

/// The packages of the organization `lab`, under `/api/v1/packages/lab`.
pub(super) fn of_the_code_host(asked: &Asked) -> Option<Reply> {
    let rest = asked.path.strip_prefix("/api/v1/packages/lab")?;
    if rest.is_empty() {
        let kind = asked.param("type")?;
        let rows = match of(&kind) {
            Some(packages) => rows(&kind, packages.iter().map(|p| (p.0, p.1, p.2))),
            None => rows(&kind, IMAGES.iter().map(|i| (i.0, i.1, i.2))),
        };
        return Some(Reply::json(&Value::from(rows)));
    }
    // `/debian/lab%2Dagent/2%2E1%2E0%2D1/files`
    let rest = rest.replace("%2D", "-").replace("%2E", ".");
    let mut parts = rest.trim_start_matches('/').split('/');
    let (kind, name, version) = (parts.next()?, parts.next()?, parts.next()?);
    let found = of(kind)?
        .iter()
        .find(|one| (one.0, one.1) == (name, version))?;
    let file = |(n, (name, size)): (u8, &(&str, u64))| {
        let seed = found
            .1
            .bytes()
            .fold(n, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte));
        let seed = found
            .0
            .bytes()
            .fold(seed, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte));
        json!({ "id": n, "Size": size, "name": name, "sha256": digits(seed) })
    };
    let files: Vec<Value> = (0u8..).zip(found.3).map(file).collect();
    Some(Reply::json(&Value::from(files)))
}

/// The registry at the root of the fake: the images of the code host, and
/// the cloud's.
pub(super) fn registry(asked: &Asked) -> Option<Reply> {
    if let Some(name) = asked.path.strip_suffix("/tags/list") {
        let name = name.trim_start_matches('/');
        let tags: Vec<&str> = CLOUD.iter().filter(|i| i.0 == name).map(|i| i.1).collect();
        return Some(Reply::json(&json!({ "name": name, "tags": tags })));
    }
    let (name, tag) = asked
        .path
        .trim_start_matches('/')
        .split_once("/manifests/")?;
    let own = name.strip_prefix("lab/");
    let found = match own {
        Some(own) => IMAGES.iter().find(|i| (i.0, i.1) == (own, tag)),
        None => CLOUD.iter().find(|i| (i.0, i.1) == (name, tag)),
    }?;
    let layer = |(n, size): &(u8, u64)| {
        json!({ "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
            "digest": format!("sha256:{}", digits(*n)), "size": size })
    };
    let layers: Vec<Value> = std::iter::once(&BASE).chain(found.3).map(layer).collect();
    Some(Reply::json(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": { "mediaType": "application/vnd.oci.image.config.v1+json",
            "digest": format!("sha256:{}", digits(found.3[0].0.wrapping_add(0x80))), "size": 7_023 },
        "layers": layers,
    })))
}
