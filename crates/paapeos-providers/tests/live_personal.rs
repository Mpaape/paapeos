//! The adapters of the personal sections against the real products, started
//! by the scripts of `.github/live/personal` in the workflow `live.yml`.
//! Without them each test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::ports::ProviderError;

#[tokio::test]
async fn miniflux() {
    let Some(product) = live::product("miniflux") else {
        return;
    };
    let providers = |token_file: &str| {
        live::providers(&format!(
            "[[services]]\nid = \"news\"\nadapter = \"miniflux\"\nurl = '{}'\ntoken_file = '{token_file}'\n",
            product.url
        ))
    };
    let news = providers(&product.token_file()).news[0]
        .news()
        .await
        .expect("the news");

    assert_eq!(news.unread, 3, "{news:?}");
    assert_eq!(news.failing, 1, "{news:?}");
    let feeds: Vec<(&str, u64)> = news
        .feeds
        .iter()
        .map(|feed| (feed.title.as_str(), feed.unread))
        .collect();
    assert_eq!(feeds, [("Release notes", 2), ("Soon gone", 1)]);
    assert!(news.feeds[0].category.is_some(), "{news:?}");

    let titles: Vec<&str> = news.headlines.iter().map(|h| h.title.as_str()).collect();
    assert_eq!(titles, ["Second & newest", "First", "Oldest"]);
    let newest = &news.headlines[0];
    assert_eq!(newest.url.as_deref(), Some("https://example.org/notes/2"));
    assert_eq!(newest.feed, "Release notes");
    let published = newest.published.as_deref().expect("a date");
    assert!(published.starts_with("2026-12-02T10:00:00"), "{published}");

    // A key it does not know is refused, and told apart from other failures.
    let wrong = std::env::temp_dir().join(format!("paapeos-live-key-{}", std::process::id()));
    std::fs::write(&wrong, "not-a-key").expect("a file");
    let refused = providers(wrong.to_str().expect("a UTF-8 path")).news[0]
        .news()
        .await;
    std::fs::remove_file(wrong).ok();
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}
