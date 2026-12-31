//! The port and the journal together: a whole copy, cut in the ways one is
//! cut, between two repositories kept in memory.

use super::testing::{image, sum};
use super::*;
use crate::ports::{Pieces, ProviderError, ProviderResult};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

/// Runs what never waits.
fn now<T>(work: impl Future<Output = T>) -> T {
    match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("nothing here waits"),
    }
}

struct Bytes(Vec<Vec<u8>>);

#[crate::async_trait]
impl Pieces for Bytes {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        Ok((!self.0.is_empty()).then(|| self.0.remove(0)))
    }
}

/// What the other end does next with a piece.
enum Trouble {
    /// The connection closes after this many bytes of the part.
    CutAt(u64),
    /// It confirmed less than it told.
    LostTo(u64),
}

#[derive(Default)]
struct Memory {
    has: Mutex<BTreeMap<String, u64>>,
    coming: Mutex<u64>,
    troubles: Mutex<Vec<Trouble>>,
    received: Mutex<u64>,
    sent_in: Mutex<Vec<PartRole>>,
}

fn key(part: &Part) -> String {
    part.sum.as_ref().unwrap().to_string()
}

#[crate::async_trait]
impl PackageRepository for Memory {
    fn address(&self) -> String {
        "https://registry.example.org".into()
    }

    async fn offers(&self) -> ProviderResult<Vec<Offer>> {
        Ok(vec![Offer {
            kind: PackageKind::Image,
            lists: Lists::All,
            takes: true,
            resumes: true,
            deletion: Deletion::SameDigest,
        }])
    }

    async fn list(&self, _: PackageKind, _: Option<&str>) -> ProviderResult<Page> {
        Ok(Page::default())
    }

    async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents> {
        Err(ProviderError::NotFound(package.to_string()))
    }

    async fn open(
        &self,
        _: &PackageRef,
        part: &Part,
        from: u64,
    ) -> ProviderResult<Box<dyn Pieces>> {
        let left = part.size.unwrap() - from;
        let pieces = (0..left.div_ceil(10))
            .map(|n| vec![0; usize::try_from((left - n * 10).min(10)).unwrap()])
            .collect();
        Ok(Box::new(Bytes(pieces)))
    }

    async fn ways(&self, _: PackageKind, _: Option<&PackageRef>) -> ProviderResult<Vec<Way>> {
        Ok(vec![])
    }

    async fn begin(&self, _: &PackageRef, part: &Part, _: Option<&str>) -> ProviderResult<Begun> {
        if self.has.lock().unwrap().contains_key(&key(part)) {
            return Ok(Begun::Present);
        }
        *self.coming.lock().unwrap() = 0;
        Ok(Begun::Wanted(Upload {
            session: "s".into(),
            offset: 0,
        }))
    }

    async fn send(
        &self,
        _: &PackageRef,
        part: &Part,
        mut upload: Upload,
        mut bytes: Box<dyn Pieces>,
        watcher: &dyn Watcher,
    ) -> ProviderResult<Sent> {
        if upload.offset != *self.coming.lock().unwrap() {
            return Ok(Sent::Elsewhere);
        }
        while let Some(piece) = bytes.next().await? {
            upload.offset += piece.len() as u64;
            *self.received.lock().unwrap() += piece.len() as u64;
            *self.coming.lock().unwrap() = upload.offset;
            watcher.confirmed(&upload).await?;
            let mut troubles = self.troubles.lock().unwrap();
            let cut = match troubles.first() {
                Some(Trouble::CutAt(at)) => (*at == upload.offset).then_some(*at),
                Some(Trouble::LostTo(at)) => Some(*at),
                None => None,
            };
            if let Some(at) = cut {
                troubles.remove(0);
                *self.coming.lock().unwrap() = at;
                return Err(ProviderError::Unreachable("the connection closed".into()));
            }
        }
        assert_eq!(Some(upload.offset), part.size, "the part came whole");
        self.has.lock().unwrap().insert(key(part), upload.offset);
        self.sent_in.lock().unwrap().push(part.role);
        Ok(Sent::Whole)
    }

    async fn confirmed(&self, _: &PackageRef, upload: &Upload) -> ProviderResult<Option<Upload>> {
        Ok(Some(Upload {
            offset: *self.coming.lock().unwrap(),
            ..upload.clone()
        }))
    }
}

/// Keeps the last upload it was told of, as the use case does in the job.
struct Keep(Mutex<Option<Upload>>);

#[crate::async_trait]
impl Watcher for Keep {
    async fn confirmed(&self, upload: &Upload) -> ProviderResult<()> {
        *self.0.lock().unwrap() = Some(upload.clone());
        Ok(())
    }
}

/// One go at a copy, until it ends or is cut.
async fn go(
    job: &mut CopyJob,
    source: &dyn PackageRepository,
    target: &dyn PackageRepository,
) -> ProviderResult<()> {
    while let Some(part) = job.part().cloned() {
        if job.upload().is_none() {
            match target.begin(&job.to, &part, None).await? {
                Begun::Present => {
                    job.has_part(true, 1);
                    continue;
                }
                Begun::Wanted(upload) => job.at(Some(upload), 1),
            }
        }
        let upload = job.upload().cloned().unwrap();
        let bytes = source.open(&job.from, &part, upload.offset).await?;
        let keep = Keep(Mutex::new(Some(upload.clone())));
        let sent = target
            .send(&job.to, &part, upload.clone(), bytes, &keep)
            .await;
        job.at(keep.0.into_inner().unwrap(), 1);
        match sent? {
            Sent::Whole => job.has_part(false, 1),
            Sent::Elsewhere => job.at(target.confirmed(&job.to, &upload).await?, 1),
        }
    }
    Ok(())
}

#[test]
fn a_whole_copy_goes_on_after_every_kind_of_cut() {
    let source = Memory::default();
    let target = Memory {
        has: Mutex::new([(sum(1).to_string(), 100)].into()),
        troubles: Mutex::new(vec![Trouble::CutAt(30), Trouble::LostTo(20)]),
        ..Memory::default()
    };
    let mut job = CopyJob::new(
        "op-1",
        "image:nas/site@1".parse().unwrap(),
        "image:cloud/site@1".parse().unwrap(),
        image(&[(1, 100), (2, 55)], 9),
        "ana",
        0,
    );
    let mut cuts = 0;
    while !job.state.ended() {
        if let Err(error) = now(go(&mut job, &source, &target)) {
            cuts += 1;
            job.cut(Some(&error), true, 1);
            // And the server restarts.
            job = serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
            assert!(job.offset() > 0, "it does not start again");
        }
    }
    assert_eq!((job.state, cuts), (CopyState::Done, 2));
    assert_eq!(job.progress().spared, 100, "the layer that was there");
    assert_eq!(job.progress().bytes, 156);
    // 30, then 10 of which 20 less were kept, then the 35 left, and the root.
    assert_eq!(*target.received.lock().unwrap(), 30 + 10 + 35 + 1);
    assert_eq!(
        *target.sent_in.lock().unwrap(),
        [PartRole::Blob, PartRole::Root],
        "nobody sees the version before all of it is there"
    );
}

#[test]
fn a_place_that_only_reads_refuses_every_write() {
    struct ReadOnly(Memory);

    #[crate::async_trait]
    impl PackageRepository for ReadOnly {
        fn address(&self) -> String {
            self.0.address()
        }
        async fn offers(&self) -> ProviderResult<Vec<Offer>> {
            self.0.offers().await
        }
        async fn list(&self, kind: PackageKind, after: Option<&str>) -> ProviderResult<Page> {
            self.0.list(kind, after).await
        }
        async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents> {
            self.0.contents(package).await
        }
        async fn open(
            &self,
            package: &PackageRef,
            part: &Part,
            from: u64,
        ) -> ProviderResult<Box<dyn Pieces>> {
            self.0.open(package, part, from).await
        }
        async fn ways(
            &self,
            kind: PackageKind,
            package: Option<&PackageRef>,
        ) -> ProviderResult<Vec<Way>> {
            self.0.ways(kind, package).await
        }
    }

    let place = ReadOnly(Memory::default());
    let package: PackageRef = "image:nas/site@1".parse().unwrap();
    let part = image(&[], 9).parts.remove(0);
    let keep = Keep(Mutex::new(None));
    let refused = [
        now(place.begin(&package, &part, None)).unwrap_err(),
        now(place.send(
            &package,
            &part,
            Upload::default(),
            Box::new(Bytes(vec![])),
            &keep,
        ))
        .unwrap_err(),
        now(place.confirmed(&package, &Upload::default())).unwrap_err(),
        now(place.delete(&package)).unwrap_err(),
    ];
    for error in refused {
        assert_eq!(error.kind(), "unsupported");
    }
    assert_eq!(place.image_host(), None);
    assert_eq!(now(place.quota()), Ok(None));
}
