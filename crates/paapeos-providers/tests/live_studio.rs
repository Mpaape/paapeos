//! The adapters of the studio and of the games against the real products,
//! started by the scripts of `.github/live/studio` in the workflow
//! `live.yml`. Without them each test says it was skipped and passes, and
//! proves nothing.

mod live;

use paapeos_core::games::{GamePage, GameQuery};
use paapeos_core::gaming::ComputerStatus;
use paapeos_core::ports::ProviderError;
use paapeos_core::studio::images::{ImageJob, JobState, JobTag};
use paapeos_core::studio::photos::{MediaKind, Photo};
use serde_json::{json, Value};
use std::time::Duration;

const LIBBET: &str = "Libbet and the Magic Floor";

fn names(page: &GamePage) -> Vec<&str> {
    page.games.iter().map(|game| game.name.as_str()).collect()
}

#[tokio::test]
async fn romm() {
    let Some(product) = live::product("romm") else {
        return;
    };
    let providers = live::providers(&format!(
        "[[services]]\nid = \"games\"\nadapter = \"romm\"\nurl = '{}'\ntoken_file = '{}'\n\
         [services.options]\npublic_url = 'https://games.example.org'\n",
        product.url,
        product.token_file()
    ));
    let romm = &providers.games[0];

    let library = romm.library().await.expect("the library");
    assert_eq!(library.games, 3, "{library:?}");
    let platforms: Vec<(&str, &str, u64)> = library
        .platforms
        .iter()
        .map(|p| (p.slug.as_str(), p.name.as_str(), p.games))
        .collect();
    assert_eq!(platforms, [("gb", "Game Boy", 2), ("win", "Windows", 1)]);
    assert_eq!(library.platforms[0].bytes, 2 * 32768);
    assert_eq!(library.recent.len(), 3, "{library:?}");
    assert!(library.recent.iter().all(|game| game.added.is_some()));

    let browse = |query: GameQuery| async move {
        let query = query.bounded().expect("a valid query");
        romm.browse(&query).await.expect("the games")
    };

    let all = browse(GameQuery::default()).await;
    assert_eq!((all.total, all.next_offset), (3, None), "{all:?}");
    assert_eq!(names(&all), [LIBBET, LIBBET, "Paper Boat"]);

    let found = browse(GameQuery {
        search: Some("paper".into()),
        ..GameQuery::default()
    })
    .await;
    assert_eq!((found.total, names(&found)), (1, vec!["Paper Boat"]));
    let boat = &found.games[0];
    assert_eq!(boat.platform_slug.as_deref(), Some("win"));
    // The address people open, never the one the server asks.
    let page = format!("https://games.example.org/rom/{}", boat.id);
    assert_eq!(boat.url.as_deref(), Some(page.as_str()));
    assert!(!boat.has_cover);
    let nothing = browse(GameQuery {
        search: Some("zelda".into()),
        ..GameQuery::default()
    })
    .await;
    assert_eq!((nothing.total, nothing.games.len()), (0, 0));

    // One platform, a page at a time.
    let first = browse(GameQuery {
        platform: Some("gb".into()),
        limit: Some(1),
        ..GameQuery::default()
    })
    .await;
    assert_eq!((first.total, first.next_offset), (2, Some(1)), "{first:?}");
    let second = browse(GameQuery {
        platform: Some("gb".into()),
        limit: Some(1),
        offset: 1,
        ..GameQuery::default()
    })
    .await;
    assert_eq!((second.total, second.next_offset), (2, None), "{second:?}");
    assert_ne!(first.games[0].id, second.games[0].id);
    assert_eq!(first.games[0].bytes, 32768);

    let favourites = browse(GameQuery {
        favourites: true,
        ..GameQuery::default()
    })
    .await;
    assert_eq!((favourites.total, names(&favourites)), (1, vec![LIBBET]));
    assert_eq!(favourites.games[0].favourite, Some(true));

    // The one with a cover: the small PNG RomM made of the picture uploaded.
    let covered = &favourites.games[0];
    assert!(covered.has_cover, "{covered:?}");
    let cover = romm.cover(covered.id).await.expect("the cover");
    assert_eq!(cover.content_type, "image/png");
    assert_eq!(&cover.bytes[..8], b"\x89PNG\r\n\x1a\n");
    let size = |at: usize| u32::from_be_bytes(cover.bytes[at..at + 4].try_into().unwrap());
    assert_eq!((size(16), size(20)), (120, 160));
    for id in [boat.id, 9999] {
        let none = romm.cover(id).await;
        assert!(matches!(none, Err(ProviderError::NotFound(_))), "{none:?}");
    }

    // A browser plays the Game Boy, not Windows.
    let playable = browse(GameQuery {
        playable: true,
        ..GameQuery::default()
    })
    .await;
    assert_eq!(
        (playable.total, names(&playable)),
        (2, vec![LIBBET, LIBBET])
    );
    assert!(playable
        .games
        .iter()
        .all(|game| game.playable == Some(true)));
}

#[tokio::test]
async fn immich() {
    let Some(product) = live::product("immich") else {
        return;
    };
    let providers = live::providers(&format!(
        "[[services]]\nid = \"photos\"\nadapter = \"immich\"\nurl = '{}'\ntoken_file = '{}'\n\
         [services.options]\nperson = \"ana\"\n",
        product.url,
        product.token_file()
    ));
    let photos = &providers.photos[0].library;
    let (newer, older) = (product.var("NEWER"), product.var("OLDER"));
    let ids =
        |photos: &[Photo]| -> Vec<String> { photos.iter().map(|photo| photo.id.clone()).collect() };

    let counts = photos.counts().await.expect("the counts");
    assert_eq!((counts.photos, counts.videos), (2, 0));

    // The partner's photo is the newest of the timeline, and is not here.
    let recent = photos.recent(10).await.expect("the newest");
    assert_eq!(ids(&recent), [newer.as_str(), older.as_str()], "{recent:?}");
    let newest = photos.recent(1).await.expect("the newest");
    assert_eq!(ids(&newest), [newer.as_str()], "{newest:?}");
    assert_eq!(recent[0].name, "garden.png");
    assert_eq!(recent[0].kind, MediaKind::Photo);
    let taken = recent[0].taken.as_deref().expect("a date");
    assert!(taken.starts_with("2026-12-01T10:00:00"), "{taken}");

    let albums = photos.albums().await.expect("the albums");
    assert_eq!(albums.len(), 1, "{albums:?}");
    assert_eq!((albums[0].name.as_str(), albums[0].items), ("Holidays", 2));
    assert!(albums[0].cover.is_some(), "{albums:?}");

    // Machine learning is off: the search is by file name.
    let found = photos.search("garden", 10).await.expect("the search");
    assert_eq!(ids(&found), [newer.as_str()], "{found:?}");
    let none = photos.search("mountain", 10).await.expect("the search");
    assert!(none.is_empty(), "{none:?}");

    let thumbnail = photos.thumbnail(&newer).await.expect("a thumbnail");
    assert_eq!(thumbnail.content_type, "image/webp");
    assert_eq!(&thumbnail.bytes[..4], b"RIFF");
    let theirs = photos.thumbnail(&product.var("THEIRS")).await;
    assert!(
        matches!(theirs, Err(ProviderError::NotFound(_))),
        "{theirs:?}"
    );
}

/// An image of one colour, saved: a workflow that needs no model.
fn plain_image(side: u32, color: u32) -> Value {
    json!({
        "1": { "class_type": "EmptyImage",
               "inputs": { "width": side, "height": side, "batch_size": 1, "color": color } },
        "2": { "class_type": "SaveImage",
               "inputs": { "images": ["1", 0], "filename_prefix": "paapeos" } }
    })
}

#[tokio::test]
async fn comfyui() {
    let Some(product) = live::product("comfyui") else {
        return;
    };
    let providers = live::providers(&format!(
        "[[services]]\nid = \"images\"\nadapter = \"comfyui\"\nurl = '{}'\n",
        product.url
    ));
    let studio = &providers.images[0].generator;
    let tag = JobTag {
        by: "ana".into(),
        workflow: "plain".into(),
    };
    let ended = |id: String| async move {
        live::eventually("the job", Duration::from_secs(60), || async {
            // From the moment it is accepted, a job is always somewhere.
            let job: ImageJob = studio.job(&id).await.expect("the job");
            matches!(job.state, JobState::Succeeded | JobState::Failed).then_some(job)
        })
        .await
    };

    let models = studio.models().await.expect("the models");
    assert_eq!(models, ["empty.safetensors"]);

    let id = studio
        .submit(plain_image(128, 0x00FF_0000), &tag)
        .await
        .expect("accepted");
    let job = ended(id.clone()).await;
    assert_eq!(job.state, JobState::Succeeded, "{job:?}");
    assert_eq!((job.images, job.error.as_deref()), (1, None), "{job:?}");
    assert_eq!(job.tag.as_ref(), Some(&tag));
    let (started, finished) = (
        job.started_ms.expect("a start"),
        job.finished_ms.expect("an end"),
    );
    assert!(
        started > 1_700_000_000_000 && started <= finished,
        "{job:?}"
    );

    let image = studio.image(&id, 0).await.expect("the image");
    assert_eq!(image.content_type, "image/png");
    assert_eq!(&image.bytes[..8], b"\x89PNG\r\n\x1a\n");
    // Its width and height, in the header.
    assert_eq!(&image.bytes[16..24], [0, 0, 0, 128, 0, 0, 0, 128]);
    let second = studio.image(&id, 1).await;
    assert!(matches!(second, Err(ProviderError::NotFound(_))));

    // A checkpoint that is an empty file: accepted, then it fails.
    let broken = json!({
        "1": { "class_type": "CheckpointLoaderSimple", "inputs": { "ckpt_name": "empty.safetensors" } },
        "2": { "class_type": "EmptyLatentImage", "inputs": { "width": 64, "height": 64, "batch_size": 1 } },
        "3": { "class_type": "VAEDecode", "inputs": { "samples": ["2", 0], "vae": ["1", 2] } },
        "4": { "class_type": "SaveImage", "inputs": { "images": ["3", 0], "filename_prefix": "broken" } }
    });
    let failed = ended(studio.submit(broken, &tag).await.expect("accepted")).await;
    assert_eq!(failed.state, JobState::Failed, "{failed:?}");
    assert_eq!(failed.images, 0);
    let error = failed.error.as_deref().expect("why");
    assert!(error != "failed" && error != "stopped", "{error}");
    assert!(failed.finished_ms.is_some(), "{failed:?}");

    // Newest first, with the one another program asked for, untagged.
    let jobs = studio.jobs(10).await.expect("the jobs");
    let listed: Vec<&str> = jobs.iter().map(|job| job.id.as_str()).collect();
    let other = product.var("OTHER_JOB");
    assert_eq!(listed, [failed.id.as_str(), id.as_str(), other.as_str()]);
    assert_eq!(jobs[2].tag, None);

    let refused = studio
        .submit(
            json!({ "1": { "class_type": "NoSuchNode", "inputs": {} } }),
            &tag,
        )
        .await;
    let Err(ProviderError::Invalid(why)) = refused else {
        panic!("{refused:?}");
    };
    println!("a refused workflow says: {why}");
    let unknown = studio.job("aaaaaaaa-1111-4111-8111-111111111111").await;
    assert!(matches!(unknown, Err(ProviderError::NotFound(_))));
}

/// What there is of a gaming computer without a graphics card: its state, and
/// ending what it streams, which it takes also when that is nothing. No
/// application is started, since only a paired client starts one.
#[tokio::test]
async fn sunshine() {
    let Some(product) = live::product("sunshine") else {
        return;
    };
    let computer = |username: &str, certificate: &str| {
        let providers = live::providers(&format!(
            "[[services]]\nid = \"tower\"\nadapter = \"sunshine\"\nurl = '{}'\ntoken_file = '{}'\n\
             [services.options]\napps = [\"Desktop\"]\nusername = \"{username}\"\n{certificate}",
            product.url,
            product.token_file()
        ));
        providers.gaming[0].provider.clone()
    };
    let pinned = format!("certificate_file = '{}'\n", product.var("CERTIFICATE_FILE"));
    let tower = computer("admin", &pinned);
    let state = tower.state().await.expect("what it is doing");
    assert_eq!(state.status, ComputerStatus::Free);
    assert!(state.client_id.is_some(), "{state:?}");
    tower.release().await.expect("it takes the call");
    let state = tower.state().await.expect("what it is doing");
    assert_eq!(state.status, ComputerStatus::Free);

    // Its certificate is its own: without the copy nothing is sent to it.
    let unknown = computer("admin", "").release().await;
    assert!(
        matches!(unknown, Err(ProviderError::Unreachable(_))),
        "{unknown:?}"
    );
    let stranger = computer("somebody", &pinned).release().await;
    assert!(
        matches!(stranger, Err(ProviderError::Unauthorized(_))),
        "{stranger:?}"
    );
}
