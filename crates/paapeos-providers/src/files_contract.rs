//! The contract every source of files passes (ADR 36), whatever its
//! adapter: the same tree, the same questions, the same answers.
//!
//! [`write_tree`] writes the tree into a folder of this machine; the
//! `folder` adapter reads it in place, and the Linux CI serves the same
//! folder from a real Samba for the `smb` adapter. [`check`] then asks the
//! adapter everything the port promises: pages, hostile names, pieces of a
//! large file, and that nothing leads out of the root.

use paapeos_core::files::{
    EntryKind, FileEditor, FileLibrary, Only, RelPath, View, WriteError, CHUNK_MAX,
};
use paapeos_core::ports::ProviderError;
use std::path::Path;

/// How many files the folder `many` holds: more than one page.
pub const MANY: usize = 250;
/// The size of `docs/big.bin`: several pieces.
pub const BIG: usize = 3 * CHUNK_MAX + 1234;
/// The text of `docs/notes.txt`.
pub const NOTES: &str = "hello files\nsecond line\n";
/// The names of `weird/`: a line break, quotes, Unicode.
#[cfg(not(windows))]
pub const WEIRD: [&str; 3] = [
    "line\nbreak.txt",
    "\"quoted\" 'name'.txt",
    "ação 日本 🎉.txt",
];
/// The names of `weird/`: Windows refuses a line break and double quotes
/// in a name, so single quotes, symbols and Unicode.
#[cfg(windows)]
pub const WEIRD: [&str; 3] = ["it's & that;.txt", "'quoted' name.txt", "ação 日本 🎉.txt"];

/// The byte at `offset` of `docs/big.bin`.
#[must_use]
pub fn big_byte(offset: usize) -> u8 {
    u8::try_from((offset * 31 + offset / 7) % 251).unwrap_or(0)
}

/// Writes the tree of the contract into `root` (which must exist and be
/// empty), and next to it, in `outside`, a secret that links in `root`
/// point to.
///
/// # Errors
///
/// When a file cannot be written.
pub fn write_tree(root: &Path, outside: &Path) -> std::io::Result<()> {
    use std::fs;
    fs::create_dir_all(root.join("docs"))?;
    fs::create_dir_all(root.join("photos"))?;
    fs::create_dir_all(root.join("weird"))?;
    fs::create_dir_all(root.join("many"))?;
    fs::create_dir_all(root.join("empty"))?;
    fs::write(root.join("docs/notes.txt"), NOTES)?;
    fs::write(root.join("docs/report.pdf"), b"%PDF-1.4\n%contract\n")?;
    fs::write(
        root.join("docs/page.html"),
        b"<html><script>alert(1)</script></html>",
    )?;
    let big: Vec<u8> = (0..BIG).map(big_byte).collect();
    fs::write(root.join("docs/big.bin"), big)?;
    fs::write(
        root.join("photos/beach.jpg"),
        b"\xFF\xD8\xFF\xE0\0\x10JFIF\0",
    )?;
    for name in WEIRD {
        fs::write(root.join("weird").join(name), name.as_bytes())?;
    }
    for i in 0..MANY {
        fs::write(root.join(format!("many/f{i:03}.txt")), i.to_string())?;
    }
    fs::create_dir_all(outside)?;
    fs::write(outside.join("secret.txt"), "outside the root")?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside, root.join("escape"))?;
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("docs/escape.txt"))?;
        // A link that stays inside is followed.
        std::os::unix::fs::symlink("notes.txt", root.join("docs/inside.txt"))?;
    }
    Ok(())
}

fn path(text: &str) -> RelPath {
    RelPath::parse(text).expect("a valid path")
}

fn is_not_found<T: std::fmt::Debug>(result: &Result<T, ProviderError>) -> bool {
    matches!(result, Err(ProviderError::NotFound(_)))
}

/// Asks `library`, which serves the tree of [`write_tree`], everything the
/// port promises, and panics with what it got wrong. `links` says whether
/// the source shows links that stay inside its root (a folder does; a
/// share whose server hides links does not).
///
/// # Panics
///
/// When the adapter breaks the contract.
pub async fn check(library: &dyn FileLibrary, links: bool) {
    // The root is a folder; its folders come first, and nothing leads out.
    let root = library.item(&RelPath::root()).await.expect("the root");
    assert_eq!(root.kind, EntryKind::Folder);
    let top = library
        .list(&RelPath::root(), 0, 100)
        .await
        .expect("the root's entries");
    let names: Vec<&str> = top.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["docs", "empty", "many", "photos", "weird"],
        "{names:?}"
    );
    assert!(!top.truncated);
    // What is not shown is told, and only that: not the folder itself nor
    // the one above it, which some servers list.
    for all_shown in ["empty", "many"] {
        let whole = library.whole(&path(all_shown)).await.expect("a folder");
        assert_eq!(whole.left_out, 0, "{all_shown}");
        assert_eq!(whole.entries.len(), whole.total, "{all_shown}");
    }

    // A file's size and date; a folder's kind.
    let docs = library.list(&path("docs"), 0, 100).await.expect("docs");
    let notes = docs
        .entries
        .iter()
        .find(|e| e.name == "notes.txt")
        .expect("notes.txt is listed");
    assert_eq!(notes.size, Some(NOTES.len() as u64));
    assert!(notes.modified.is_some());
    assert_eq!(notes.path.as_str(), "docs/notes.txt");
    assert!(
        !docs.entries.iter().any(|e| e.name == "escape.txt"),
        "a link that leads out is listed"
    );
    assert_eq!(
        docs.entries.iter().any(|e| e.name == "inside.txt"),
        links,
        "a link that stays inside"
    );
    assert!(library
        .list(&path("empty"), 0, 10)
        .await
        .expect("empty")
        .entries
        .is_empty());

    // Pages: stable, disjoint, sorted, complete.
    let first = library.list(&path("many"), 0, 100).await.expect("page 1");
    let second = library.list(&path("many"), 100, 100).await.expect("page 2");
    let third = library.list(&path("many"), 200, 100).await.expect("page 3");
    assert_eq!(first.total, MANY);
    assert_eq!(
        (
            first.entries.len(),
            second.entries.len(),
            third.entries.len()
        ),
        (100, 100, 50)
    );
    assert_eq!(first.entries[0].name, "f000.txt");
    assert_eq!(second.entries[0].name, "f100.txt");
    assert_eq!(third.entries[49].name, "f249.txt");
    assert!(library
        .list(&path("many"), 300, 100)
        .await
        .expect("past the end")
        .entries
        .is_empty());

    // The order is over the whole folder, not over a page of it.
    let last = View {
        descending: true,
        ..View::page(0, 1)
    };
    let last = library.view(&path("many"), &last).await.expect("the last");
    assert_eq!(
        (last.entries[0].name.as_str(), last.total),
        ("f249.txt", 250)
    );
    let folders = View {
        only: Some(Only::Folders),
        ..View::page(0, 10)
    };
    let none = library.view(&path("many"), &folders).await.expect("none");
    assert_eq!((none.entries.len(), none.total), (0, 0));

    // Hostile names: listed as they are, and read by them.
    let weird = library.list(&path("weird"), 0, 10).await.expect("weird");
    let mut listed: Vec<&str> = weird.entries.iter().map(|e| e.name.as_str()).collect();
    listed.sort_unstable();
    let mut expected = WEIRD.to_vec();
    expected.sort_unstable();
    assert_eq!(listed, expected);
    for name in WEIRD {
        let at = path("weird").join(name).expect("a valid name");
        let chunk = library
            .read(&at, 0, 1024)
            .await
            .expect("a weird name reads");
        assert_eq!(chunk.bytes, name.as_bytes());
    }

    // Pieces of a file.
    let notes_path = path("docs/notes.txt");
    let whole = library.read(&notes_path, 0, 1024).await.expect("notes");
    assert_eq!(whole.bytes, NOTES.as_bytes());
    assert_eq!(whole.size, NOTES.len() as u64);
    let middle = library.read(&notes_path, 6, 5).await.expect("a piece");
    assert_eq!(middle.bytes, b"files");
    let past = library
        .read(&notes_path, 1000, 10)
        .await
        .expect("past the end");
    assert!(past.bytes.is_empty());
    assert_eq!(past.size, NOTES.len() as u64);

    // A large file comes back whole, one piece of at most CHUNK_MAX at a time.
    let big = path("docs/big.bin");
    let mut offset = 0u64;
    let mut pieces = 0;
    while offset < BIG as u64 {
        let chunk = library
            .read(&big, offset, usize::MAX)
            .await
            .expect("a piece");
        assert!(chunk.bytes.len() <= CHUNK_MAX, "a piece over CHUNK_MAX");
        assert!(!chunk.bytes.is_empty());
        assert_eq!(chunk.size, BIG as u64);
        for (i, byte) in chunk.bytes.iter().enumerate() {
            let at = usize::try_from(offset).expect("small") + i;
            assert_eq!(*byte, big_byte(at), "byte {at}");
        }
        offset += chunk.bytes.len() as u64;
        pieces += 1;
    }
    assert_eq!(pieces, 4);

    // Nothing leads out, and what is not there is not found.
    for missing in [
        "escape",
        "escape/secret.txt",
        "docs/escape.txt",
        "nothing",
        "docs/nothing.txt",
    ] {
        assert!(
            is_not_found(&library.item(&path(missing)).await),
            "item {missing}"
        );
        assert!(
            is_not_found(&library.read(&path(missing), 0, 10).await),
            "read {missing}"
        );
    }
    assert!(is_not_found(&library.list(&path("escape"), 0, 10).await));
    assert!(
        is_not_found(&library.list(&notes_path, 0, 10).await),
        "a file listed"
    );
    assert!(
        is_not_found(&library.read(&path("docs"), 0, 10).await),
        "a folder read"
    );
}

/// Asks `editor`, which changes the same empty, writable root `library`
/// reads, everything the port of writing promises (ADR 93), and panics with
/// what it got wrong. `local` is that root on this machine: what a link
/// leads to is looked at there.
///
/// # Panics
///
/// When the adapter breaks the contract.
pub async fn check_writes(library: &dyn FileLibrary, editor: &dyn FileEditor, local: &Path) {
    let read = |at: &'static str| async move {
        library
            .read(&path(at), 0, CHUNK_MAX)
            .await
            .map(|chunk| chunk.bytes)
    };

    // A folder is made once, and a taken name is never made again.
    editor.make_folder(&path("in")).await.expect("a folder");
    editor.make_folder(&path("in/deep")).await.expect("inside");
    for taken in ["in", "in/deep"] {
        assert_eq!(
            editor.make_folder(&path(taken)).await,
            Err(WriteError::Exists)
        );
        assert_eq!(
            editor.make_file(&path(taken)).await,
            Err(WriteError::Exists)
        );
    }
    let nowhere = editor.make_folder(&path("nowhere/new")).await;
    assert!(
        matches!(nowhere, Err(WriteError::Source(ProviderError::NotFound(_)))),
        "{nowhere:?}"
    );

    // A file is written a piece at a time; the same piece again changes
    // nothing.
    let file = path("in/a.bin");
    editor.make_file(&file).await.expect("a file");
    assert_eq!(library.item(&file).await.expect("it").size, Some(0));
    for (offset, piece) in [(0, "first,"), (6, "second"), (6, "second")] {
        editor
            .write(&file, offset, piece.as_bytes().to_vec())
            .await
            .expect("a piece");
    }
    editor
        .seal(&file, Some(1_600_000_000))
        .await
        .expect("sealed");
    assert_eq!(read("in/a.bin").await.expect("whole"), b"first,second");
    assert_eq!(
        library.item(&file).await.expect("it").modified.as_deref(),
        Some("2020-09-13T12:26:40Z")
    );
    assert_eq!(editor.make_file(&file).await, Err(WriteError::Exists));

    // A name that is taken stops a rename, and both stay as they were.
    let other = path("b.bin");
    editor.make_file(&other).await.expect("another file");
    editor
        .write(&other, 0, b"other".to_vec())
        .await
        .expect("it");
    assert_eq!(editor.rename(&file, &other).await, Err(WriteError::Exists));
    assert_eq!(
        editor.rename(&path("in/deep"), &path("in/a.bin")).await,
        Err(WriteError::Exists)
    );
    assert_eq!(read("b.bin").await.expect("kept"), b"other");
    assert_eq!(read("in/a.bin").await.expect("kept"), b"first,second");

    // A folder goes to another folder with what it holds.
    editor.make_folder(&path("out")).await.expect("a folder");
    editor
        .rename(&path("in"), &path("out/moved"))
        .await
        .expect("moved");
    assert!(is_not_found(&library.item(&path("in")).await));
    assert_eq!(
        read("out/moved/a.bin").await.expect("whole"),
        b"first,second"
    );

    // A copy, in pieces.
    let copy = path("copy.bin");
    editor.make_file(&copy).await.expect("a file");
    for (offset, length) in [(0, 6), (6, 6)] {
        editor
            .copy(&path("out/moved/a.bin"), &copy, offset, length)
            .await
            .expect("a piece");
    }
    assert_eq!(read("copy.bin").await.expect("whole"), b"first,second");
    assert!(
        editor
            .copy(&path("out/moved/a.bin"), &copy, 0, 100)
            .await
            .is_err(),
        "a copy past the end is no copy"
    );

    // Erasing a folder takes what it holds, never what a link in it leads
    // to: in the same root, or out of it.
    editor.make_folder(&path("kept")).await.expect("a folder");
    std::fs::write(local.join("kept/dear.txt"), "dear").expect("a file");
    editor.make_folder(&path("gone")).await.expect("a folder");
    editor.make_folder(&path("gone/sub")).await.expect("inside");
    editor.make_file(&path("gone/sub/x")).await.expect("a file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../../kept/dear.txt", local.join("gone/sub/file"))
            .expect("a link");
        editor
            .erase(&path("gone/sub"))
            .await
            .expect("only the link");
        assert_eq!(
            std::fs::read(local.join("kept/dear.txt")).expect("still there"),
            b"dear",
            "a link to a file was followed while erasing"
        );
        std::os::unix::fs::symlink("../kept", local.join("gone/folder")).expect("a link");
    }
    let erased = editor.erase(&path("gone")).await;
    assert!(
        matches!(erased, Ok(()) | Err(WriteError::Link)),
        "{erased:?}"
    );
    assert_eq!(
        std::fs::read(local.join("kept/dear.txt")).expect("still there"),
        b"dear",
        "a link was followed while erasing"
    );
    if erased.is_ok() {
        assert!(is_not_found(&library.item(&path("gone")).await));
    }
    editor.erase(&path("out")).await.expect("erased");
    editor.erase(&path("b.bin")).await.expect("erased");
    editor.erase(&path("b.bin")).await.expect("gone already");
    assert!(is_not_found(&library.item(&path("out")).await));
}
