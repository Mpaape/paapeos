# The update index, format 1

An index is one JSON file, on any static host, that says which apps and
programs exist, at which version and with which files. paapeOS reads the
project's own index and any other one the operator names. The design is
[ADR 59](../adr/0059-updates-of-apps-and-programs.md); what paapeOS does with
what it lists is [updates](updates.md).

## An example

```json
{
  "format": 1,
  "id": "example",
  "name": "Example programs",
  "names": { "es": "Programas de ejemplo", "pt": "Programas de exemplo" },
  "release": "v1.3.0",
  "entries": [
    {
      "key": "notes",
      "kind": "program",
      "name": "Notes",
      "names": { "es": "Notas", "pt": "Notas" },
      "description": "Notes kept at home.",
      "descriptions": { "es": "Notas guardadas en casa.", "pt": "Notas guardadas em casa." },
      "version": "1.3.0",
      "server": { "min": "0.14.0", "before": "1.0.0" },
      "page": "https://downloads.example.org/notes/1.3.0",
      "files": [
        {
          "platform": "android-arm64",
          "url": "https://downloads.example.org/notes/1.3.0/notes-arm64-v8a.apk",
          "size": 31457280,
          "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        },
        {
          "platform": "linux-x86_64",
          "url": "files/notes-1.3.0-linux-x86_64.tar.gz",
          "size": 8388608,
          "sha256": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
        }
      ]
    },
    {
      "key": "weather",
      "kind": "app",
      "name": "Weather",
      "version": "2.0.1",
      "server": { "min": "0.14.0" },
      "files": [
        {
          "platform": "any",
          "url": "app-weather-2.0.1.toml",
          "size": 1024,
          "sha256": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
        }
      ]
    }
  ]
}
```

## Keys

A key this build does not know is ignored, so that something may be added to
the format without breaking older readers. A `format` other than `1` is
refused.

### The index

| Key | Type | Required | Meaning |
|---|---|---|---|
| `format` | integer | yes | `1`. |
| `id` | slug | yes | The index's own id. `paapeos` is the project's and nobody else's. |
| `name` | text | yes | Its name in English, 1 to 120 characters. |
| `names` | table | no | `es` and `pt`, 1 to 120 characters each. |
| `release` | text | no | The release that published it, 1 to 64 characters. The project's index says `v<version>`. |
| `entries` | list | yes | At most 512, one per key. It may be empty. |

### An entry

| Key | Type | Required | Meaning |
|---|---|---|---|
| `key` | slug | yes | Unique in the index. An app's key is its app id. |
| `kind` | string | yes | `program` or `app`. |
| `name` | text | yes | 1 to 120 characters. |
| `names` | table | no | `es` and `pt`, as above. |
| `description` | text | no | At most 500 characters. |
| `descriptions` | table | no | `es` and `pt`, at most 500 characters each. |
| `version` | [SemVer](https://semver.org/) | yes | The entry's own version, not the server's. |
| `server.min` | SemVer | yes | The oldest server version it works with. |
| `server.before` | SemVer | no | The first server version it no longer works with; above `min`. |
| `page` | address | no | A page about this version. |
| `files` | list | yes | 1 to 32, at most one per platform. |

A slug is a lowercase letter, then lowercase letters, digits and `-`, 2 to 32
characters, not ending in `-`. No text has a control or hidden character.

### A file

| Key | Type | Required | Meaning |
|---|---|---|---|
| `platform` | string | yes | What it runs on, see below. |
| `url` | string | yes | Where it is, see below. |
| `size` | integer | yes | Its size in bytes, above zero. |
| `sha256` | string | yes | Its SHA-256, 64 lower-case hexadecimal digits. |

An app has one file, its manifest ([`paapeos-app.toml`](app-manifest.md)),
of platform `any`.

## Platforms

`any`, `linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`,
`windows-x86_64`, `android-arm64`, `android-x86_64`.

A reader takes the file of its own platform, and else the one of `any`.
Another name of lowercase letters, digits, `-` and `_` (at most 32) is read
and never chosen, so that a platform added later does not make an older
server refuse the whole index.

## Addresses

A `url` is either:

- an `https://` address, or an `http://` one whose host is this computer
  (`localhost`, `127.0.0.0/8`, `[::1]`), with no user name or password; or
- a path relative to the index: names of ASCII letters, digits, `.`, `_`,
  `-` and `+`, separated by `/`, with no leading `/`, no `..`, no `\`, `?`,
  `#` or `%`.

A `page` is an address of the first kind. An address is at most 2048 bytes.

## Limits

| What | At most |
|---|---|
| the index file | 1 MiB |
| entries | 512 |
| files of an entry | 32 |
| one file the server downloads | `[updates.limits] file_mib` ([configuration](configuration.md#updates)) |

## A newer index

A newer read of an index replaces an older one only if, for every key both
list:

1. the version is not lower; and
2. under the same version the files are the same: the same platforms, sizes
   and SHA-256. An address may change.

An entry may disappear, and a new one may appear. To change a file, raise the
entry's version.

The files of an entry are summed up by a digest: the SHA-256 of the lines
`platform size sha256`, sorted, each ended by a newline. Written
`<key>:<version>@sha256:<digest>`, it says exactly which version is installed
and which an update would bring.

## The project's index

Every release publishes `index.json`, `id = "paapeos"`, `release =
"v<version>"`, listed in the signed `SHA256SUMS`. The release workflow writes
it with `paapeos-index` (`crates/paapeos-release`).

One entry per program, when the release has files of it:

| Key | Files of the release | Platforms |
|---|---|---|
| `server` | `paaped-amd64`, `paaped-arm64` | `linux-x86_64`, `linux-aarch64` |
| `command` | `paapeos-<version>-<target>.tar.gz` and `.zip` | Linux, macOS, Windows |
| `agent` | `paapeos-agent-<version>-<target>.tar.gz` and `.zip` | Linux, macOS, Windows, `android-arm64` |
| `desktop` | `paapeos-desktop-<version>-<target>.tar.gz` and `.zip` | as the release has them |
| `android` | `paapeos-android-<version>-<abi>.apk` | `android-arm64` (`arm64-v8a`), `android-x86_64` (`x86_64`) |

A system's package (`.deb`, `.rpm`, `.msi`, an image archive) wraps one of
these and is not listed. A program's entry has the release's version,
`server.min` `<major>.<minor>.0` (the release itself when it is a pre-release
before that, such as `0.14.0-rc.1`), no `server.before`, the release's page
and the files' addresses under it. A program without files in a release, such
as `android` without a signing key, keeps the entry of the release before.

And one entry per `paapeos-app.toml` under `examples/widgets` and
`examples/apps`: the key is `app.id`; the version, `app.version`; the name and
the description, the manifest's `name` and `summary` with their translations;
`server`, what `app.paapeos` says, which must be `>=a` or `>=a, <b` (without
it, `min` is `0.0.0`). Its file is `app-<id>-<version>.toml`, published by the
release where that version first appears. While `app.version` does not change,
the entry is carried over as it was and keeps that file, so the manifest must
not change either.

The same [rules of a newer index](#a-newer-index) apply when it is written:
the release fails rather than lower a version or change a published one.

## What a reader checks

In this order; the first mistake refuses the whole index, naming the field
(`entries[3].files[0].sha256`):

1. the file is at most 1 MiB;
2. `format` is `1`;
3. it is JSON of the shape above;
4. every id and key is a slug, every text has its length and no control
   character, every kind is `program` or `app`;
5. `server.before`, when given, is above `server.min`;
6. every entry has 1 to 32 files, each platform once, each size above zero,
   each sum 64 lower-case hexadecimal digits, each address as above;
7. no key appears twice.

An accepted index is then compared with the last one accepted from the same
place, as [above](#a-newer-index). A downloaded file is used only when its
size and SHA-256 are the ones listed.
