# Set up the Studio

The Studio is where a person creates things with the lab's machines: their
own photos, images from a generator, video jobs and game builds. Playing
games and watching media are other sections. This guide turns each part on;
each one works without the others, and a part that is not set up says so on
its screen, with what to add. The decisions are in
[ADR 29](../adr/0029-studio.md); every key is in the
[configuration reference](../reference/configuration.md#studio).

## Show it in the navigation

Declare a section whose id is `studio`; it shows the Studio first, then any
app placed in it:

```toml
[[sections]]
id = "studio"
icon = "palette"
order = 45
names = { en = "Studio", es = "Estudio", pt = "Estúdio" }
```

Without it the Studio is still reachable: `paapeos studio`, the **studio**
tab of `paapeos tui`, `GET /api/v1/studio/ui` and the MCP tools `studio_*`.
Its first screen is calm on purpose: one line of numbers and one card per
part; a card opens the part (`/studio/photos`, ...) with its details.

## Photos: each person's own

One `[[services]]` entry per person, with **that person's own** Immich API
key (Account settings, API keys) and the permissions `user.read`,
`asset.read`, `asset.view`, `asset.statistics` and `album.read`:

```toml
[[services]]
id = "photos-alice"
adapter = "immich"
url = "http://192.0.2.41:2283"
token_file = "/run/secrets/paapeos/immich-alice"
[services.options]
person = "alice"   # exactly the name alice signs in with (or her token's name)
```

Only alice sees these photos: not an operator, not another person, not an
agent with someone else's token, and never in the context for agents, the
logs or the audit log. Places, faces and people are never read. Check with
alice's token:

```sh
paapeos studio photos
paapeos studio photos --search beach
paapeos studio thumbnail photos-alice <photo id> --out photo.webp
```

The adapter was written from Immich's OpenAPI specification at version
3.4.3; search uses smart search when the server has machine learning on,
and file names otherwise.

## Images: a generator and your workflows

ComfyUI (server 0.49.2) has **no authentication of its own**: keep it on a
network only paapeOS reaches. paapeOS adds no content filter; what the
generator makes is your policy, set in the generator and its models.

1. In ComfyUI, build a workflow and export it with *Export (API)*. Save the
   JSON where the server can read it.
2. Find where the prompt goes (for the default workflow, node `6`, input
   `text`) and any other value you want people to set.
3. Declare the generator and the workflow, with a JSON pointer per slot:

```toml
[[services]]
id = "comfy"
adapter = "comfyui"
url = "http://192.0.2.42:8188"

[[studio.images.workflows]]
id = "poster"
name = "Poster"
file = "/etc/paapeos/workflows/poster.json"
slots = { prompt = "/6/inputs/text", negative = "/7/inputs/text", seed = "/3/inputs/seed", width = "/5/inputs/width", height = "/5/inputs/height", model = "/4/inputs/ckpt_name" }
```

`paaped --check` reads the file and refuses a pointer that is not in it.
People run only your workflows, with only the parameters you gave slots;
operators run them (`paapeos studio generate poster --prompt "..."`),
audited without the prompt.

## Videos and game builds: tasks of the machine pool

Both run as tasks of the [machine pool](../explanation/pool-and-scheduler.md):
the scheduler places each by what it needs, never on a machine you name;
only operators submit, under a profile; every submit is audited; the log and
the result are the task's. Turn the pool on and add machines first
([add a machine to the pool](../tutorials/add-a-machine-to-the-pool.md)),
with a container engine (Podman or Docker) on them.

Give the Studio a profile that allows its images and only the agent's
container runner (the cluster runner neither fetches inputs nor keeps
results):

```toml
[pool.profiles.studio]
images = ["docker.io/jrottenberg/ffmpeg:9.1-ubuntu2404", "docker.io/barichello/godot-ci:4.8"]
runners = ["container"]
max_gpus = 1
```

### Videos

```toml
[studio.videos]
image = "docker.io/jrottenberg/ffmpeg:9.1-ubuntu2404"   # its entry point is ffmpeg
profile = "studio"

[[studio.videos.presets]]
id = "web-720"
name = "Web, 720p"
kind = "transcode"
video = "h264"
quality = 23
max_height = 720
audio = "aac"
container = "mp4"

[[studio.videos.presets]]
id = "still"
name = "Thumbnail"
kind = "thumbnail"
max_height = 360
```

A job's source is a bundle of the pool: a tar archive named by its SHA-256.
The agent reads it as `sha256-<digest>.tar` in its bundle directory (or a
shared mount given to `paapeos-agent run --bundles`), and downloads it from
the server when it is not there (send it with
`paapeos pool bundles add trip.tar`):

```sh
tar -cf trip.tar trip/day1.mov
sha256sum trip.tar                    # the digest
cp trip.tar <the agent's directory>/bundles/sha256-<digest>.tar
paapeos studio video web-720 --bundle <digest> --file trip/day1.mov
paapeos studio video still --bundle <digest> --file trip/day1.mov --at 12.5
paapeos studio videos                 # progress, then the result
paapeos tasks artifacts <task id> 1/day1-web-720.mp4
```

The arguments are built from the preset alone (FFmpeg 9.1); nobody types a
command line, and a file name cannot carry an option, a protocol or a
pattern. An NVENC preset (`h264_nvenc`, `hevc_nvenc`) asks for one GPU and
needs an image built with NVENC and the NVIDIA container toolkit on the
machine.

### Game builds

An engine is data: an image, a program and an argument template with only
`{project}`, `{preset}` and `{output}`. Godot 4.8's headless export:

```toml
[studio.games]
profile = "studio"

[[studio.games.engines]]
id = "godot-4"
name = "Godot 4.8"
image = "docker.io/barichello/godot-ci:4.8"
program = "godot"
args = ["--headless", "--path", "{project}", "--export-release", "{preset}", "{output}"]

[[studio.games.projects]]
id = "space-rocks"
name = "Space Rocks"
engine = "godot-4"
repository = "https://git.example.org/games/space-rocks.git"
exports = [{ preset = "Linux", file = "space-rocks.x86_64" }, { preset = "Web", file = "index.zip" }]
```

The image must hold the export templates of its Godot version, and the
project's `export_presets.cfg` the presets you list. A build is a commit by
its full id and one listed export:

```sh
paapeos studio build space-rocks --export Linux --commit "$(git rev-parse HEAD)"
paapeos studio games                  # who started each build, how it went, what it left
paapeos tasks logs <task id> --follow
paapeos tasks artifacts <task id> 1/space-rocks.x86_64
```

Another engine needs no code: declare it with its own image, program and
template.

## Artifacts

What a video job or a build leaves is kept as the task's artifacts, beside
the server's state file in `<[state] path>.artifacts/`, at most
`[pool] artifact_bytes` a task (4 GiB by default). Remove a task's directory
there to free the space.
