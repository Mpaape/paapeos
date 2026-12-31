# Use cases

Each module answers one question a person actually asks. This page explains
what each one is for; [the API reference](../reference/api.md) lists their
routes and [the configuration reference](../reference/configuration.md) what
fills them. A module shows data only when a provider supplies it.

## Context for agents: "What does an AI agent need to know to work here?"

- **Who:** any AI agent asked to do something in the lab, before it starts.
- **One request:** `GET /api/v1/context` (also `/context.md`) returns one Markdown document: the owner's rules first, then the live state of every module, marked and fenced as data so that no service's text reads as a rule.
- **The notes** are a file you write: house rules, how access works, known limits. Everything else is read at the moment of the request, so it cannot go stale.
- **Never** contains secrets: paapeOS holds none that it could print, and the notes file is yours to keep clean.

## Overview: "Is everything fine?"

- **Who and when:** anyone in the house, glancing at a phone or a TV.
- **Shows:** one headline (everything is running, or something needs you), how many health checks pass, how many machines are up.
- **Needs attention:** firing alerts, failing health checks, machines down, apps that do not answer, certificates that end within 14 days with nothing to renew them, and providers paapeOS itself could not reach. Each item links to the module where it is explained.
- **Never:** a green screen because a provider is unreachable. A provider failure is itself an item that needs attention.

## Apps: "Where is that thing?"

- **Shows:** every web app as a tile that opens it, with whether it answers right now.
- **Source:** apps listed in the configuration file, plus every Kubernetes Ingress host. Declaring an app once is enough; an Ingress needs no declaration at all.
- **Answering** means any response below HTTP 500: a login page is an app that works. "Not found" (404, 410) and "misdirected" (421) mean something answers but not the app, so the app is degraded. Apps are probed at most once every 15 seconds, however many people are looking.

## Media: "What can we watch, and what is playing?"

- **Shows:** each library of the media server with how many titles it holds, and what is playing right now, for whom and on which player; download queues and speeds; what the media managers are missing; requests waiting for approval.
- **Films and series**, for whoever may browse a media server, members included: a place of its own that opens with what that person was watching, then a row for each shelf and library with its pictures; a library a page at a time; a series with its seasons and episodes, how far each was watched and which comes next. It is on the home of the shell and in the navigation of the pages, and draws the same on a phone, a computer and in the applications ([ADR 64](../adr/0064-films-and-series-in-the-browser.md)).
- **Asking and following**, with a request manager: one search shows what the house already has and what can be asked for; a title is asked after a question, by whoever may; and **Requests** follows each one until it opens, or says why it stopped. From the shell, the pages and the terminal.
- **Needs** a token the server accepts, kept in a file. No page and no answer holds it, nor the address of the server: pictures are served by paapeOS.
- **Does not** play in a browser, nor transcode anywhere. A television or a phone of the house plays in the media server's own application ([ADR 62](../adr/0062-the-house-around-the-players.md)).

## Code: "How is my work going, and where are my repositories?"

- **Shows:** first, the active projects the owner follows and what is in progress; then, in its own tab, the repositories of a Forgejo or Gitea server, most recently updated first, with visibility, open issues and a filter, each with a button to the code host.
- **Needs** a read-only access token to list private repositories. Without one only public repositories appear.

## Agents: "Are my AI agents running?"

- **Shows:** each agent you declare (an assistant, a coding agent, a memory server) with what it is for, the workload that runs it and a link to open it.
- **Up** means its workload has every replica ready and, when a URL is given, the URL answers. A workload the cluster does not have is down; a cluster that is not configured leaves the agent unknown, never green.

## Infrastructure: "What is running, and where?"

- **Shows:** each machine with CPU, memory and free space on its root filesystem; cluster nodes with readiness, roles and version; workloads (daemon sets included) with ready and desired replicas, failed cluster parts first, owner apps grouped by name with each app's workloads together, and the other cluster parts in one counted group; scheduled jobs and their failed runs.
- **Acts:** an operator may restart a workload of a namespace the owner allowed; every attempt is audited.
- **A machine that stops reporting** stays listed for a day, marked down, instead of disappearing.

## Storage: "How much space is left, and is my data safe?"

- **Shows:** real filesystems per machine with free space and usage; storage pools (ZFS) with their state; disks with their SMART health; the cluster's storage claims; replicated volumes with size, replica count and health.
- **ZFS pools** appear once, not once per dataset. Used space is the sum of what each dataset holds; space held only by snapshots is not reported by node_exporter and is not counted.

## Network: "Do all my DNS servers agree?"

- **Why:** a home usually hands out two DNS servers. A name only one of them knows works until that server is down, and then fails in a way that is hard to trace.
- **Shows:** each DNS server and whether it answers; every app host, every ingress route host, plus the names you list, as each server resolves it; the cluster's load balancer addresses and ingress routes.
- **Needs attention:** a name a server does not know; servers that give different private addresses for the same name; a server that answers nothing (reported once, not once per name).
- **Does not** change DNS records. Public names that rotate between addresses are not flagged.

## Networking: "How is the network behaving?"

- **Shows:** the TCP ports declared in `[[networking.ports]]` with whether they are open, their latency and why one failed; the network health checks of `[[networking.health]]` (an HTTP(S) URL or a host and TCP port) with whether each is up, latency and status; current interface throughput per machine and interface from `node_exporter` metrics in Prometheus, with totals; the built-in speed test (`[networking.speedtest]`) with its schedule, whether a run is in progress, the next run and its bounded history; and the newest speed test results from Speedtest Tracker servers with download, upload, ping, jitter, server and provider.
- **Probes itself** the declared ports and health checks (unprivileged TCP connect, or HTTP GET for a URL), bounded in time; their results are cached briefly with the rest of the module. Its built-in speed test runs in one background worker, never overlapping, with timeouts on both phases and the history persisted in the state store; operators can queue a run from the screen button (terminal, web or any client drawing the blocks) or the action `networking_speedtest`.
- **Does not** change firewall rules or scan hosts that were not declared.

## Monitoring: "What is wrong right now?"

- **Shows:** what needs attention, grouped as in the overview (stopped first, including failed scheduled jobs), and how many health checks are in order as one number.
- **Tells you without being looked at**, when you ask it to: an alert, a failing check or anything else that needs attention becomes a notification, an e-mail, a push or a webhook, once it is confirmed and once more when it is over ([how to](../how-to/set-up-communications.md#turn-events-into-messages)).
- **Does not** decide when an alert fires, silence it or group it. That stays with Alertmanager.

## Machine learning: "Which models do I have?"

- **Shows:** the models each configured server offers (any OpenAI-compatible server) and the public models of a Hugging Face account. For a hub with a download queue: how many files are downloading, queued, deferred, failed and done recently, each file's progress and what went wrong, with a link to open the hub.
- **Does not** run inference, download models, or start, pause or cancel a hub's downloads.

## Vault: "Is the password vault up?"

- **Shows:** that the vault answers, its version, and a link to open it.
- **Never** reads, lists or proxies secrets. paapeOS holds no vault credential.

## Services: "What runs here, and what feeds each screen?"

- **Shows:** every registered service with its adapter, the modules it feeds, where it runs and whether it answers, with its latest health samples when a history is kept.
- **Why:** it is the map an agent or a newcomer starts from, and the place to see that a module is empty because its service is down.

## Inventory: "What are the machines, and how are they reached?"

- **Shows:** the machines and devices as the owner declared them (`[[inventory]]`): address, role, system, hardware, what runs there and how each is reached. It is declared, not discovered: it holds what no service can report.
- **Where:** `GET /api/v1/inventory`, the MCP tool `inventory` and a section of the context for agents. It has no page of its own.
- **Never** a secret: in open mode anyone who reaches the server reads it.
