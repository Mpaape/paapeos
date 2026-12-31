# Set up files

Show each person their own folders and the folders shared with them, from a
folder of the machine paaped runs on or from a share of an SMB 3 server.
People browse, search by name, open photos, videos, sound, PDFs and text, and
download. A source is read only until you [write who may change it](#let-people-change-files).
The decisions behind it are in [ADR 36](../adr/0036-files.md) and
[ADR 93](../adr/0093-writing-files.md).

## Before you start

- Each person signs in to paapeOS with a name of their own: a token's
  `name`, a credential, or single sign-on. That name is what a source
  names.
- Decide for each folder whose it is: **one person's** (`person`) or
  **shared** with a list of people (`readers`). Nobody else sees it,
  whatever their role: an operator does not read someone else's folder.

## A folder of this machine

```toml
[[services]]
id = "files-ana"
name = "Ana's files"
adapter = "folder"
[services.options]
path = "/srv/files/ana"    # absolute
person = "ana"
```

paapeOS reads it through a handle that cannot leave it: no `..`, and no
symbolic link that leads out (such a link is left out of listings). A disk
that is not mounted shows as "did not answer", never as an empty folder.
Run paaped as a user that may read the folder and, unless people are to
change it, nothing more.

## A share of an SMB server

```toml
[[services]]
id = "family"
name = "Family"
adapter = "smb"
url = "smb://192.0.2.40/family/Documents"         # server, share, optional folder
token_file = "/run/secrets/paapeos/smb-family"    # the account's password, alone
[services.options]
user = "paapeos"
readers = ["ana", "bruno"]
# domain = "HOUSE"               # for a domain account
# encryption = "required"        # refuse a server that cannot encrypt
```

1. Give paapeOS its own account on the server, with read access to the
   share and, unless people are to change it, nothing else. Its password goes in the file of `token_file`,
   readable by paaped only; never in the configuration.
2. The server must speak SMB 3 and sign. paapeOS refuses SMB 1 and SMB 2,
   unsigned answers and guest sessions, and encrypts whenever the server
   offers it. On Samba:

   ```ini
   [global]
     server min protocol = SMB3
     server signing = mandatory
     server smb encrypt = desired
     map to guest = Never
   [family]
     path = /srv/family
     read only = yes
     guest ok = no
     valid users = paapeos
     follow symlinks = no
     # names with " : ? and the like, as Windows and macOS clients write them
     vfs objects = catia
     catia:mappings = 0x22:0xf020,0x2a:0xf021,0x3a:0xf022,0x3c:0xf023,0x3e:0xf024,0x3f:0xf025,0x5c:0xf026,0x7c:0xf027
   ```

3. What the account may read is what paapeOS may read: a person's private
   folder on a shared box needs its own share, or its own account, with
   `person` set to them.
4. A source whose url names a folder inside a share (`smb://server/people/ana`)
   stays in that folder only when the share does not follow links: Samba
   follows them by default and shows a link as the folder it leads to, so
   a link in Ana's folder to Bruno's would be read as hers. Give such a
   share `follow symlinks = no`, or each person a share of their own.

## Let people change files

Write, in the options of the source, what each person may do
([every right](../reference/adapters.md#who-writes)):

```toml
[services.options]
readers = ["ana", "bruno"]
writers = { ana = ["all"], bruno = ["upload"] }
# What the programs of a person may do, with a credential granted files.
# Nothing when it is left out, and never more than the person.
agents = { ana = ["new_folder", "upload"] }
```

The names are of users of this file. For one made in Settings, give it there
after the restart ([how](manage-people.md#give-what-the-file-gives-by-name)).

1. The account paapeOS uses must be able to write in the whole source, its
   top folder included: there it keeps the trash and what is on its way in, in
   a folder `.paapeos` that paapeOS never shows. On Samba, `read only = no`
   (and `write list = paapeos` when others only read); for a folder of this
   machine, the user paaped runs as.
2. Keep `follow symlinks = no`. Samba shows what a link leads to as if it were
   in the folder; paapeOS asks the server for the real place before each
   change and refuses a link, and with this setting there is none.
3. Uploads need `[state] path`: without it, one that was half way is lost when
   the server restarts.

What is thrown away stays 30 days in the trash of its source, and still takes
room there. `.paapeos` also holds `spare`, 256 KiB that let a full storage be
emptied. Nothing is ever replaced in silence.

## Show it

With a source configured, the server adds the section **Files** by itself,
after the media and for members too: it shows each reader their own folders.
On the home, it is an icon only of who reads some. To give it another name,
place or audience, declare it:

```toml
[[sections]]
id = "files"
icon = "folder"
order = 19
audience = "member"
names = { en = "Files", es = "Archivos", pt = "Arquivos" }
```

Check and restart:

```sh
paaped --config config.toml --check
```

## Use it

- **Shell**: one window with a tree of the shared folders, the files as a grid or a
  list, what a file holds, and what you may do with it
  ([the files](../explanation/visual-shell.md#the-files)). Choosing several with the
  boxes (Ctrl and Shift on a computer, a long press on a phone) shows the bar of the
  selection, whose **Download** saves one file as it is, or a folder or several chosen
  files as one zip that the server makes while it sends it, up to the limits of files
  and bytes. On a phone the first screen also shows the section's applications after
  the folders. `sort`, `dir` and `only` of
  `GET /api/v1/files/{source}` give the same order and filter to any other program.
- **Classic pages**: the section shows your roots (yours first, then the
  shared ones); a folder lists a name, an icon and a date per entry; a file
  shows its kind, size and date, with **Open** for a type the browser may
  show and **Download** for everything.
- **Command line**: `paapeos files`, `paapeos files ls family:recipes`,
  `paapeos files find invoice`, `paapeos files get family:recipes/bread.pdf`.
  Several places or a folder are saved one file at a time into `--output`.
  To change them: `paapeos files put holiday.mp4 family:videos/`, `mkdir`,
  `rename`, `mv`, `cp`, `rm`, `trash`, `restore`
  ([all of them](../reference/cli.md#paapeos-files-lsfindgetputuploadsmkdirrenamemvcpstoprmtrashrestoreeraserecentthumb)).
- **Terminal interface**: the **files** tab shows your roots.
- **MCP**: `files_list`, `files_search`, `files_read_text` (plain text
  only, at most 64 KiB a call), `files_recent`, `files_trash_list` and
  `files_thumb`, with a person's token or a program's credential granted
  `files` (`paapeos agents new … --reads files`); and the actions `files_*`
  that `writers` and `agents` allow.

## What is served, and how

- A file's type is read from its first bytes. Pictures (JPEG, PNG, GIF,
  WebP), video (MP4, WebM), sound (MP3, Ogg, FLAC, WAV), PDF and plain text
  open in the browser; anything else, and always HTML, SVG and XML, is
  downloaded. Every answer says `nosniff` and runs no script.
- Files are streamed a piece at a time and resume with `Range`; at most 8
  reads run at once on a server, 3 for one person (a search counts), and a
  read nobody takes for a minute gives its place up.
- A search looks at names only, whatever their case and accents, at most 8 folders deep, 20 000 entries,
  100 results and 10 seconds, and says when it stopped early.

## If something is wrong

- **"Did not answer"**: the folder cannot be opened (not mounted, no
  permission for paaped) or the server is unreachable; the message names
  the adapter, never a path.
- **"the server answered with a guest session"**: the account or its
  password is wrong and the server maps bad passwords to its guest
  account; paapeOS refuses it.
- **"the server speaks only SMB 2"**: raise `server min protocol`.
- **"… is read only"** (`403`): the message names the option that does not
  let the person, `options.writers`, or their program, `options.agents`.
- **"the storage refused to write"**: `writers` lets them, but the account
  paapeOS uses on the storage may only read there. Give it write access to
  the whole source.
- **"the storage is full"**: throw something away and empty the trash, which
  works on a full storage too; what is in the trash still takes room.
- **"a link is in the way"**: the storage follows a link at that place. Change
  it on the storage itself.
- **Names look like `L4U1HB~C.TXT`**: add the `catia` mapping above.
