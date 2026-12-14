# 1. Read-only first; actions only with sign-in

Date: 2026-12-13. Status: superseded by [ADR 4](0004-actions-with-tokens-and-audit.md).

## Context

A control panel is expected to act: restart a workload, read logs. paapeOS is reachable by everyone on the network it is served on, and version 0.1 has no sign-in.

## Decision

Version 0.1 only reads. It requests `get` and `list` from Kubernetes, never touches secrets, and holds no credential for the password vault. The interface shows no control that does nothing.

Actions will be added in the same release as sign-in, behind it, and with an audit record of who did what.

## Consequences

- An unauthenticated visitor can see the state of the lab but cannot change it.
- Until then, acting on a problem means opening the tool that owns it; paapeOS links to it.
