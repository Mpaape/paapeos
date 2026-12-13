# Security

## What paapeOS can do

- It only reads. On Kubernetes it asks for `get` and `list` on nodes, deployments, statefulsets, ingresses and Longhorn volumes. It never reads Secrets or ConfigMaps.
- It holds no credential for the password vault and cannot read what is in it.
- It makes no outbound request except to the providers in your configuration. The Hugging Face provider, when configured, calls `huggingface.co`.
- Pages carry a content security policy that allows no script.

## What it does not do yet

Version 0.1 has no sign-in. Anyone who can reach its address can see the state of your lab: machine names, app addresses, alert texts. Serve it on a network you trust, or behind a reverse proxy that authenticates. Do not expose it to the internet.

## Reporting a vulnerability

Open a private security advisory on the GitHub repository. Please do not open a public issue for a vulnerability.
