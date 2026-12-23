# 29. The Studio: photos, images, videos and game builds on the lab's machines

Date: 2026-12-17. Status: proposed.

## Context

A homelab is also where a household makes things: photos kept on its own
server, images generated on its GPU, videos cut and converted, games
built. Playing games and watching media are other sections; the Studio is
where a person *creates*. Four parts, each bound by earlier decisions:

- [ADR 3](0003-core-as-a-stable-api.md) keeps `Module` closed, and
  [ADR 16](0016-sections-as-data.md) makes new groups of the navigation
  declared sections. The Studio cannot be a module.
- [ADR 9](0009-machine-pool-and-scheduler.md) and
  [ADR 10](0010-agent-protocol.md) already run work on any machine: a task
  declares what it needs and never names a machine, an operator's profile
  says what may run, and every submit is audited. Converting a video and
  exporting a game are such work; a second job system would duplicate
  every one of those guarantees, and get some wrong. ADR 9 left
  "artifacts beyond logs" for later: a build that cannot hand back its
  build is not a build.
- [ADR 13](0013-app-manifest.md) and [ADR 14](0014-app-protocol.md) let
  apps read capabilities the operator grants. Photos are not the server's
  to grant: they belong to one person.

## Decision

### Where it shows

1. **A declared section whose id is `studio` shows the Studio first**,
   then the apps placed in it (`/sections/studio`,
   `GET /api/v1/sections/studio/apps`). The id is the convention; the owner
   declares the section with its names, icon and order like any other. The
   Studio is reachable whether or not the section is declared:
   `GET /api/v1/studio/ui`, `paapeos studio`, the **studio** tab of the
   terminal interface and MCP tools named `studio_*`.
2. **Calm screens.** The Studio's first screen is one hero (photos, jobs
   on their way) and one card per part with its main line; a card leads to
   a new place, `Target::Studio { part }`, which every front end opens
   (`/studio/{part}` on the web, `POST /api/v1/ui/open` for any client).
   Each part's own screen (`/api/v1/studio/<part>/ui`) leads with its main
   thing (how many photos, what is generating, what is converting, how the
   last builds went) and gives the details after it. Only the existing
   blocks are used. A task of the pool (a video job, a build) opens the
   pool's own task page, with its attempts and its log; its result is
   listed on the part's screen. The terminal's tab shows every part one
   after the other, since a terminal scrolls where a page links.
3. Every part says plainly when it is not configured, and what to add.

### Photos: private to their person

4. A neutral, read-only port (`paapeos_core::studio::photos::PhotoLibrary`):
   counts, the newest items, albums, a search, and a thumbnail. Its types
   have no field for a place, a face or a person, so nothing downstream can
   show one. The first adapter is Immich (OpenAPI 3.4.3).
5. **A library belongs to one person**: its `[[services]]` entry names them
   (`options.person`) and holds that person's own API key. The use case
   shows it only to a caller signed in as a person with exactly that name.
   There is no override: an operator reads no one else's photos, a machine
   none, an anonymous caller none, and another person's library reads as
   one that does not exist (`404`). `Capability::Photos` is never
   grantable to an app (`Capability::grantable`; a manifest that asks is
   refused).
6. The adapter enforces it too: the key's own user id is read once, and
   only assets it owns are kept (a search also returns what a partner
   shares) and served as thumbnails. It never asks for EXIF data or people.
7. **Photos never travel beyond their person's own answers**: not in
   `/context.md` or `/api/v1/context`, not in the event bus, not cached
   across callers, not logged (the adapter logs nothing; its errors name
   the product and the status), not audited (reading is not). MCP serves
   them only to the person's own bearer token, marked untrusted.
8. **Thumbnails go through the server**, because the library is not
   reachable by the person's browser and its key must stay on the server:
   at most 2 MiB, only `image/*` media types, `Cache-Control: private`,
   `X-Content-Type-Options: nosniff` and
   `Cross-Origin-Resource-Policy: same-origin`, so another site cannot
   embed them.

### Images: a generator, its workflows as data

9. A neutral port (`ImageGenerator`): the models it has, submit a job,
   one job's progress and result, the history, and one result image. The
   first adapter is ComfyUI (server routes of release 0.49.2), which has no
   authentication of its own: the operator keeps it on a network only
   paapeOS reaches. Progress is the job's place in the queue and its
   state: ComfyUI gives step-by-step progress only over a websocket, which
   paapeOS does not open.
10. **Workflows are data.** The operator exports a workflow in the
    generator's own format and declares it in `[[studio.images.workflows]]`
    with the places (JSON pointers) where the typed parameters go: the
    prompt, a negative prompt, a seed, the size, the model. A person fills
    only those, each checked (lengths, ranges, a model the generator lists);
    the core writes them at their pointers and never takes a graph from a
    request.
11. Generating is an operator's action, audited as
    `studio.images.generate` with the workflow's id; the prompt is not in
    the audit log. Generating, a video job and a build are actions of the
    catalog ([ADR 23](0023-action-catalog.md): `studio_image_generate`,
    `studio_video_submit`, `studio_build`), so MCP, the command line and
    `POST /api/v1/actions/{id}` run them the same way, inside an operation.
    An operation holds only a digest of the arguments, so never the prompt. A
    result image is served only when the job's own result
    names it, never by a file name from the request.
12. **paapeOS adds no content filter.** What a generator will make is the
    operator's policy, set in the generator and its models.

### Videos and builds: tasks of the pool

13. **A video job and a game build are pool tasks** (kind `studio-video`,
    `studio-build`), submitted through the pool's own use case: they need a
    profile of `[pool.profiles]` (named by `[studio.videos] profile` and
    `[studio.games] profile`), only operators submit, every submit is
    audited, the scheduler places them by what they declare (processor,
    memory, scratch disk, time, GPUs), and they never name a machine.
14. **Arguments are built from typed parameters, never from a command
    line.** A video job is a preset (data: `[[studio.videos.presets]]`,
    with its kind `transcode`, `cut` or `thumbnail`, its codecs, quality,
    size and needs) applied to a source; the core builds ffmpeg's
    arguments from those values alone, each from a closed list or a range.
    The source is an immutable input of the pool (a bundle by its SHA-256,
    and a file name in it, checked as a relative path). The container image
    is the operator's (`[studio.videos] image`).
15. **Engines are data.** `[[studio.games.engines]]` names an image, a
    program and an argument template with closed placeholders
    (`{project}`, `{preset}`, `{output}`); Godot's headless export is the
    first. Another engine needs configuration, not code. A project
    (`[[studio.games.projects]]`) names its engine, its git repository and
    its export presets; a build is a commit (by its full id, an input of the
    pool) and one preset. Who started it, its log and its artifacts are the
    task's.
16. **Artifacts of the pool.** A task may name a directory of its scratch
    space (`artifacts`); after a successful run the agent uploads each
    regular file in it (no links, at most 64 files, bounded in size per
    task by `[pool] artifact_bytes`), in pieces of at most 1 MiB, to
    `PUT /api/v1/pool/attempts/artifacts`, with the attempt's fencing token
    like logs and reports: only the current attempt is heard; an older
    start, another machine or an ended attempt is refused and recorded. The
    agent creates the directory before the task runs, since FFmpeg and
    Godot do not create the directory of their output. The server
    checks each file's SHA-256 and keeps it beside its state file, per
    attempt. Viewers list and download them
    (`GET /api/v1/tasks/{id}/artifacts`, `.../{generation}/{name}`).
    The cluster runner does not collect artifacts, so a task that asks for
    them never goes to it.

## Consequences

- A household gets its photos, a generator, video jobs and game builds in
  one place, with no new module, and an owner who does not declare the
  section sees nothing new in the navigation.
- Photos cannot be seen by an operator. Someone who runs the lab and
  needs to know whether a library works reads the service map's health.
- Converting a video or building a game costs an operator's submit, as any
  task of the pool does. That is deliberate: it runs code on a machine.
- The pool gains artifacts, usable by any task, not only the Studio's.
  They take disk beside the state file; the operator bounds them.
- A video's source must reach the machine as a bundle of the pool (its
  bundle directory or a shared mount). The server has since learnt to take
  and serve bundles, and the agent to download the one its task names; the
  Studio still only names a digest.
- ComfyUI has no authentication; paapeOS cannot add one. The docs say to
  keep it on a network only paapeOS reaches.
- The jobs of the pool are proven end to end without FFmpeg, Godot or a
  container runtime: a test-only engine (`crates/paaped/examples/
  fake_container_engine.rs`, never shipped) answers the agent as Docker
  does and writes what the images would. What the real images do with the
  arguments is checked against their documentation (FFmpeg 9.1, Godot 4.8),
  not run in CI.

## Alternatives

- **A job system of the Studio's own** (a queue of ffmpeg runs on the
  server). Rejected: one machine, no scheduler, no fencing, a second audit
  trail; the pool already does this.
- **A free command line for ffmpeg or the engine.** Rejected: it would be
  remote execution of anything a person types; typed presets and templates
  with closed placeholders keep the command the operator's.
- **Photos as a capability granted to apps, or seen by operators.**
  Rejected: a person's photos are theirs, not the installation's.
- **Thumbnails as links to the library.** Rejected: they would need the
  library reachable from the browser and its key in the page.
- **Workflows sent by the client.** Rejected: a graph can load any model
  and run any node the generator has; the operator decides which
  workflows exist.
