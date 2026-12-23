# 43. Installers: one checked line per system, and packages that only wrap the binaries

Date: 2026-12-18. Status: proposed.

## Context

A release already carries everything a machine needs: the agent and the
command as static programs for Linux (`x86_64`, `aarch64`), macOS (Intel,
Apple silicon) and Windows, the server as a container image, static
programs and Debian packages, a `SHA256SUMS` signed with Sigstore (keyless,
by the release workflow) and `paapeos-agent install`, which sets the agent
up as a service of any of the three systems (ADR 9, ADR 10). What is
missing is a way in that asks nothing of the person: today joining a
machine means choosing the right archive, checking it by hand with cosign,
unpacking it and typing two commands with a token.

The premises bound the answer. Everything that ships is Rust (premise 1),
so the entry has to be as small as a script can be and hand over to the
agent at once. paapeOS is a layer over whatever system a machine runs
(premise 2): no step may need one distribution, package manager or service
manager, and a package for one system only wraps the same binaries. A line
that people paste into a root shell is the most dangerous text the project
publishes, so what it checks and what it never does has to be written down.

## Decision

### The forms the project keeps

| Form | For | Kept because |
|---|---|---|
| **The line** (`/install` for Linux and macOS, `/install.ps1` for Windows), served by the paapeOS server | joining a machine to the pool | it is the only form that works the same on every system, needs nothing installed first, and the server fills it in |
| `paapeos-agent install` / `uninstall` | everything the line does after the download; also by hand | the real installer, in Rust, with its plan and its undo; the line only calls it |
| Static archives and `SHA256SUMS` with its Sigstore bundle | offline machines, people who verify by hand | the source of every other form |
| Debian packages and **RPM packages** | Debian, Ubuntu, Fedora, RHEL and their families | the system's own tools install, list and remove them; built from the same static binaries |
| **An MSI** for the agent on Windows | Windows people and fleet tools that expect one | Windows' own tool installs and removes it; built with the WiX Toolset 3, free (MS-RL) |
| A **winget manifest** and a **Homebrew formula**, as files of each release; the formulas also in `Formula/` of the repository | people who use Homebrew, and whoever submits the manifest to winget-pkgs | generated with the right checksums at release time. The repository is its own tap; a maintainer copies the formulas there by pull request, not the workflow |

Every form installs the same binaries from the same release. None has a
feature the others lack. The Debian and RPM server packages start in token
mode, not with an operator for every local shell: their install scripts
create a 64-hex-character operator token once, mode 0600 and owned by root,
never replacing it. systemd loads that root-only file as a credential for
the otherwise unprivileged service.

### How the line checks what it runs

The chain of trust starts at the server the operator already trusts and
ends at the release workflow's signature:

1. **The server checks the release.** When it first serves an install
   script for a version, the server downloads `SHA256SUMS` and
   `SHA256SUMS.sigstore.json` from the release source (by default the
   project's releases; a mirror when configured) and verifies the bundle in
   Rust: the leaf certificate chains to Sigstore's Fulcio root; it is a
   code-signing certificate (extended key usage `codeSigning`, not an
   authority, no extension twice); it carries the identity of the release
   workflow for that tag
   (`https://github.com/<repository>/.github/workflows/release.yml@refs/tags/vX.Y.Z`),
   the issuer `https://token.actions.githubusercontent.com`, and Fulcio's
   statements that the run built `https://github.com/<repository>`
   (`1.3.6.1.4.1.57264.1.12`) at `refs/tags/vX.Y.Z` (`.1.14`) because the
   tag was pushed (`.1.20`), each required; its key signs `SHA256SUMS`; the
   Rekor log's signed entry timestamp covers the same digest, signature and
   certificate, and its time falls within the validity of the certificate
   (ten minutes), of Fulcio's intermediate and of its root. Only a bundle
   of format v0.3 with one certificate and a signature over the file is
   read: a chain of the older formats, a DSSE envelope or a Rekor v2 entry
   is refused, never guessed at. `SHA256SUMS` and its bundle are read up to
   1 MiB and refused past it, and a file listed twice is refused. The trust
   root (Fulcio's certificates, Rekor's key) is compiled in; nothing is
   fetched to decide whom to trust. If any check fails, the server serves
   no script; the public `/install` says only that the release could not
   be checked, and the reason (which may name a mirror's internal address)
   goes to the server's log and to the enrolment page, which only
   operators see.
2. **The script carries the checked sums.** The server writes into the
   script the version, where to download from and the checksum of each
   archive it may fetch, taken from the verified `SHA256SUMS`. The script is
   the same bytes for every request of a version.
3. **The line checks the script.** The enrolment page shows the line with
   the script's own SHA-256. The line downloads the script to a file of its
   own (`mktemp`, never a fixed name), checks that sum with the system's own
   tool (`sha256sum`, `shasum -a 256`, `Get-FileHash`) and only then runs it.
   On Windows that file is in a directory of its own under `Program Files`,
   where only administrators and the system may write: in an elevated
   PowerShell `%TEMP%` is still the signed-in user's, and a program of
   theirs, at medium integrity, could replace the script between the check
   and the run there.
4. **The script checks the archive.** It picks the archive by system and
   architecture, downloads it into a private directory (on Windows, under
   `Program Files`, closed to all but Administrators and SYSTEM with
   inheritance cut before anything is put in it, so that the agent unpacked
   from the checked archive is the one that runs), compares
   its SHA-256 with the one it carries, unpacks it and runs the agent from
   there: `paapeos-agent install`, which copies itself into place and sets
   up the service, or `paapeos-agent uninstall --purge`, which removes the
   service, the binary, its directory and its account.

So a change to the script in transit fails at step 3, a changed archive at
step 4, and a release not signed by the workflow never gets a script at
all. Someone who controls the server can of course serve anything; that is
the same trust the operator already gives it.

What remains between the check and the run: on Linux and macOS the line
saves the script as the user who pastes it, in a file only they can write,
and the script asks `sudo` for itself; a program running as that user could
replace the file first, but such a program can already wait for that user's
next `sudo`, so no new boundary is crossed. On Windows the elevated session
itself is the one the person opened; nothing the line writes is writable
from outside it.

The workflow keeps signing apart from building: the job that holds
`id-token: write` and signs `SHA256SUMS` only downloads the files, sums
them, signs (in Rekor v1, `--use-signing-config=false`, whose signed entry
timestamp the server reads) and uploads. The winget manifest and the
Homebrew formulas are written by a Rust tool in another job, with read
access only, no token and no cache, so a build script, a procedural macro
or a poisoned cache never sees a token that could get a certificate in the
workflow's name. A test of `paapeos-release` reads the workflow and holds
that rule.

The Android client follows the same rule with a key of its own, since
Android installs an update only when the key is the same: one job builds the
packages and leaves them unsigned, under a name the publishing job does not
look for; another, which runs no Cargo, no Gradle and no cache, holds the
keystore, signs them and reads them back. A repository without the key
publishes its release without them, and the notes say so.

The tag in the identity has two shapes: `v<version>`, a release of
everything, and `android-v<version>`, one of the Android client alone
([ADR 59](0059-updates-of-apps-and-programs.md)). Sums are proven for one tag.
Whoever installs or serves a server or an agent asks for `v<version>` only, so
sums signed for the client alone never prove one of those files; only the
reader of the update index accepts both.

### What the line never does

- **No `curl | sh`.** The script is written to a file and checked before it
  runs; the archives too.
- **No secret in an argument.** The enrolment token travels in the
  environment (`PAAPEOS_ENROLMENT_TOKEN`), never in an argument that `ps`
  or the Windows process list shows, never in a unit or a file. It is the
  pool's enrolment token: valid once, for one machine, 15 minutes by default
  (`[pool] enrolment_ttl_seconds`), created by an operator for this line. A
  permanent token is never put in a line. The shell's history may keep the
  line, and with it the token: once the machine joined it is spent, but a
  line pasted and never run keeps a token that is valid until it expires.
  The Linux and macOS install and uninstall lines therefore start with one
  space, which bash and zsh can exclude from history, and the page says how
  to remove a line that was already saved.
- **No asking.** No prompt, no choice: the script finds the system and the
  architecture, and refuses plainly (changing nothing) when it does not
  know them, when it is not root or administrator and cannot become one
  with `sudo`, or when a check fails.
- **No downgrade of transport.** Downloads use HTTPS, from the release
  source the server wrote in; the script refuses to download over plain
  HTTP unless the server was configured with such a mirror. curl is told so
  for every redirect too; BusyBox's wget cannot be, and what it fetches
  still has to match the checksum before anything runs. The page prefers
  `[server] public_url` to the request's address; without it, a proxy that
  omits `X-Forwarded-Proto` leaves an `http://` line, which the page marks
  plainly as having no TLS.
- **No credential in the scripts.** A mirror address with `user:password@`
  is refused in the configuration: the scripts are public.
- **Nothing left behind.** Temporary files are removed on every exit; the
  uninstall line leaves no service, binary, directory (with its log) or
  account of the agent; what the system's own journal recorded stays there.

### Left for later

- The agent upgrading itself on macOS, Windows and OpenRC (with systemd it
  does: [ADR 53](0053-agent-upgrades.md)).
- Packages for televisions.
- The formulas and manifests in other people's catalogues: the winget-pkgs
  submission is a pull request from a person's account.
- Certificates to sign the Windows and macOS programs, which are bought, and
  a signed macOS package (it needs a paid Apple developer account).
- The install scripts as files of each release. A copy that carries no
  checked sums refuses to run, and the release workflow would have to fill
  one in from its own `SHA256SUMS`; until then only the server serves them.
- Sigstore bundles that carry only a Rekor v2 entry (no signed entry
  timestamp): the server refuses them today and says so.

## Consequences

- A machine joins from the enrolment page with one paste, on Linux, macOS
  and Windows, and nothing is run that was not checked.
- The server makes an outbound request to the release source the first
  time a script for a version is asked for, and keeps the result. An
  operator without internet access points `[pool.install] releases` at a
  mirror of the release files; the signature is still required.
- The scripts are the only product code that is not Rust. They stay short:
  detection, download, one checksum, and the call to the agent.
- Sigstore's trust root changes rarely, but it changes; a release of
  paapeOS is needed when it does.
- The release workflow grows: RPM, MSI, winget and Homebrew files are
  built from the binaries already made, and checked where a runner can.

## Amendment: upgrades of the agent

The check is `paapeos-provenance`, a crate without HTTP, so the agent can
link what the server runs. `[pool.upgrade]` makes the heartbeat's answer name
the installers' version to machines that run an older one, inside a night
window and a few at a time, and only after the server checked that release.
The name is a request, not proof: an agent that upgrades itself has to check
the release's signature before it runs anything from it. How it does is
[ADR 53](0053-agent-upgrades.md).

## Amendment: the desktop client

A release also carries `paapeos-desktop` ([ADR 42](0042-desktop-client.md)):
archives for Linux (x86-64), macOS (both processors) and Windows (x86-64), an
MSI, a winget manifest and a Homebrew formula for macOS. Its window is the
system's webview, so the Linux build cannot be static: it is made on Ubuntu
22.04 and needs glibc 2.35 and WebKitGTK 4.1.

- The MSI is a package apart from the agent's, in a directory of its own: a
  computer in the pool and one that shows the shell are different choices.
  Its shortcut is in everyone's Start menu, and the C runtime is linked in.
- No Debian or RPM package: `paapeos-desktop install` makes the menu entry
  from the archive, for the person alone.
- Neither Windows' nor macOS's certificate is bought. The systems warn, and
  the signed `SHA256SUMS` is what proves the files, as for every other form.

## Alternatives

- **`curl | sh` with HTTPS only.** Common, and unchecked: a script cut in
  half runs half; nothing ties the binary to the release workflow.
- **Verify the signature on the machine** (cosign, or `openssl` and
  PowerShell's own classes). cosign is not on a clean machine; the others
  would put a certificate chain, a log entry and canonical JSON into shell,
  on three systems. The server does it once, in Rust.
- **Let the downloaded agent verify its own signature.** A changed binary
  would answer "verified".
- **Have the server serve the binaries.** It would have to keep every
  architecture's binaries; the release already does, and the checksum makes
  the source irrelevant.
- **One script for all systems.** Windows has no POSIX shell on a clean
  install; PowerShell is there.
- **A long-lived install token**, so the line could be kept in a wiki.
  Whoever read it could join machines forever.
