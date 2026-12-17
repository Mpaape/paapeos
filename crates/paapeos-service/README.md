# paapeos-service

Puts a paapeOS binary in place as a service of the system it runs on, and
takes it away again: `paapeos-agent install` and `paaped install` use it.

- **Pure plan.** From a `Description` of the service and the facts of the
  system (`System`, `Facts`) it computes a list of typed steps
  (`Plan`): accounts, directories with their permissions, the binary, the
  unit, the commands of the service manager. The plan does no I/O, so it is
  tested for Linux, macOS and Windows on any system; `--dry-run` prints it.
- **Executor.** `execute` runs a plan step by step. When a step fails it
  undoes what the run did, newest first, and says what it could not undo.
- **Adapters per system.** systemd or `OpenRC` on Linux (whichever runs; with
  neither it refuses and says what to run by hand), launchd on macOS, the
  service control manager on Windows, under the virtual account
  `NT SERVICE\<name>`. Nothing here needs one distribution.
