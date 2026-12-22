//! The adapters of the personal sections against the real products, started
//! by the scripts of `.github/live/personal` in the workflow `live.yml`.
//! Without them each test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::personal::finance::AccountKind;
use paapeos_core::personal::fitness::{Impression, WeightUnit};
use paapeos_core::personal::reading::ShelfKind;
use paapeos_core::ports::{ProviderError, Providers};
use std::future::Future;

/// The adapter for the product at `url`, asked with the key in `token_file`.
fn entry(adapter: &str, url: &str, token_file: &str) -> Providers {
    live::providers(&format!(
        "[[services]]\nid = \"live\"\nadapter = \"{adapter}\"\nurl = '{url}'\ntoken_file = '{token_file}'\n"
    ))
}

/// A key the product does not know is refused, and told apart from other
/// failures.
async fn refused<T, F, Fut>(name: &str, key: &str, ask: F)
where
    T: std::fmt::Debug,
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<T, ProviderError>>,
{
    let file = std::env::temp_dir().join(format!("paapeos-live-{name}-{}", std::process::id()));
    std::fs::write(&file, key).expect("a file");
    let answer = ask(file.to_str().expect("a UTF-8 path").to_string()).await;
    std::fs::remove_file(file).ok();
    assert!(
        matches!(answer, Err(ProviderError::Unauthorized(_))),
        "{answer:?}"
    );
}

#[tokio::test]
async fn miniflux() {
    let Some(product) = live::product("miniflux") else {
        return;
    };
    let news = entry("miniflux", &product.url, &product.token_file()).news[0]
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

    refused("miniflux", "not-a-key", |file| async move {
        entry("miniflux", &product.url, &file).news[0].news().await
    })
    .await;
}

#[tokio::test]
async fn firefly_iii() {
    let Some(product) = live::product("firefly-iii") else {
        return;
    };
    let finance = entry("firefly-iii", &product.url, &product.token_file()).finance[0]
        .finance()
        .await
        .expect("the accounts");

    // The closed account is left out, and the second page is there.
    assert_eq!(finance.accounts.len(), 104);
    let account = |name: &str| {
        let account = finance
            .accounts
            .iter()
            .find(|account| account.name == name)
            .unwrap_or_else(|| panic!("no account {name}"));
        let balance = &account.balance;
        (
            account.kind,
            format!("{} {}", balance.amount, balance.currency.as_str()),
            balance.places,
            account.counted,
        )
    };
    // 1234.56 at first, 1.11 paid since.
    assert_eq!(
        account("Everyday"),
        (AccountKind::Checking, "1233.45 EUR".to_string(), 2, true)
    );
    assert_eq!(
        account("Kept apart"),
        (AccountKind::Savings, "5000 EUR".to_string(), 2, false)
    );
    assert_eq!(
        account("Wallet"),
        (AccountKind::Cash, "0.1 EUR".to_string(), 2, true)
    );
    assert_eq!(
        account("Card"),
        (AccountKind::CreditCard, "-3.5 USD".to_string(), 2, true)
    );
    assert_eq!(
        account("Jar 100"),
        (AccountKind::Shared, "1 EUR".to_string(), 2, false)
    );
    let totals: Vec<String> = finance
        .totals
        .iter()
        .map(|total| format!("{} {}", total.amount, total.currency.as_str()))
        .collect();
    assert_eq!(totals, ["1233.55 EUR", "-3.5 USD"]);

    refused("firefly-iii", "not-a-key", |file| async move {
        entry("firefly-iii", &product.url, &file).finance[0]
            .finance()
            .await
    })
    .await;
}

#[tokio::test]
async fn wger() {
    let Some(product) = live::product("wger") else {
        return;
    };
    let fitness = entry("wger", &product.url, &product.token_file()).fitness[0]
        .fitness()
        .await
        .expect("the weighings and workouts");

    assert_eq!(fitness.unit, WeightUnit::Kg);
    // The 30 newest of 31, and the 20 newest of 21.
    assert_eq!(fitness.weighings.len(), 30);
    let weighing = |index: usize| {
        let weighing = &fitness.weighings[index];
        (weighing.date.as_str(), weighing.weight.to_string())
    };
    assert_eq!(weighing(0), ("2026-10-31", "80.31".to_string()));
    assert_eq!(weighing(29), ("2026-10-02", "80.02".to_string()));
    assert_eq!(fitness.workouts.len(), 20);
    let workout = |index: usize| {
        let workout = &fitness.workouts[index];
        (workout.date.as_str(), workout.impression)
    };
    assert_eq!(workout(0), ("2026-11-21", Impression::Good));
    assert_eq!(workout(1), ("2026-11-20", Impression::Bad));
    assert_eq!(workout(19), ("2026-11-02", Impression::Neutral));

    refused("wger", "not-a-key", |file| async move {
        entry("wger", &product.url, &file).fitness[0]
            .fitness()
            .await
    })
    .await;
}

#[tokio::test]
async fn kavita() {
    let Some(product) = live::product("kavita") else {
        return;
    };
    let library = entry("kavita", &product.url, &product.token_file()).reading[0]
        .library()
        .await
        .expect("the library");

    assert_eq!(library.shelves.len(), 1, "{library:?}");
    assert_eq!(library.shelves[0].name, "Manga");
    assert_eq!(library.shelves[0].kind, ShelfKind::Manga);
    assert_eq!(library.reading.len(), 1, "{library:?}");
    let title = &library.reading[0];
    assert_eq!(title.name, "The Example Saga");
    assert_eq!(title.library.as_deref(), Some("Manga"));
    assert_eq!((title.pages_read, title.pages), (2, 5));
    assert_eq!(title.percent(), Some(40));
    let read = title.last_read.as_deref().expect("when it was read");
    assert!(read.starts_with("20"), "{read}");

    // One that looks like a key, and one that does not.
    for key in ["notakeyofanybody", "not-a-key"] {
        let url = &product.url;
        refused("kavita", key, |file| async move {
            entry("kavita", url, &file).reading[0].library().await
        })
        .await;
    }
}
