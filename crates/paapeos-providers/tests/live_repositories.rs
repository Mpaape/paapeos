//! The repositories of packages and images (ADR 91) against the real
//! products, started by the scripts of `.github/live/repositories` in the
//! workflow `live.yml`. Without them each test says it was skipped and
//! passes, and proves nothing.

mod live;

use paapeos_core::packages::{
    Contents, Held, Lists, PackageKind, PackageRef, PackageRepository, Room,
};
use std::sync::Arc;

/// Everything `repository` holds of `kind`, page by page, and how many pages
/// that was.
async fn everything(
    repository: &Arc<dyn PackageRepository>,
    kind: PackageKind,
) -> (Vec<Held>, usize) {
    let (mut held, mut pages, mut after) = (Vec::new(), 0, None);
    loop {
        let page = repository.list(kind, after.as_deref()).await;
        let page = page.unwrap_or_else(|error| panic!("{kind:?}: {error}"));
        assert_eq!(page.left_out, 0);
        held.extend(page.held);
        pages += 1;
        assert!(pages < 100, "it never ends");
        match page.next {
            Some(next) => after = Some(next),
            None => return (held, pages),
        }
    }
}

fn names(held: &[Held]) -> Vec<String> {
    let mut names: Vec<String> = held.iter().map(|one| one.package.to_string()).collect();
    names.sort_unstable();
    names
}

async fn contents(repository: &Arc<dyn PackageRepository>, package: &str) -> Contents {
    let package: PackageRef = package.parse().expect("a reference");
    let read = repository.contents(&package).await;
    read.unwrap_or_else(|error| panic!("{package}: {error}"))
}

fn entry(adapter: &str, url: &str, more: &str) -> Arc<dyn PackageRepository> {
    let entry =
        format!("[[services]]\nid = \"nas\"\nadapter = \"{adapter}\"\nurl = '{url}'\n{more}");
    live::providers(&entry).packages[0].port.clone()
}

#[tokio::test]
async fn registry() {
    let Some(product) = live::product("registry") else {
        return;
    };
    let all = entry("oci", &product.url, "");
    let (held, pages) = everything(&all, PackageKind::Image).await;
    assert_eq!((held.len(), pages), (26, 2), "{:?}", names(&held));

    let first = contents(&all, "image:nas/lab/site@1.0.0").await;
    assert_eq!(first.platforms, ["linux/amd64", "linux/arm64"]);
    // Of each platform a configuration, two layers and its description; and
    // the root, last.
    assert_eq!(first.parts.len(), 9);
    assert!(first.digest().is_some());
    let copy = contents(&all, "image:nas/many/copy-01@1").await;
    assert_eq!(first.same(&copy), Some(true));

    // The layer every version has takes its room once.
    let mut kept = Vec::new();
    for one in held {
        let contents = Some(all.contents(&one.package).await.expect("its contents"));
        kept.push(paapeos_core::packages::Kept {
            held: one,
            contents,
        });
    }
    let whole = Room::of(&kept, None, None);
    let alone = first.size().expect("every size is said");
    assert!(!whole.at_least);
    assert!(whole.bytes() > alone && whole.bytes() < 2 * alone + alone / 2);

    let named = entry(
        "oci",
        &product.url,
        "[services.options]\nimages = [\"lab/site\"]\n",
    );
    assert_eq!(named.offers().await.unwrap()[0].lists, Lists::Named);
    let (held, _) = everything(&named, PackageKind::Image).await;
    assert_eq!(
        names(&held),
        ["image:nas/lab/site@1.0.0", "image:nas/lab/site@1.1.0"]
    );
}

#[tokio::test]
async fn forgejo() {
    let Some(product) = live::product("forgejo") else {
        return;
    };
    let signed = format!(
        "token_file = '{}'\n[services.options]\n",
        product.token_file()
    );
    let own = entry(
        "forgejo",
        &product.url,
        &format!("{signed}packages = \"Lab\"\n"),
    );

    let (images, _) = everything(&own, PackageKind::Image).await;
    assert!(names(&images).contains(&"image:nas/lab/team/site@1.0.0".to_string()));
    assert!(images
        .iter()
        .all(|one| one.sent_by.as_deref() == Some("ana")));
    let image = contents(&own, "image:nas/lab/team/site@1.0.0").await;
    assert_eq!(image.platforms, ["linux/amd64", "linux/arm64"]);
    assert!(image.size().is_some_and(|size| size > 0));

    for (kind, package, platforms) in [
        (
            PackageKind::Deb,
            "deb:nas/tool@1:2.0-1",
            vec!["amd64", "arm64"],
        ),
        (PackageKind::Rpm, "rpm:nas/tool@2.0-1", vec!["noarch"]),
    ] {
        let (held, _) = everything(&own, kind).await;
        assert_eq!(names(&held), [package]);
        let mut contents = contents(&own, package).await;
        contents.platforms.sort_unstable();
        assert_eq!(contents.platforms, platforms);
        assert_eq!(contents.parts.len(), platforms.len());
        assert!(contents.parts.iter().all(|part| part.sum.is_some()));
        assert!(contents.size().is_some_and(|size| size > 0));
    }

    // Its NuGet packages, by its own API and as the feeds it serves.
    let versions = [
        "nupkg:nas/Tool.Lab@2.0.0",
        "nupkg:nas/Tool.Lab@2.1.0-beta.1",
    ];
    let (held, _) = everything(&own, PackageKind::Nupkg).await;
    assert_eq!(names(&held), versions);
    let direct = contents(&own, versions[0]).await;
    let feed = format!("{}/api/packages/Lab/nuget", product.url);
    let user = format!("{signed}username = \"ana\"\n");
    for url in [format!("{feed}/index.json"), feed] {
        let all = entry("nuget", &url, &user);
        let (held, _) = everything(&all, PackageKind::Nupkg).await;
        assert_eq!(names(&held), versions, "{url}");
        let named = entry("nuget", &url, &format!("{user}names = [\"Tool.Lab\"]\n"));
        let (held, _) = everything(&named, PackageKind::Nupkg).await;
        assert_eq!(names(&held), versions, "{url}");
        let read = contents(&all, versions[0]).await;
        // What a feed of version 2 says counts the description beside it.
        assert!(
            read.size().is_some() && read.size() >= direct.size(),
            "{url}"
        );
        if let Some(same) = read.same(&direct) {
            assert!(same, "{url}");
        }
    }

    // Every kind has its lines, and none holds the credential.
    let secret = std::fs::read_to_string(product.token_file()).expect("the token");
    for kind in PackageKind::ALL {
        let ways = own.ways(kind, None).await.expect("the lines");
        assert!(!ways.is_empty(), "{kind:?}");
        let said = serde_json::to_string(&ways).unwrap();
        assert!(!said.contains(secret.trim()));
    }
}
