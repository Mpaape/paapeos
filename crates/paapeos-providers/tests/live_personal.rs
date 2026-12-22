//! The adapters of the personal sections against the real products, started
//! by the scripts of `.github/live/personal` in the workflow `live.yml`.
//! Without them each test says it was skipped and passes, and proves nothing.

mod live;

mod miniflux {
    use crate::live;
    use paapeos_core::ports::ProviderError;

    #[tokio::test]
    async fn unread_entries_their_feeds_and_a_failing_feed_are_read() {
        let Some(product) = live::product("miniflux") else {
            return;
        };
        let providers = product.build("miniflux", Some(&product.token_file()), "");
        let news = providers.news[0].news().await.expect("the news");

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
    }

    #[tokio::test]
    async fn a_key_it_does_not_know_is_refused() {
        let Some(product) = live::product("miniflux") else {
            return;
        };
        let wrong = std::env::temp_dir().join(format!("paapeos-live-key-{}", std::process::id()));
        std::fs::write(&wrong, "not-a-key").expect("a file");
        let providers = product.build("miniflux", Some(&wrong), "");
        let error = providers.news[0].news().await.expect_err("refused");
        std::fs::remove_file(wrong).ok();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error:?}");
    }
}
