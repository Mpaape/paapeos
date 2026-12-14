# Use cases

Each module answers one question a person actually asks. A module shows data only when a provider supplies it.

## Context for agents: "What does an AI agent need to know to work here?"

- **Who:** any AI agent asked to do something in the lab, before it starts.
- **One request:** `GET /api/v1/context` (also `/context.md`) returns one Markdown document: the owner's notes first, then the live state of every module.
- **The notes** are a file you write: house rules, how access works, known limits. Everything else is read at the moment of the request, so it cannot go stale.
- **Never** contains secrets: paapeOS holds none that it could print, and the notes file is yours to keep clean.

## Overview: "Is everything fine?"

- **Who and when:** anyone in the house, glancing at a phone or a TV.
- **Shows:** one headline (everything is running, or something needs you), how many health checks pass, how many machines are up.
- **Needs attention:** firing alerts, failing health checks, machines down, apps that do not answer, and providers paapeOS itself could not reach. Each item links to the module where it is explained.
- **Never:** a green screen because a provider is unreachable. A provider failure is itself an item that needs attention.

## Apps: "Where is that thing?"

- **Shows:** every web app as a tile that opens it, with whether it answers right now.
- **Source:** apps listed in the configuration file, plus every Kubernetes Ingress host. Declaring an app once is enough; an Ingress needs no declaration at all.
- **Answering** means any response below HTTP 500: a login page is an app that works. Apps are probed at most once every 15 seconds, however many people are looking.

## Media: "What can we watch, and what is playing?"

- **Shows:** each library of the media server with how many titles it holds, and what is playing right now, for whom and on which player.
- **Needs** a token the server accepts, kept in a file. paapeOS reads libraries and sessions with it and nothing else.
- **Does not** play, transcode or control playback yet.

## Code: "Where are my repositories?"

- **Shows:** the repositories of a Forgejo or Gitea server, most recently updated first, with visibility and open issues, each linking to the code host.
- **Needs** a read-only access token to list private repositories. Without one only public repositories appear.

## Agents: "Are my AI agents running?"

- **Shows:** each agent you declare (an assistant, a coding agent, a memory server) with what it is for, the workload that runs it and a link to open it.
- **Up** means its workload has every replica ready and, when a URL is given, the URL answers. A workload the cluster does not have is down; a cluster that is not configured leaves the agent unknown, never green.

## Infrastructure: "What is running, and where?"

- **Shows:** each machine with CPU, memory and free space on its root filesystem; cluster nodes with readiness, roles and version; workloads with ready and desired replicas.
- **A machine that stops reporting** stays listed for a day, marked down, instead of disappearing.

## Storage: "How much space is left, and is my data safe?"

- **Shows:** real filesystems per machine with free space and usage; replicated volumes with size, replica count and health.
- **ZFS pools** appear once, not once per dataset. Used space is the sum of what each dataset holds; space held only by snapshots is not reported by node_exporter and is not counted.

## Network: "Do all my DNS servers agree?"

- **Why:** a home usually hands out two DNS servers. A name only one of them knows works until that server is down, and then fails in a way that is hard to trace.
- **Shows:** each DNS server and whether it answers; every app host, plus the names you list, as each server resolves it.
- **Needs attention:** a name a server does not know; servers that give different private addresses for the same name; a server that answers nothing (reported once, not once per name).
- **Does not** change DNS records. Public names that rotate between addresses are not flagged.

## Monitoring: "What is wrong right now?"

- **Shows:** firing alerts (not silenced, not inhibited), most severe first, and every health check grouped as the provider groups them, with response time.
- **Does not** send notifications. That stays with Alertmanager.

## Machine learning: "Which models do I have?"

- **Shows:** the models each configured server offers (any OpenAI-compatible server) and the public models of a Hugging Face account.
- **Does not** run inference or download models in 0.1.

## Vault: "Is the password vault up?"

- **Shows:** that the vault answers, its version, and a link to open it.
- **Never** reads, lists or proxies secrets. paapeOS holds no vault credential.
