use super::*;
use crate::fake::{client, Fake, Reply};

fn at(url: &str, options: &str) -> Result<Option<ForgejoPackages>, String> {
    let raw = format!(
        "[[services]]\nid = \"nas\"\nadapter = \"forgejo\"\nurl = \"{url}\"\n[services.options]\n{options}"
    );
    let config = paapeos_core::config::Config::from_toml(&raw).expect("a valid file");
    ForgejoPackages::new(client(), &config.services[0], &HttpSettings::default())
}

fn lab(url: &str) -> ForgejoPackages {
    at(url, "packages = \"Lab\"").unwrap().expect("an owner")
}

#[tokio::test]
async fn the_packages_of_an_owner_are_listed_with_who_sent_them() {
    let fake = Fake::start(vec![(
        "GET /api/v1/packages/Lab",
        Reply::fixture("forgejo-packages", "list-debian.json"),
    )])
    .await;
    let page = lab(&fake.url).list(PackageKind::Deb, None).await.unwrap();
    assert_eq!((page.held.len(), page.left_out, page.next), (1, 0, None));
    let one = &page.held[0];
    assert_eq!(one.package.to_string(), "deb:nas/tool@1:2.0-1");
    assert_eq!(one.sent_by.as_deref(), Some("ana"));
    assert!(one.sent_at.is_some() && one.url.is_some());
    // The same row as an image: with its owner, in lower case.
    let row = serde_json::json!({ "name": "team/site", "version": "1.0.0" });
    let image = lab(&fake.url).held(PackageKind::Image, &row).unwrap();
    assert_eq!(image.package.name(), "lab/team/site");
}

#[tokio::test]
async fn a_package_is_its_files_and_nothing_beside_them() {
    let fake = Fake::start(vec![
        (
            "GET /api/v1/packages/Lab/debian/tool/1%3A2%2E0%2D1/files",
            Reply::fixture("forgejo-packages", "files-debian.json"),
        ),
        (
            "GET /api/v1/packages/Lab/nuget/Tool%2ELab/2%2E0%2E0/files",
            Reply::fixture("forgejo-packages", "files-nuget.json"),
        ),
    ])
    .await;
    let own = lab(&fake.url);
    let mut tool = own
        .contents(&"deb:nas/tool@1:2.0-1".parse().unwrap())
        .await
        .unwrap();
    tool.platforms.sort_unstable();
    assert_eq!(tool.platforms, ["amd64", "arm64"]);
    assert!(tool.size().is_some_and(|size| size > 0), "{tool:?}");
    assert!(tool.parts.iter().all(|part| part.sum.is_some()));
    // The description beside it is no package.
    let feed = own
        .contents(&"nupkg:nas/Tool.Lab@2.0.0".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(feed.parts.len(), 1);
    assert!(feed.digest().is_some());
}

#[tokio::test]
async fn a_full_page_leads_to_the_next() {
    let row = r#"{ "name": "tool", "version": "1" }"#;
    let full = format!("[{}]", vec![row; PAGE_SIZE].join(","));
    let fake = Fake::start(vec![("GET /api/v1/packages/Lab", Reply::json(full))]).await;
    let page = lab(&fake.url).list(PackageKind::Rpm, None).await.unwrap();
    assert_eq!(page.next.as_deref(), Some("2"));
    let page = lab(&fake.url).list(PackageKind::Rpm, Some("2")).await;
    assert_eq!(page.unwrap().next.as_deref(), Some("3"));
}

#[test]
fn packages_are_read_only_of_the_owner_that_is_named() {
    assert!(at("https://git.example.org", "").unwrap().is_none());
    for wrong in [
        "limit_gb = 5",
        "packages = \"../x\"",
        "packages = \"Lab\"\ndistribution = \"a b\"",
        "packages = \"Lab\"\nrpm_group = \"../../x\"",
    ] {
        assert!(at("https://git.example.org", wrong).is_err(), "{wrong}");
    }
}

#[tokio::test]
async fn the_lines_are_of_the_address_of_the_devices() {
    let options =
        "packages = \"Lab\"\npublic_url = \"https://git.example.org\"\nrpm_group = \"rocky/el9\"";
    let own = at("http://git.apps.svc:3000", options).unwrap().unwrap();
    assert_eq!(own.image_host().as_deref(), Some("git.example.org"));
    let mut said = String::new();
    for offer in own.offers().await.unwrap() {
        assert!(!offer.takes && offer.deletion == paapeos_core::packages::Deletion::None);
        let ways = own.ways(offer.kind, None).await.unwrap();
        said.push_str(&serde_json::to_string(&ways).unwrap());
    }
    for line in [
        "https://git.example.org/api/packages/Lab/debian stable main",
        "https://git.example.org/api/packages/Lab/rpm/rocky/el9.repo",
        "--source=https://git.example.org/api/packages/Lab/nuget",
    ] {
        assert!(said.contains(line), "{line}: {said}");
    }
    assert!(!said.contains("apps.svc"));
}
