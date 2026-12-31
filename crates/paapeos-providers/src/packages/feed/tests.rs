use super::*;
use crate::fake::{client, Fake, Reply};

fn at(url: &str, options: &str) -> Result<Feed, String> {
    let raw = format!(
        "[[services]]\nid = \"shop\"\nadapter = \"nuget\"\nurl = \"{url}\"\n[services.options]\n{options}"
    );
    let config = paapeos_core::config::Config::from_toml(&raw).expect("a valid file");
    Feed::new(client(), &config.services[0])
}

/// The service index a feed of version 3 at `base` has.
fn index(base: &str) -> Reply {
    Reply::json(
        serde_json::json!({ "version": "3.0.0", "resources": [
            { "@id": format!("{base}/query"), "@type": "SearchQueryService" },
            { "@id": format!("{base}/package"), "@type": "PackageBaseAddress/3.0.0" },
        ]})
        .to_string(),
    )
}

/// What the answers of a feed point to: its files, on a port of their own.
async fn files() -> Fake {
    Fake::start(vec![
        ("GET /query", Reply::fixture("nuget", "v3-search.json")),
        (
            "GET /package/tool.lab/index.json",
            Reply::fixture("nuget", "v3-versions.json"),
        ),
        (
            "HEAD /package/tool.lab/2.0.0/tool.lab.2.0.0.nupkg",
            Reply::json("twelve bytes"),
        ),
        (
            "HEAD /package/tool.lab/2.1.0-beta.1/tool.lab.2.1.0-beta.1.nupkg",
            Reply::status(405),
        ),
        (
            "GET /package/tool.lab/2.1.0-beta.1/tool.lab.2.1.0-beta.1.nupkg",
            Reply::json("bytes"),
        ),
    ])
    .await
}

const VERSIONS: [&str; 2] = [
    "nupkg:shop/Tool.Lab@2.0.0",
    "nupkg:shop/Tool.Lab@2.1.0-beta.1",
];

fn held(page: &Page) -> Vec<String> {
    let mut held: Vec<String> = page
        .held
        .iter()
        .map(|one| one.package.to_string())
        .collect();
    held.sort_unstable();
    held
}

#[tokio::test]
async fn version_3_is_searched_and_its_files_say_their_size() {
    let files = files().await;
    let feed = Fake::start(vec![("GET /v3/index.json", index(&files.url))]).await;
    let url = format!("{}/v3/index.json", feed.url);
    let all = at(&url, "").unwrap();
    let page = all.list(PackageKind::Nupkg, None).await.unwrap();
    assert_eq!(
        (held(&page), page.next),
        (VERSIONS.map(String::from).to_vec(), None)
    );
    let tool: PackageRef = VERSIONS[0].parse().unwrap();
    let contents = all.contents(&tool).await.unwrap();
    assert_eq!(contents.size(), Some(12));
    assert_eq!(contents.digest(), None, "it says no sum");
    // Without a route for HEAD, the file itself says it.
    let beta: PackageRef = VERSIONS[1].parse().unwrap();
    assert_eq!(all.contents(&beta).await.unwrap().size(), Some(5));
    // The index is asked once for the search and every size.
    assert_eq!(feed.seen().len(), 1);

    let named = at(&url, "names = [\"Tool.Lab\"]").unwrap();
    let page = named.list(PackageKind::Nupkg, None).await.unwrap();
    assert_eq!(held(&page), VERSIONS);
    let gone = at(&url, "names = [\"Other\"]").unwrap();
    let error = gone.list(PackageKind::Nupkg, None).await.unwrap_err();
    assert!(error.message().contains("Other is not there"), "{error}");
}

#[tokio::test]
async fn version_2_says_the_size_and_the_sum() {
    let feed = Fake::start(vec![
        (
            "GET /api/v2/Packages()",
            Reply::fixture("nuget", "v2-packages.xml"),
        ),
        (
            "GET /api/v2/FindPackagesById()",
            Reply::fixture("nuget", "v2-by-id.xml"),
        ),
        (
            "GET /api/v2/Packages(Id='Tool.Lab',Version='2.0.0')",
            Reply::fixture("nuget", "v2-entry.xml"),
        ),
    ])
    .await;
    let url = format!("{}/api/v2/", feed.url);
    for options in ["", "names = [\"Tool.Lab\"]"] {
        let page = at(&url, options)
            .unwrap()
            .list(PackageKind::Nupkg, None)
            .await
            .unwrap();
        assert_eq!(held(&page), VERSIONS, "{options}");
        assert!(page.held.iter().all(|one| one.sent_at.is_some()));
    }
    let tool: PackageRef = VERSIONS[0].parse().unwrap();
    let contents = at(&url, "").unwrap().contents(&tool).await.unwrap();
    assert!(contents.size().is_some_and(|size| size > 0));
}

#[test]
fn an_entry_of_the_public_feed_is_read() {
    let text = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:d="http://schemas.microsoft.com/ado/2007/08/dataservices" xmlns:m="http://schemas.microsoft.com/ado/2007/08/dataservices/metadata">
  <link rel="next" href="https://feed.example.org/api/v2/Packages()?$skip=1" />
  <entry>
    <title type="text">tool</title>
    <m:properties>
      <d:Version>1.0.0</d:Version>
      <d:Published m:type="Edm.DateTime">2026-01-02T03:04:05.67</d:Published>
      <d:PackageHash>3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==</d:PackageHash>
      <d:PackageHashAlgorithm>SHA512</d:PackageHashAlgorithm>
      <d:PackageSize m:type="Edm.Int64">3</d:PackageSize>
    </m:properties>
  </entry>
</feed>"#;
    let (read, more) = entries(text).unwrap();
    assert!(more);
    assert_eq!(read.len(), 1);
    let one = &read[0];
    assert_eq!((one.id.as_str(), one.size), ("tool", Some(3)));
    assert_eq!(one.published.as_deref(), Some("2026-01-02T03:04:05.67Z"));
    let sum = one.sum.as_ref().expect("a sum");
    assert!(sum.as_str().starts_with("sha512:ddaf35a193617aba"));
    assert!(entries("{}").is_err());
}

#[test]
fn a_moment_that_is_none_is_left_out() {
    assert_eq!(moment("1900-01-01T00:00:00"), None);
    let zoned = "2026-01-02T03:04:05-03:00";
    assert_eq!(moment(zoned).as_deref(), Some(zoned));
    assert_eq!(moment("2026-01-02"), None);
    assert_eq!(in_address("1.0.0-Beta.1+build.5"), "1.0.0-beta.1");
}

#[test]
fn a_password_needs_its_user() {
    let raw = "[[services]]\nid = \"shop\"\nadapter = \"nuget\"\nurl = \"https://feed.example.org\"\ntoken_file = \"/run/k\"\n";
    let config = paapeos_core::config::Config::from_toml(raw).expect("a valid file");
    assert!(Feed::new(client(), &config.services[0]).is_err());
}
