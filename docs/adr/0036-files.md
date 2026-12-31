# 36. Files: each person's folders and the shared ones, read only, through a neutral port

Date: 2026-12-17. Status: proposed; amended by [ADR 93](0093-writing-files.md)
(writing, once the operator says who may; the recent files; small pictures).

## Context

A household keeps its documents, scans, photos and music in folders: a
directory on a machine of the lab, a disk mounted from elsewhere, a share
of a network storage box spoken to over SMB. People want to open them from
paapeOS on the phone or the desktop without a separate file manager, and
without every viewer of the lab reading every folder.

Earlier decisions bind how:

- **ADR 25 and 31**: what belongs to one person is decided in the use case
  from an `Asker`; the owner maps a person to an account per service
  (`options.person`); an operator reads nobody else's things; a program
  reads none unless the person granted it; "no permission" and "no such
  thing" answer alike.
- **ADR 3 and 19**: the core names no product and no transport; screens are
  generic blocks drawn by every front end.
- **Premise 2 of AGENTS.md**: the binaries are static, for Linux, macOS and
  Windows. A feature may not need a program of the system (`mount`,
  `smbclient`) nor a C library (`libsmbclient`).

A file's content is the least trusted data paapeOS has served so far: a
folder can hold a page with a script, an SVG, a file whose name lies about
its type, a name with a line break, a symbolic link that leads out of the
folder, and files far larger than the server's memory.

## Decision

1. **A source is a service with the capability `files`.** Each
   `[[services]]` entry of adapter `folder` or `smb` is one source, whose
   top folder is a root. A source belongs either to **one person**
   (`options.person`) or is **shared** with a list of people
   (`options.readers`); exactly one of the two, never neither. The roots a
   caller sees are the sources whose person, or one of whose readers, is
   the person `Asker::owner(Own::Files)` names. A new kind of own thing,
   `Own::Files`, is what a program's credential must be granted to read
   them; an operator has no override, a machine and nobody read none.

2. **One neutral port, `paapeos_core::files::FileLibrary`**, that only
   reads:
   - `item(path)`: what one entry is (folder or file, size, when it
     changed);
   - `list(path, offset, limit)`: one page of a folder, folders first then
     by name, with how many entries it holds and whether the folder was
     longer than the adapter reads;
   - `read(path, offset, length)`: one piece of a file, never more than
     `CHUNK_MAX`, with the file's size and date as they are now.

   Listing the roots and searching by name are use cases over that port:
   search walks the caller's roots breadth first, bounded in depth, in
   entries read, in results and in time, and says when it stopped early. The
   core names no product, protocol or path syntax of a system.

3. **Paths are a type, `RelPath`, checked when made.** A path is relative
   to its source's root, components separated by `/`. It refuses `..`, `.`,
   an empty component, an absolute path, a NUL byte, a backslash, a control
   character other than a line break or a tab, a reserved name of Windows
   (`CON`, `NUL`, `COM1`, `LPT1`... with or without an extension), a
   component longer than 255 bytes, more than `DEPTH_MAX` components and
   more than 4096 bytes. `RelPath::join` takes one checked name. No other
   layer builds a path by joining text: the adapters receive a `RelPath`
   and an adapter's own listing yields names that are checked again; an
   entry whose name is not a valid component is left out of a listing.

4. **Two adapters prove the port is neutral.**
   - `folder`: a local or mounted directory, read through a directory
     handle that cannot be left (`cap-std`): every operation opens the root
     again and resolves beneath it, refusing any `..` or symbolic link that
     would lead out (on Linux with `openat2(RESOLVE_BENEATH)`, elsewhere by
     a checked walk). Each piece of a file is resolved again, so a link
     swapped for one that leads out during a download fails that piece. A
     link that leads out is left out of listings and is "no such file". On
     Windows a `:` is refused in any name (`D:x` names a drive,
     `notes.txt::$DATA` a stream of a file). A folder holds at most
     `THREADS_MAX` threads of the blocking pool: a call its caller gave up
     on keeps its thread until the system answers, so a network mount that
     hangs cannot take the pool the internal database shares.
   - `smb`: an SMB server, through `smb2` (below). Only **SMB 3.0 or
     newer** is accepted, checked on a connection of its own that only
     negotiates, before the account's password is sent (SMB 1 is never
     offered by the library, SMB 2.x is refused), and again once signed in. Every session is
     **signed** (the library signs every authenticated session and refuses
     an unsigned or wrongly signed answer). The session is **encrypted
     whenever the server offers a cipher**: a connection whose negotiation
     named one is made again with encryption required, and
     `options.encryption = "required"` refuses a server that offers none.
     **Guest and anonymous sessions are refused**: the user name is
     required and may not be `guest`, and the library fails the login when
     a server answers an account with a guest session (what a wrong
     password on a `map to guest` server looks like). DFS referrals are not
     followed, so a server cannot send the credential elsewhere. A link the
     server marks as one (a reparse point: a junction or a symbolic link of
     a Windows server) is left out of listings and refused at any component
     of a path. A link the server follows by itself (Samba's default) is
     shown to every client as what it leads to, and no request reveals it:
     a source whose root is a folder inside a share is a boundary only when
     the share does not follow links (`follow symlinks = no`) or gives each
     person a share of their own. A listing is read a batch at a time and
     stops past `LIST_MAX`. Every call runs within the HTTP time limit,
     below the use cases' own, and a call that is cancelled drops its
     session.

5. **The SMB library is `smb2` (0.44, MIT OR Apache-2.0), pure Rust.**
   Compared in December 2026:

   | Crate | Language | Licence | Minimum Rust | SMB 3, signing, encryption | Refuses guest | Kept up |
   |---|---|---|---|---|---|---|
   | `smb2` 0.44 | Rust | MIT OR Apache-2.0 | 1.90 | 3.0 to 3.1.1, CMAC/GMAC, CCM/GCM | yes, its own error | many releases in 2026, used in a product |
   | `smb` 0.13 | Rust | MIT | 1.93 | yes | no | active |
   | `smb-rs` 0.14 | Rust | MIT | 1.93 | yes | no | a fork of `smb` |
   | `smolder-smb-core` 0.4 | Rust | MIT | 1.85 | yes | no | young, aimed at RPC |
   | `pavao`, `remotefs-smb` | C (`libsmbclient`) | GPL library | - | - | - | excluded: not static, not Rust |

   `smb2` is the only one that builds on paapeOS's `rust-version`, refuses
   a guest session in place of an account, and refuses an unsigned answer
   with an error of its own; its licences are in `deny.toml`. It reads a
   file at any offset over one open handle, which a ranged download needs.

6. **The password is in a credential file**, `token_file` of the service,
   read on every connection, as for every adapter. The user name and the
   domain are options; the password is never in the configuration, a log
   line, an error, the audit or an answer. An adapter's error names the
   adapter and what went wrong, never a path, a name or a password.

7. **Serving content.** A file is data nobody vouched for:
   - its type is read from its first bytes (`files::sniff`), and the name's
     extension only confirms it. Only a short list is shown in the browser
     (`INLINE`: JPEG, PNG, GIF, WebP, MP4, WebM, MP3, Ogg, FLAC, WAV, PDF
     and plain UTF-8 text, served as `text/plain`); everything else, and
     always HTML, SVG and XML, is a download (`application/octet-stream`,
     `Content-Disposition: attachment`);
   - every answer carries `X-Content-Type-Options: nosniff`,
     `Content-Security-Policy: default-src 'none'` (with `sandbox` for
     everything but a PDF, which a browser's viewer refuses to draw in a
     sandbox), `Cross-Origin-Resource-Policy: same-origin` and
     `Cache-Control: private`;
   - the name in `Content-Disposition` is written twice: an ASCII fallback
     with every other character replaced, and `filename*` in UTF-8,
     percent-encoded (RFC 6266, RFC 8187); a screen escapes control
     characters of a name before drawing it;
   - content is streamed in pieces of `CHUNK_MAX`, with one `Range:
     bytes=` (a start, an end, or the last bytes); a range that cannot be
     satisfied is `416`, a malformed or multiple one is ignored and the
     whole file served. A file never sits whole in memory;
   - at most `READS_MAX` reads run at the same time on a server, and
     `READS_PER_PERSON` for one person; a search takes one while it walks;
     a read that goes `READ_IDLE_SECONDS` without a piece asked for gives
     its place up; the next past a limit is `429`;
   - a read compares the file's size and date with what they were when it
     was opened, and stops when either changed;
   - a source that does not answer reads as "did not answer", never as an
     empty folder; a download whose source fails half way is cut, never
     ended as if it were complete.

8. **Where it is shown.** The route catalog and the API (`/api/v1/files`),
   a declared section whose id is `files` (as ADR 26 made `messages`), the
   pages `/files/{source}?path=`, the shell (the same places), the command
   line (`paapeos files ls|find|get`), the terminal interface (the roots)
   and MCP (`files_list`, `files_search`, and `files_read_text` for text
   only, at most `MCP_TEXT_MAX` bytes; as every tool but `sections`, not
   shown to members, ADR 31). A folder shows a name, an icon and a date per
   entry; size and type are shown on opening a file. There is no button
   that writes. A file's screen links to its content by the API's address
   (`/api/v1/files/{source}/content?path=`), the one route a screen names:
   a browser opens content by its address, and no place of the block
   contract carries bytes.

## Consequences

- A person opens their own folders and the ones shared with them, on every
  front end, and nothing of anyone else's, whatever their role.
- A share's own permissions are those of the one account its service
  signs in with: paapeOS decides which people see a source, the server
  decides what the account reads. An owner who wants a person's private
  folder on a shared box gives it its own account or share, or a share
  that does not follow links (see 4).
- A service whose address is not HTTP (`smb://`) has no health address
  and the Security module does not ask it for a page. A source of files
  answers when its root lists (a `folder` too), and is down when it does
  not; it is never listed among the apps, even with `category`, since it
  has no page to open.
- Search walks folders, so it is as fast as the source lists them; on a
  very large tree it stops at its limits and says so.
- Two new dependencies: `smb2` and `cap-std` (both permissive, pure Rust).
  The SMB adapter is tested against a real Samba in a container in the Linux
  CI; without that job it is not known to work.

## Alternatives

- **Mount the share and use `folder`.** Needs `mount` and root on Linux,
  something else on each system, and leaves signing and encryption to the
  system's configuration. Still possible for whoever wants it: a mounted
  directory is what `folder` reads.
- **Write an SMB client in paapeOS.** Rejected: a protocol with signing,
  key derivation and encryption is not glue to improvise.
- **Search in the adapter** (the server's own index). Kept for later: a
  port method an adapter may offer, with the walk as the fallback.
- **Decide inline from the extension.** Rejected: `photo.jpg` can be a page
  with a script.

## Left for later

Uploading, renaming, moving and deleting; creating shares and changing
permissions; thumbnails and previews inside the screens; per-person SMB
accounts and Kerberos; a search index; following DFS referrals to the same
server; a grant for a program approved from another device.
