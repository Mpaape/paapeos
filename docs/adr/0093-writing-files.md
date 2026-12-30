# 93. Writing files: read only until it is written who may, and nothing lost on the way

Date: 2026-12-30. Status: accepted.

Builds on [ADR 36](0036-files.md), whose port only reads, and on
[ADR 23](0023-action-catalog.md), whose catalog runs what changes something.

## Context

People want a file explorer, not a list to look at: make a folder, rename,
move, copy, send a file from the phone, throw something away and take it
back. The folders may hold the only copy of what is in them, they are
also written by other programs and systems at the same time, and an AI agent
may be the one who asks. So the question is less how to write than how never
to lose anything.

A storage has its own ways to lose a file. A rename replaces what has the
name on most systems. A server may follow a link of its disk without saying
so. An answer can be lost after the work was done. A copy or an upload can
stop anywhere.

## Decision

1. **A source is read only until the operator writes otherwise**, in its
   options: `writers`, by person, and `agents`, for the programs of a
   person.

   ```toml
   [services.options]
   readers = ["ana", "bruno"]
   writers = { ana = ["all"], bruno = ["upload"] }
   agents = { ana = ["new_folder", "upload"] }
   ```

   Each thing is a right of its own: `new_folder`, `rename`, `move`, `copy`,
   `upload`, `trash`, `restore`, `erase`. A person's role gives none, an
   operator's neither. A program never does more than its person, and does
   nothing here unless `agents` says it as well, besides the grant of `files`
   it reads with (ADR 31). Reading a source is enough for its small
   pictures, its search and its trash; the recent files and the uploads that
   wait are each person's own.

2. **A second port, `FileEditor`, next to `FileLibrary`**: make a folder,
   make an empty file, write a piece, copy a piece, seal, rename, erase. The
   two adapters have it, and one contract tests both
   (`files_contract::check_writes`). No method replaces anything: a taken
   name is refused by the storage in the same step as the write. `folder`
   uses the system's rename that refuses (`renameat2` with
   `RENAME_NOREPLACE`, `renameatx_np` on macOS) and, without one, a second
   name for the file (a hard link, which a taken name refuses) before the
   first is dropped; `smb` uses a rename without `ReplaceIfExists` and a
   create that fails on a name that is there.

3. **What is not whole has no name.** An upload and a copy are written in
   `.paapeos/incoming`, a folder at the source's root that no listing, search
   or path of paapeOS reaches, and get their place by one rename when every
   byte is there and on the disk. A copy that stops, or that fails, is
   erased; a file that changed while it was copied fails the copy. The
   folder is in the source so that the last step is a rename, not a copy.

4. **A taken name is a question, not an accident**: `if_exists` is `refuse`
   (the default, `409`), `keep_both` (`photo (2).jpg`) or `replace`, which
   sends what is there to the trash and needs that right too.

5. **Nothing a person points at is erased.** Throwing away moves the thing to
   `.paapeos/trash/<id>/thing/`, with a note of where it was, who did it and
   when. The note is beside the thing, not in paapeOS's database, so a trash
   outlives the server that made it. It comes back with `files_restore`,
   its folder made again when that is gone. Only `files_erase` (a right of
   its own, only on what is in the trash, confirmed by whoever asks) and the
   30 days end it. `FileEditor::erase` is called on `.paapeos/` alone. When
   the answer to a rename was lost, the storage is asked where the thing is:
   when it is in its new place, it was done. When the storage does not say,
   nothing is cleaned up: the thing may be there.

6. **No link is written through.** `folder` resolves every path beneath its
   root (ADR 36) and erases with `cap-std`, which removes a link and not what
   it leads to. Over SMB a link of the server's disk is invisible: Samba
   shows what it leads to. So `smb` asks the server what it calls the place
   (`FileNormalizedNameInformation`) before each change, after something was
   put somewhere, and entry by entry while it erases a folder. A name that is
   not the one asked for is a link: it is refused, and what was just made is
   taken back (Samba tells a link in the middle of a path, not one at its
   end). A trash with such a link in it stays, and says why; a source whose
   own folder is reached through a link is not written. A
   server that does not answer the question (Windows before version 1803, or
   SMB 3.0.2) is written, but nothing is erased there.

7. **An upload is parts in order.** `files_upload_open` says how large the
   file is and where it goes; `PUT /api/v1/files/{source}/uploads/{id}?offset=`
   sends at most 32 MiB of raw bytes, written 4 MiB at a time, and how far it
   got is kept in the server's state after each; `files_upload_finish` gives
   the name. A part at another offset is `409`: the client asks where to go
   on. That is the resuming of [tus](https://tus.io) and of the IETF draft
   without their headers; no maintained crate of either fits this server, and
   the draft is not final. An upload waits 7 days for its next part.

8. **A copy, and a move to another source, are operations** (ADR 23): the
   call answers at once, or done when it took under two seconds; the
   operation's result says the files and bytes done, and `files_copy_stop`
   stops it. Within a source the storage copies by itself when it can (the
   server's copy of SMB, `copy_file_range` on Linux). A move to another
   source is a copy, then the original to its trash. A folder of more than
   50 000 entries, or with entries paapeOS cannot read, is not moved in part.

   Two sources may show the same folder of a storage. A move from one to the
   other that would replace the original itself is refused, or the file would
   end in the trash of both.

9. **The storage's own refusal is told apart** from the operator's: `403`
   `read_only` names the option that would allow it; `502`
   `storage_read_only` says that the account paapeOS uses there may only
   read; `507` `full` that there is no room. A full storage must not keep
   people from making room: throwing away writes a note, so a source somebody
   writes has 256 KiB aside in `.paapeos/spare`, given up for that note and
   made again when there is room; and an upload that finds no room is dropped
   with what came of it.

10. **Small pictures are made by the server** (`GET .../thumb`) from JPEG,
    PNG, GIF and WebP, with [`image`](https://crates.io/crates/image): at
    most 32 MiB read and 192 MiB of memory for one, two at a time, turned as
    the camera says, and kept in memory up to 64 MiB
    ([`quick_cache`](https://crates.io/crates/quick_cache)). Nothing of the
    file's own bytes is in the answer. None is made of a video or a PDF: the
    device draws those.

11. **What is written down.** The audit log has who, what and which source,
    never a path: operators read it, and they read nobody's files (ADR 36).
    A person's recent files (`GET /api/v1/files/recent`), what they opened
    included, are kept for them alone, at most 200, and shown only while they
    are still there. This amends point 7 of ADR 36, which kept nothing.

12. **One way to do each.** What changes something is an action of the
    catalog, so the API, MCP and `paapeos` have the same twelve; the only
    route of its own is the one that takes raw bytes. An action is listed
    only to whoever may do it somewhere.

13. **The screens are one window of the shell**, not the generic blocks: a
    tree whose first level is the shared folders, what is in the folder that is
    open, and what is known of the one that is chosen. It is drawn from the
    routes above and holds no rule of its own: what `rights` does not have is
    not drawn, so no button is there to fail, and the order (`sort`, `dir`)
    and the filter (`only`) are the server's, over the whole folder and not
    over the page that was read. It gives back what it can take back: a name,
    a move, a copy and the trash have an undo while the note of it is on the
    screen. It is read when somebody opens the files, never with the page.
    The classic pages go on with the blocks.

14. **A PDF is drawn by [PDF.js](https://mozilla.github.io/pdf.js/)**, kept
    beside the script and run in a worker, since a telephone and most webviews
    have no viewer of their own, and the policy of the pages lets no plug-in
    in. It reads the file by ranges, runs no script of the document, and its
    decoders of scanned pages are those without WebAssembly, which the policy
    refuses. A frame of a video is taken by the browser too: the server only
    keeps the file.

## Consequences

- The server's program is 2.4 MB larger, for the reader of PDF.
- Nothing changes for a source nobody added `writers` to.
- The account of an SMB share needs write access to the whole source, its
  root included, or everything here answers `storage_read_only`.
- `.paapeos` is a folder other programs see in the share. Deleting it empties
  the trash and drops the uploads that wait.
- What is in the trash still takes room.
- Two people who read a source see the same trash, with who threw each thing
  away.
- A name that some system could not open (`:`, `?`, a dot at the end) is not
  given to anything new, though one that is there is read as before.
- An id of a source cannot be `recent`.

## Alternatives

- **Write rights by role, or by the access rules of ADR 49.** Rejected: a
  role is about the server, and an operator would write in everybody's
  folders.
- **The trash in paapeOS's database, with the thing left where it is.**
  Rejected: other programs would still see it, and losing the database would
  lose what the trash held.
- **The trash of the system or of the share** (`vfs_recycle`, the desktop's).
  Different on each storage, absent on most, and with no way back over the
  protocol.
- **Overwrite and keep versions.** More room and more rules than a trash; may
  come later behind the same `replace`.
- **A viewer of PDF in Rust on the server** (`hayro`). Each page would be drawn by
  the machine that only keeps the file, from bytes nobody vouched for, and the
  text could be neither chosen nor read aloud.
- **The browser's own viewer of PDF, in a frame.** None on Android nor in the
  webview of Linux, and a frame is a hole in the policy.
- **WebDAV instead of an API of our own.** A client protocol, not an answer
  to any of the above; it can be added in front of the same use cases.

## Left for later

Room left on a storage, how many things a folder holds, a video's subtitles,
a folder as one archive, thumbnails read from the camera's own, sharing by
path and links that expire, favourites.
