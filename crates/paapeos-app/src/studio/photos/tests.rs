//! Photos are their person's: an operator, a machine and an anonymous
//! caller see none of them.

use super::*;
use paapeos_core::model::{Principal, Role};
use paapeos_core::ports::{ProviderResult, Providers};
use paapeos_core::studio::photos::{Album, MediaKind, Photo, PhotoCounts, PhotoLibrary, Thumbnail};
use std::sync::Arc;
use std::time::Duration;

struct Library(&'static str);

#[paapeos_core::async_trait]
impl PhotoLibrary for Library {
    async fn counts(&self) -> ProviderResult<PhotoCounts> {
        Ok(PhotoCounts {
            photos: 3,
            videos: 1,
        })
    }
    async fn recent(&self, _limit: usize) -> ProviderResult<Vec<Photo>> {
        Ok(vec![Photo {
            id: format!("{}-1", self.0),
            kind: MediaKind::Photo,
            name: format!("{}.jpg", self.0),
            taken: None,
            favorite: false,
            duration_ms: None,
        }])
    }
    async fn albums(&self) -> ProviderResult<Vec<Album>> {
        Ok(Vec::new())
    }
    async fn search(&self, query: &str, _limit: usize) -> ProviderResult<Vec<Photo>> {
        Ok(self
            .recent(1)
            .await?
            .into_iter()
            .filter(|photo| photo.name.contains(query))
            .collect())
    }
    async fn thumbnail(&self, id: &str) -> ProviderResult<Thumbnail> {
        if id.starts_with(self.0) {
            Ok(Thumbnail {
                content_type: "image/jpeg".into(),
                bytes: vec![0xff, 0xd8],
            })
        } else {
            Err(ProviderError::NotFound("no".into()))
        }
    }
}

fn service() -> Service {
    let account = |person: &str, library: &'static str| PhotoAccount {
        service: format!("photos-{person}"),
        name: "Photos".into(),
        person: person.into(),
        library: Arc::new(Library(library)),
    };
    let providers = Providers {
        photos: vec![account("alice", "alice"), account("bob", "bob")],
        ..Providers::default()
    };
    Service::new(providers, Vec::new(), Duration::from_secs(2))
}

fn who(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

#[tokio::test]
async fn each_person_sees_only_their_own_library() {
    let service = service();
    let alice = who("alice", Role::Viewer);
    let view = service.photos(&alice).await;
    assert!(view.configured);
    assert_eq!(view.libraries.len(), 1);
    assert_eq!(view.libraries[0].service, "photos-alice");
    let text = serde_json::to_string(&view).unwrap();
    assert!(!text.contains("bob"), "{text}");
}

#[tokio::test]
async fn an_operator_a_machine_and_nobody_see_no_one_elses() {
    let service = service();
    for caller in [
        who("root", Role::Operator),
        who("alice", Role::Machine),
        Asker::nobody(),
        // A program named like her, with no grant of hers.
        Asker::program(
            Principal {
                name: "alice".into(),
                role: Role::Viewer,
            },
            paapeos_core::credentials::ActorKind::Agent,
            None,
        ),
    ] {
        let view = service.photos(&caller).await;
        assert!(view.libraries.is_empty(), "{caller:?}");
        assert!(view.configured);
        let found = service.photo_search(&caller, "alice").await.unwrap();
        assert!(found.libraries.is_empty());
        assert_eq!(
            service
                .photo_thumbnail(&caller, "photos-alice", "alice-1")
                .await,
            Err(PhotoError::NotFound)
        );
    }
}

#[tokio::test]
async fn a_thumbnail_needs_the_persons_library_and_item() {
    let service = service();
    let alice = who("alice", Role::Operator);
    assert!(service
        .photo_thumbnail(&alice, "photos-alice", "alice-1")
        .await
        .is_ok());
    // Bob's library reads as one that does not exist.
    assert_eq!(
        service.photo_thumbnail(&alice, "photos-bob", "bob-1").await,
        Err(PhotoError::NotFound)
    );
    assert_eq!(
        service
            .photo_thumbnail(&alice, "photos-alice", "../x")
            .await,
        Err(PhotoError::NotFound)
    );
    assert!(matches!(
        service.photo_search(&alice, "  ").await,
        Err(PhotoError::Invalid(_))
    ));
    let found = service.photo_search(&alice, "alice").await.unwrap();
    assert!(matches!(&found.libraries[0].found, paapeos_core::Section::Ready(p) if p.len() == 1));
}

#[tokio::test]
async fn a_member_sees_their_own_library() {
    let service = service();
    let bob = who("bob", Role::Member);
    let view = service.photos(&bob).await;
    assert_eq!(view.libraries.len(), 1);
    assert_eq!(view.libraries[0].service, "photos-bob");
}
