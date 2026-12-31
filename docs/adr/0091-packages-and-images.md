# 91. Packages and images: a repository is a place, here or in a cloud

Date: 2026-12-25. Status: proposed; the half that reads is in place since 2026-12-30, and [copying and deleting are not](#what-is-in-place). Builds on [ADR 7](0007-service-registry.md), [ADR 23](0023-action-catalog.md), [ADR 66](0066-modules-are-neutral-apis.md) and [ADR 88](0088-one-figure-a-screen.md). Amends [ADR 34](0034-updates.md): the client of container registries is no longer of the updates alone, and learns to write.

## Context

Whoever runs a network keeps container images, the Linux packages of their own programs and the packages their Windows computers install. They want them on their own storage, or in a cloud, or in both, and today each has a page of its own, or none. paapeOS reads container registries already, to know what is newer (ADR 34), and shows nothing of what they hold.

The programs that keep such things were read for this record, in their own documents and, where those are silent, in their source:

| | Lists what it holds | Says sizes | Takes a file in pieces | Deletes |
|---|---|---|---|---|
| [OCI distribution](https://github.com/opencontainers/distribution-spec/blob/main/spec.md), what every registry speaks | the tags of a repository. **No list of repositories**: `/v2/_catalog` is older than the specification and not in it | in the manifest, a request each | yes: `PATCH` with a range, and a question that answers how far it came | a tag or a manifest; a registry may refuse either |
| Forgejo, images | `/v2/_catalog`, and its own API | its own API, a request a version | yes. Asked how far an upload came, it answers one byte too many | a tag alone, by its own API; by digest, every tag of it |
| Forgejo, Debian, RPM and NuGet | [its own API](https://forgejo.org/docs/latest/user/packages/): one row a version, with who sent it and when. **Not the distribution, component or group** a file is in | a request a version, with the SHA-256 | no: one `PUT` | yes |
| GHCR | [the API of GitHub](https://docs.github.com/en/rest/packages/packages), with a classic token even for what is public | no | its documents do not say; a layer has at most 10 GB and an upload at most 10 minutes | by that API, and not a public version with more than 5,000 downloads |
| Docker Hub | [an API of its own](https://docs.docker.com/reference/api/hub/latest/) | that API | its documents do not say | nothing documented |
| A Chocolatey feed | the [NuGet API](https://learn.microsoft.com/en-us/nuget/api/overview), version 3 in JSON; version 2, OData in XML, is the only one the public Chocolatey feed speaks | version 2, with a SHA-512; version 3 says neither | no: one `PUT` | the server decides whether it deletes or only hides |

So three things a port must not assume: that a place can say what it holds, that a delete deletes, and that a cut transfer can go on.

## Decision

**A module `packages` (capability `packages`, in the group of the infrastructure) with one port, `PackageRepository`, in `paapeos_core::packages`. A repository is a place, whatever program keeps it and wherever it is, and says of each kind what can be done there.**

### What is in it

1. **Four forms of file, three families.** `image` (a container image, or another artifact a registry keeps), `deb` and `rpm` (Linux), `nupkg` (Windows, and libraries of .NET). The families are what the figure and the screen divide by. The core knows forms of files, never a product.
2. **A thing is named `kind:repository/name@version`**, such as `image:nas/lab/site@1.4.2`. The repository is the id of its `[[services]]` entry. Every part is checked when it is read, so none can change a path an adapter builds, nor a line a person copies into a terminal. What a repository holds under another name is left out of the list, and counted.
3. **The mark "on the network" or "in the cloud" comes of the address**: what its name resolves to, as the server sees it, is a private address or a public one. Nobody writes it down, and while the name does not resolve there is no mark.
4. **Each repository says what it can do, for each kind** (`Offer`): whether it lists all or only the names its options give, whether something may be sent, whether a cut transfer goes on, and what a delete does (`Deletion`: the version alone, every version with the same digest, hidden only, or none). A screen offers what the offer says and nothing else.

### Reading

5. **No screen waits for a registry.** Sizes cost a request a version, and Docker Hub counts them. The use case reads every repository in the background (every six hours, fifteen minutes after one that failed, after each action, and when asked), keeps what it read in the state store and shows it with its time. A repository that does not answer keeps what was last read, and says so.
6. **Room is counted by content**: a layer in ten images is there once. It is what the repository says it holds, not what the disk lost: a registry frees a layer at its own cleaning. Where something could not be read the sum says "at least".
7. **The limit is the smaller of two**: the quota the repository reports, and `limit_gb` in the settings. The warning comes at `warn_percent`, 85 unless changed. Without a limit there is an amount and no warning.
8. **Who uses an image is what the updates know** (ADR 34). An image is in use when something runs its digest, from whatever address it was taken, or is declared with its address and tag, because it is asked for again at the next start. For packages of a system nobody can tell, and it is said.

### Copying

9. **A copy is of a digest.** The person is shown one, and a tag that moved since is refused. The bytes of every manifest are passed on unchanged, so the digest is the same at both ends; an image of several platforms is copied whole, for the same reason. Signatures and descriptions that refer to the image (its *referrers*) go along.
10. **`contents` gives the parts, in the order they must be sent**: layers first, then the manifests that name them, the root last. For a package it is the one file. The use case walks that list; a part that the other end has, or can take from a neighbour on the same registry (a cross-repository mount), is not sent. An adapter knows one part at a time and nothing of the copy.
11. **It passes through the server, in pieces, and is never held whole**, in memory or on disk. The server has the credentials of both ends; nobody else needs them.
12. **It is a task that survives.** `CopyJob` is written before each part and every 64 MiB: a restart, or a cut, goes on from the last byte the other end confirmed. The offset kept is the one the registry gave with the last piece; it is asked how far it came only when it refuses that one. Where a repository takes a file only whole, the file starts again, and the screen says so before. A failure that may pass is tried again, five times without progress; any other ends the copy with its reason. One copy runs at a time and the others wait their turn. It is an operation of the catalog (ADR 23), followed until it ends; its progress is its bytes.
13. **Nothing is replaced in silence.** A version with the same digest there is a copy already done. A tag that means something else is replaced only when that was asked. A file is never replaced: apt, dnf and NuGet remember its sum.
14. **What was copied is checked at the other end**: a registry refuses a part that is not its digest, and the digest it answers is compared; a file is hashed as it passes, against the sum the source gives. A source that gives none (NuGet version 3) is copied, and the copy says that it was not compared.

### Deleting

15. **Never what something runs.** `may_delete` refuses a version in use, every version that falls with it, and one platform of an image that a tag still names. When a source that would know did not answer, it refuses too: not knowing is not "no". Where nothing is set up that could know, the question before the action says that nobody knows. It also says which tags fall together, and where a delete only hides.
16. **Copying and deleting are for an administrator** (the role `operator`), confirmed and in the audit log with the exact name and digest, as every action is.

### Using it

17. **The lines for a device are data** (`Way`): for each system and program, steps (trust the certificate, sign in, add the source, refresh, get, send), each with the exact text and, when it is a file, its path. The adapter writes them, since only it knows the addresses its product serves and its signing key; the core holds the type and the check that a value is plain enough for a command. A secret is never in a line: a credential is a place to fill in. The step for the certificate is there when the address is served with one that devices do not know already (ADR 33).

### The adapters

18. **`forgejo`** gains the capability: its API for the four kinds, the registry client for the images. What its API does not say (distribution, component, group) is in the service's options, `stable/main` and no group unless changed.
19. **`oci`**, for any registry by its address. Listing: `/v2/_catalog` where it is answered; the API of GitHub for `ghcr.io` and of Docker Hub for `docker.io`, which are other addresses and other credentials; and the names in the options for all others.
20. **`nuget`**, for a feed anywhere: version 3 where there is a service index, version 2 where there is not.
21. **Credentials are files**, as for every adapter. Without one a repository is read only.
22. **What exists is used.** The registry client of the updates moves to a place of its own and serves both; it gains the scope to push, ranges, uploads and the referrers, with the tag that stands for them where a registry has no such route. `oci-spec` (Apache-2.0) for the types of manifests, `quick-xml` (MIT) for the feeds of version 2. `oci-client` is not taken: it would be a second client beside one that has the rate limits, the redirects and the token exchange tried already.

Forgejo is the first program behind the module; any registry of the distribution API, and any NuGet feed, is the second that shows the port is not Forgejo's own (ADR 66).

## What is in place

Written on 2026-12-30. **The reading half is there: the three adapters, the reading in the background, the API, the action that reads now, the command, the tool for agents and the place itself. Nothing is copied and nothing is deleted.** The rules for both (points 9 to 15) are in `paapeos_core::packages` with their tests, no adapter implements the writes or `open`, and every `Offer` says `takes: false` and `deletion: none`. So no screen offers either.

What was decided while it was built:

- **The place is a section of the system, `packages`**, that the server adds when a service keeps packages, as it adds the updates ([ADR 92](0092-one-place-each.md)). It is no value of `Module`.
- **The figure is what takes the room** (`load`, [ADR 88](0088-one-figure-a-screen.md)): a disc a thing, the largest first. The families of point 1 are in the row of each repository. With several images on one base the discs count that base in each, and the number beside them counts it once; the ring is how much of the limits is taken, only when every repository has one.
- **The lines are a place of their own**, one step from the repository or from one thing of it. One system is shown at a time, and each line has its button to copy it. The step for the certificate (point 17) is a way to the page that installs the server's authority, shown for an address of the network with TLS: the adapters do not know which authority signed it. For a registry without TLS there are the lines that Docker and Podman need.
- **At most 5,000 versions of a repository are read.** Past that it says that there is more. A public feed is read by the names in its options.
- **`oci` does not use the API of GitHub nor of Docker Hub** (point 19). `docker.io` and `ghcr.io` are read by the names in the options, and need them.
- **A feed of version 3 says no size; the address of the file does**, by a `HEAD` for each version, or a `GET` whose bytes are not read where the feed has no `HEAD`, as Forgejo's.
- **Two crates of point 22 were not needed.** `roxmltree`, already here, reads the feeds of version 2, and the few fields of a manifest are read by `serde`: `oci-spec` would have brought fourteen more crates for them, and a copy passes manifests on unchanged.
- **The limit** of a repository is `limit_gb` and `warn_percent` in the options of its service. No adapter reports a quota yet.

## Consequences

- One screen for what is on the storage at home and in a cloud, and a thing goes from one to the other without a computer in between.
- The server carries the bytes twice, in and out. A copy of 5 GB from a cloud is 5 GB on the network's line, and on a slow server it takes its time.
- An image of twelve platforms is copied with twelve. Copying one is possible later, by the digest of its own manifest: another thing with another name, not a smaller copy.
- What a screen shows may be hours old, and says so.
- The room shown and the room lost on the disk differ until the registry cleans up.
- Deleting is refused more often than some would like: when the cluster does not answer, nothing it might run is deleted.
- An owner on GHCR keeps a classic token, the only kind GitHub's list takes, apart from the one that pushes.

## Alternatives

- **One module a kind.** Three screens with one figure, one list and one action each, and the same storage behind them. The family is a filter.
- **A port that copies whole** (`copy(from, to)`). Shorter to call, but each pair of adapters would hold the loop, the retries and the journal, and a cut would start again.
- **Give the copy to a machine of the pool, with a ready program** (skopeo, crane). Good programs, and images only. The machine would need both credentials, and the server would read progress from a program's output. It can come as a second way when a server is too small.
- **Keep the parts on the server's disk between the ends.** Simple to resume, and it needs as much free disk as the largest image.
- **Count the versions' sizes.** One request less a version, and a sum that can be ten times what is there.
- **Delete what is old by a rule of ours.** Repositories have such rules and know what they hold. This module shows and does what is asked.
- **Mark a place as local by hand in the settings.** One more thing to write and to be wrong.
