# paapeos-agent

The paapeOS machine agent: one small binary that runs on any machine
(Linux, macOS, Windows; any architecture) and makes it part of the pool.

> **Status:** skeleton. The binary builds and describes the machine it runs
> on; joining, heartbeats and running tasks are being written. The protocol
> it will speak is fixed in
> [ADR 10](../../docs/adr/0010-agent-protocol.md).

## Place in the architecture

The agent is a client of the JSON API, like `paapeos-cli`, built on
`paapeos-client` and the contract types of `paapeos-core`
(`paapeos_core::pool`, `paapeos_core::api::pool`):

```text
paapeos-agent ──> paapeos-client ──HTTP──> paapeos-web ──> paapeos-app ──> paapeos-core
             └──> paapeos-core (pool types, contract)
```

It always connects to the server, never the other way round, so a machine
behind NAT or a firewall can join. What it does, in order:

1. **Join** once with a single-use enrolment token that an operator created,
   and keep the machine credential it receives in a file only its user can
   read.
2. **Heartbeat**: report capacity and live load (processor, memory, running
   tasks) at the interval the server asks for.
3. **Fetch work** by long polling, run each task as a process, or as a
   container through a container engine's command line when one is
   installed, stream its output in bounded chunks and report how it ended.

The pool, the scheduler and the threat model are explained in
[ADR 9](../../docs/adr/0009-machine-pool-and-scheduler.md) and
[ADR 10](../../docs/adr/0010-agent-protocol.md).
