//! What updates read outside a cluster: the libraries inside real images, in
//! the registry `.github/live/updates/contents.sh` fills, and the project's
//! own index, signed by its release. Without them each test says it was
//! skipped and passes, and proves nothing.

mod live;

use paapeos_core::config::Config;
use paapeos_core::updates::index::PROJECT;
use paapeos_core::updates::packages::{Ecosystem, PackageReport};
use paapeos_core::updates::{ImageRef, IndexPlace, Indexes as _, Trust, UpdatesSettings};
use paapeos_providers::http::HttpSettings;
use paapeos_providers::releases::SignedReleases;
use paapeos_providers::updates::index::HttpIndexes;
use std::sync::Arc;

/// The libraries of `report` with their versions, and nothing of the
/// system's.
fn libraries(report: &PackageReport) -> Vec<(Ecosystem, &str, &str)> {
    report
        .packages
        .iter()
        .filter_map(|p| Some((p.ecosystem?, p.name.as_str(), p.version.as_str())))
        .collect()
}

#[tokio::test]
async fn contents() {
    let Some(product) = live::product("contents") else {
        return;
    };
    let host = product.var("HOST");
    let config = Config::from_toml(&format!(
        "[updates]\nenabled = true\n[updates.sources]\nimage_contents = true\n\
         [[updates.registries]]\nhost = '{host}'\nallow_http = true\n"
    ))
    .expect("a valid file");
    let built = paapeos_providers::updates::build(
        &config.updates,
        &config.services,
        &HttpSettings::default(),
    )
    .expect("it builds");
    let reader = built.contents.expect("a reader of images");
    let read = |system: &str| {
        let image: ImageRef = format!("{host}/lab/{system}:1").parse().expect("an image");
        let digest = product.var(&format!("{}_DIGEST", system.to_uppercase()));
        let reader = reader.clone();
        async move {
            reader
                .packages(&image, &digest)
                .await
                .expect("its packages")
        }
    };

    let alpine = read("alpine").await;
    assert_eq!(
        (alpine.os.id.as_str(), alpine.format.as_str()),
        ("alpine", "apk")
    );
    assert!(alpine.packages.iter().any(|p| p.name == "py3-urllib3"));
    assert_eq!(
        libraries(&alpine),
        [
            (Ecosystem::Python, "idna", "3.6"),
            (Ecosystem::Rust, "itoa", "1.0.9"),
            (Ecosystem::Node, "minimist", "1.2.5"),
        ]
    );
    assert_eq!(alpine.unread, None);

    let rocky = read("rocky").await;
    assert_eq!(rocky.os.id, "rocky");
    assert_eq!(libraries(&rocky), [(Ecosystem::Python, "idna", "3.6")]);
    let unread = rocky.unread.expect("the packages of rpm are not read");
    assert!(unread.contains("no dpkg or apk database"), "{unread}");
}

#[tokio::test]
async fn index() {
    if live::product("index").is_none() {
        return;
    }
    let releases = Arc::new(SignedReleases::new(None, None).expect("the project's releases"));
    let indexes = HttpIndexes::new(
        &UpdatesSettings::default(),
        None,
        None,
        releases,
        &HttpSettings::default(),
    )
    .expect("it builds");
    let read = indexes.read(&IndexPlace::Project).await.expect("the index");
    assert_eq!(read.index.id, PROJECT);
    assert!(!read.index.entries.is_empty());
    let Trust::Signed { signer, release } = &read.trust else {
        panic!("nobody signed it: {:?}", read.trust);
    };
    eprintln!("signed by {signer}, as {release}");
    for entry in &read.index.entries {
        eprintln!("{} {}", entry.key, entry.version);
    }
    assert_eq!(read.index.release.as_deref(), Some(release.as_str()));
}
