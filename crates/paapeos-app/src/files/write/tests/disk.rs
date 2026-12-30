//! A disk held in memory, read and written: the source these tests change.

use super::*;
use paapeos_core::files::View;

/// A file, or a folder.
#[derive(Clone)]
pub(super) enum Node {
    Folder,
    File(Vec<u8>, u64),
}

/// A disk held in memory, read and written.
#[derive(Default)]
pub(super) struct Disk {
    pub(super) nodes: Mutex<BTreeMap<String, Node>>,
    /// Names that differ only by case are the same name.
    pub(super) ignores_case: bool,
    /// The account may only read.
    pub(super) denied: AtomicBool,
    /// The next rename is done, and its answer is lost.
    pub(super) loses_answer: AtomicBool,
    /// An answer was lost.
    pub(super) lost: AtomicBool,
    /// How many times it does not say what a name is, once an answer was
    /// lost.
    pub(super) silent: Mutex<usize>,
    /// Writes left before the disk is full, when set.
    pub(super) room: Mutex<Option<usize>>,
    pub(super) writes: AtomicUsize,
}

impl Disk {
    pub(super) fn with(files: &[(&str, &[u8])]) -> Disk {
        let disk = Disk::default();
        for (path, bytes) in files {
            let mut above = String::new();
            for name in path
                .split('/')
                .rev()
                .skip(1)
                .collect::<Vec<_>>()
                .iter()
                .rev()
            {
                above = if above.is_empty() {
                    (*name).to_string()
                } else {
                    format!("{above}/{name}")
                };
                disk.nodes
                    .lock()
                    .unwrap()
                    .insert(above.clone(), Node::Folder);
            }
            disk.nodes.lock().unwrap().insert(
                (*path).to_string(),
                Node::File(bytes.to_vec(), 1_700_000_000),
            );
        }
        disk
    }

    fn key(&self, path: &RelPath) -> Option<String> {
        let nodes = self.nodes.lock().unwrap();
        let same = |key: &&String| {
            if self.ignores_case {
                key.to_lowercase() == path.as_str().to_lowercase()
            } else {
                key.as_str() == path.as_str()
            }
        };
        nodes.keys().find(same).cloned()
    }

    fn missing() -> ProviderError {
        ProviderError::NotFound("disk: no such entry".into())
    }

    fn may_write(&self) -> WriteResult<()> {
        if self.denied.load(Ordering::SeqCst) {
            return Err(WriteError::Denied);
        }
        Ok(())
    }

    fn make(&self, path: &RelPath, node: Node) -> WriteResult<()> {
        self.may_write()?;
        if self.key(path).is_some() {
            return Err(WriteError::Exists);
        }
        let parent = path.parent().unwrap();
        if !parent.is_root() && self.key(&parent).is_none() {
            return Err(Disk::missing().into());
        }
        self.nodes
            .lock()
            .unwrap()
            .insert(path.as_str().to_string(), node);
        Ok(())
    }

    /// Every file and folder, by path, what paapeOS keeps left out.
    pub(super) fn seen(&self) -> Vec<String> {
        let nodes = self.nodes.lock().unwrap();
        nodes
            .keys()
            .filter(|key| !key.starts_with(OWN_FOLDER))
            .cloned()
            .collect()
    }

    pub(super) fn holds(&self, bytes: &[u8]) -> bool {
        let nodes = self.nodes.lock().unwrap();
        nodes
            .values()
            .any(|node| matches!(node, Node::File(held, _) if held == bytes))
    }

    pub(super) fn file(&self, path: &str) -> Option<Vec<u8>> {
        match self.nodes.lock().unwrap().get(path) {
            Some(Node::File(bytes, _)) => Some(bytes.clone()),
            _ => None,
        }
    }
}

#[paapeos_core::async_trait]
impl FileLibrary for Disk {
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry> {
        if path.is_root() {
            return Ok(Entry::folder(path.clone(), None));
        }
        if self.lost.load(Ordering::SeqCst) {
            let mut silent = self.silent.lock().unwrap();
            if *silent > 0 {
                *silent -= 1;
                return Err(ProviderError::Unreachable("disk: gone".into()));
            }
        }
        let key = self.key(path).ok_or_else(Disk::missing)?;
        match &self.nodes.lock().unwrap()[&key] {
            Node::Folder => Ok(Entry::folder(path.clone(), None)),
            Node::File(bytes, at) => Ok(Entry::file(
                path.clone(),
                bytes.len() as u64,
                Some(time::rfc3339(*at)),
            )),
        }
    }

    async fn view(&self, path: &RelPath, view: &View) -> ProviderResult<Listing> {
        if !self.item(path).await?.is_folder() {
            return Err(Disk::missing());
        }
        let keys: Vec<String> = self.nodes.lock().unwrap().keys().cloned().collect();
        let mut entries = Vec::new();
        for key in keys {
            let at = RelPath::parse(&key).unwrap();
            if at.parent().as_ref() == Some(path) {
                entries.push(self.item(&at).await?);
            }
        }
        Ok(Listing::view(entries, view, false))
    }

    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk> {
        let key = self.key(path).ok_or_else(Disk::missing)?;
        match &self.nodes.lock().unwrap()[&key] {
            Node::Folder => Err(Disk::missing()),
            Node::File(bytes, at) => {
                let start = usize::try_from(offset).unwrap().min(bytes.len());
                let end = (start + length.min(CHUNK_MAX)).min(bytes.len());
                Ok(Chunk {
                    bytes: bytes[start..end].to_vec(),
                    size: bytes.len() as u64,
                    modified: Some(time::rfc3339(*at)),
                })
            }
        }
    }
}

#[paapeos_core::async_trait]
impl FileEditor for Disk {
    async fn make_folder(&self, path: &RelPath) -> WriteResult<()> {
        self.make(path, Node::Folder)
    }

    async fn make_file(&self, path: &RelPath) -> WriteResult<()> {
        self.make(path, Node::File(Vec::new(), time::now_unix()))
    }

    async fn write(&self, path: &RelPath, offset: u64, piece: Vec<u8>) -> WriteResult<()> {
        self.may_write()?;
        assert!(piece.len() <= PIECE_MAX, "a piece over PIECE_MAX");
        self.writes.fetch_add(1, Ordering::SeqCst);
        if let Some(room) = self.room.lock().unwrap().as_mut() {
            *room = room.checked_sub(1).ok_or(WriteError::Full)?;
        }
        let key = self.key(path).ok_or_else(Disk::missing)?;
        match self.nodes.lock().unwrap().get_mut(&key) {
            Some(Node::File(bytes, _)) => {
                let start = usize::try_from(offset).unwrap();
                assert!(start <= bytes.len(), "a hole in a file");
                bytes.truncate(start.max(bytes.len().min(start + piece.len())));
                bytes.splice(start.., piece);
                Ok(())
            }
            _ => Err(Disk::missing().into()),
        }
    }

    async fn copy(
        &self,
        from: &RelPath,
        to: &RelPath,
        offset: u64,
        length: u64,
    ) -> WriteResult<()> {
        let bytes = self.file(from.as_str()).ok_or_else(Disk::missing)?;
        let start = usize::try_from(offset).unwrap();
        let end = start + usize::try_from(length).unwrap();
        self.write(to, offset, bytes[start..end].to_vec()).await
    }

    async fn seal(&self, path: &RelPath, modified: Option<u64>) -> WriteResult<()> {
        if let (Some(Node::File(_, at)), Some(modified)) =
            (self.nodes.lock().unwrap().get_mut(path.as_str()), modified)
        {
            *at = modified;
        }
        Ok(())
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> WriteResult<()> {
        self.may_write()?;
        let old = self.key(from).ok_or_else(Disk::missing)?;
        if self.key(to).is_some() {
            return Err(WriteError::Exists);
        }
        let parent = to.parent().unwrap();
        if !parent.is_root() && self.key(&parent).is_none() {
            return Err(Disk::missing().into());
        }
        let mut nodes = self.nodes.lock().unwrap();
        let moved: Vec<String> = nodes
            .keys()
            .filter(|key| **key == old || key.starts_with(&format!("{old}/")))
            .cloned()
            .collect();
        for key in moved {
            let node = nodes.remove(&key).unwrap();
            nodes.insert(format!("{to}{}", &key[old.len()..]), node);
        }
        drop(nodes);
        if self.loses_answer.swap(false, Ordering::SeqCst) {
            self.lost.store(true, Ordering::SeqCst);
            return Err(ProviderError::Unreachable("disk: gone".into()).into());
        }
        Ok(())
    }

    async fn erase(&self, path: &RelPath) -> WriteResult<()> {
        self.may_write()?;
        assert!(
            path.components().next() == Some(OWN_FOLDER) && path.depth() > 1,
            "only what paapeOS keeps is erased, not {path}"
        );
        let mut nodes = self.nodes.lock().unwrap();
        let had = nodes.len();
        nodes.retain(|key, _| key != path.as_str() && !key.starts_with(&format!("{path}/")));
        if nodes.len() == had {
            return Err(WriteError::Source(Disk::missing()));
        }
        // What is erased gives its room back: here, that of one write.
        if let Some(room) = self.room.lock().unwrap().as_mut() {
            *room += 1;
        }
        Ok(())
    }
}
