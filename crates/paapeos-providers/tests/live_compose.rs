//! Updates of a Compose project against a real engine, a real registry and
//! the real `docker compose` that `.github/live/updates/compose.sh` starts.
//! Without them the test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::config::Config;
use paapeos_core::updates::{ImageRef, Installed, ItemRef, Updater};
use paapeos_providers::http::HttpSettings;
use std::sync::Arc;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(90);

async fn healthy(updater: &Arc<dyn Updater>, item: &ItemRef) {
    live::eventually("a healthy service", LIMIT, || async {
        updater.health(item).await.ok().filter(|h| h.healthy())
    })
    .await;
}

#[tokio::test]
async fn compose() {
    let Some(product) = live::product("compose") else {
        return;
    };
    let project = product.var("PROJECT");
    let config = Config::from_toml(&format!(
        "[[services]]\nid = 'nas'\nadapter = 'docker'\nurl = '{}'\n\
         [updates]\nenabled = true\napply = true\n\
         [[updates.compose]]\nservice = 'nas'\nproject = 'shop'\n\
         files = ['{project}/compose.yaml', '{project}/more.yaml']\n",
        product.url
    ))
    .expect("a valid file");
    let built = paapeos_providers::updates::build(
        &config.updates,
        &config.services,
        &HttpSettings::default(),
    )
    .expect("it builds");
    let (inventory, updater) = (built.inventories[0].1.clone(), built.updaters[0].clone());
    let web: ItemRef = "image:nas/shop/web".parse().expect("an item");
    let image = |version: &str, digest: &str| {
        format!(
            "{}:{version}@{}",
            product.var("IMAGE"),
            product.var(&format!("{digest}_DIGEST"))
        )
    };
    let file = format!("{project}/compose.yaml");
    let read = || std::fs::read_to_string(&file).expect("the file");
    let written = read();

    // Every service is an item, with the digest its registry knows.
    let items = inventory.installed().await.expect("the items");
    let names: Vec<String> = items.iter().map(|i| i.item.to_string()).collect();
    assert_eq!(
        names,
        [
            "image:nas/shop/cache",
            "image:nas/shop/once",
            "image:nas/shop/web"
        ]
    );
    assert!(items[0].traits.stateful && !items[2].traits.stateful);
    assert_eq!(items[1].health, None, "a job that ended");
    let Installed::Image { running, .. } = &items[2].installed else {
        panic!("not an image");
    };
    assert_eq!(running.as_deref(), Some(&*product.var("OLD_DIGEST")));

    // An update rewrites one text, and the service runs the new version.
    let old = format!("{}:1.0.0", product.var("IMAGE"));
    assert_eq!(updater.current(&web).await.expect("its image"), old);
    let new = image("1.0.1", "NEW");
    updater.apply(&web, &new).await.expect("applied");
    healthy(&updater, &web).await;
    let updated = written.replacen(&old, &new, 1);
    assert_ne!(updated, written);
    assert_eq!(read(), updated);
    assert_eq!(updater.current(&web).await.expect("its image"), new);
    let items = inventory.installed().await.expect("the items");
    let Installed::Image {
        image: runs,
        running,
    } = &items[2].installed
    else {
        panic!("not an image");
    };
    assert_eq!(*runs, new.parse::<ImageRef>().expect("an image"));
    assert_eq!(running.as_deref(), Some(&*product.var("NEW_DIGEST")));

    // A version that crashes is seen, and put back with the file.
    let broken = image("1.0.2", "BROKEN");
    updater.apply(&web, &broken).await.expect("applied");
    live::eventually("a failing service", LIMIT, || async {
        updater.health(&web).await.ok().filter(|h| h.failing)
    })
    .await;
    assert!(read().contains(&broken));
    updater.apply(&web, &new).await.expect("put back");
    healthy(&updater, &web).await;
    assert_eq!(read(), updated);

    // A version that does not exist changes nothing.
    let missing = format!("{}:9.9.9", product.var("IMAGE"));
    let error = updater.apply(&web, &missing).await.expect_err("no image");
    println!("a version that does not exist: {error}");
    assert_eq!(read(), updated);
    assert_eq!(updater.current(&web).await.expect("its image"), new);
    healthy(&updater, &web).await;

    // An image from a variable, and files edited since, are refused.
    let once: ItemRef = "image:nas/shop/once".parse().expect("an item");
    let error = updater
        .apply(&once, "busybox:1.36")
        .await
        .expect_err("a variable")
        .to_string();
    assert!(error.contains("comes from a variable"), "{error}");
    assert_eq!(read(), updated);
    let edited = updated.replace("interval: 1s", "interval: 2s");
    std::fs::write(&file, &edited).expect("written");
    let error = updater
        .apply(&web, &old)
        .await
        .expect_err("edited since")
        .to_string();
    assert!(error.contains("do not say what web runs"), "{error}");
    assert_eq!(read(), edited);
}
