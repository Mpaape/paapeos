# Live proofs

What the tests cannot prove on their own: an adapter against the real
product, or code against a system its author does not have. Each script here
is one job of [`live.yml`](../workflows/live.yml), on a hosted runner. The
workflow is never a required check.

These scripts are CI, like `packaging/*/test.sh`; nothing here ships.

## Run it

| When | What runs | Images |
|---|---|---|
| `gh workflow run live.yml --ref <branch> -f only=<target>/<product>` | what `only` names: products or whole targets, separated by spaces | pinned, or the moving tags with `-f latest=true` |
| the same without `only` | everything, but the scripts with `when=asked` | the same |
| every Monday, on `main` | the same | the moving tags |
| a pull request that touches a script, its tests or the workflow | what it touches; everything when it touches what all share | pinned |
| a push to `live/<target>/<product>`, or below it (`.../<task>`) | that product | pinned |
| a push to `check/linux/<task>` | `check/linux` and `check/linux-test`: the workspace linted and tested on Linux | – |

The last two are for a branch without a pull request:
`git push origin HEAD:check/linux/my-task`. Delete that branch once it has
answered. `gh workflow run` works only once `live.yml` is on `main`.

## Add a product

Two files, and no list to edit:

1. `.github/live/<target>/<product>.sh`: starts the product and leaves it
   with an account, a token and something to read.
2. `crates/paapeos-providers/tests/live_<target>.rs`: a module with the
   product's name (`-` becomes `_`), and its tests in it. `personal/miniflux`
   is the pattern.

Names are `a-z`, `0-9` and `-`. A file whose name starts with `_` is a helper
and is never run as a product.

### The script

It runs with bash, from the root of the repository, on a clean runner. It
sources [`_lib.sh`](_lib.sh) and:

- pins every image by digest; the product's own goes through `live_image`, so
  the weekly run can take the moving tag;
- publishes ports on `127.0.0.1` only;
- makes its passwords up with `live_secret` and keeps what the product hands
  out with `live_keep`: both write a file in `$LIVE_DIR` and mask the value.
  Never print one, and keep `set -x` off;
- waits with `live_wait` or `live_until`, never with a fixed `sleep`;
- ends with `live_export URL <address>` and, when there is a token,
  `live_export TOKEN_FILE <file>`. The test sees
  `PAAPEOS_LIVE_<PRODUCT>_URL` and so on. Other names are allowed.

Containers keep running after the script; their logs are printed when
something fails. What is left in `live-artifacts/` is uploaded: never a
secret.

Options go in one comment of the script, `# live: <option> ...`:

| Option | Default | |
|---|---|---|
| `runs-on=<runner>` | `ubuntu-latest` | another one needs `proof=script` |
| `minutes=<n>` | `20` | the job's time limit |
| `proof=script` | `proof=test` | there is no Rust test: the script fails when the proof does |
| `rust=yes` | no | sets Rust up before the script |
| `cache=<name>` | its own | with `rust=yes`, reads the cargo cache of another job (`<cache-key>-<job id>`) |
| `when=asked` | always | runs only when it is named or changed |

### The tests

`tests/live/mod.rs` gives `live::product("<product>")`: `None` where nothing
started it, so `cargo test` passes on any computer, and a failure in the
workflow, which sets `PAAPEOS_LIVE_REQUIRED`. A product whose module has no
test fails too. `Product::build` makes the adapter from a `[[services]]`
entry, as the server does, so its options and its token are tested with it.

To try one by hand, on a computer with Docker, `jq` and `openssl`:

```sh
export LIVE_DIR=$(mktemp -d)
bash .github/live/personal/miniflux.sh
set -a; . "$LIVE_DIR/env"; set +a
cargo test -p paapeos-providers --test live_personal miniflux::
```

When a product answers something the adapter did not expect, repair the
adapter in the same change and add the real shape, cleaned of anything
private, to `tests/fixtures/<product>`.
