# Deploy and update

paapeOS is one static binary. Its configuration is one file; its own state (the audit log and the health history) is one redb file at `[state] path`, or memory when no path is set. Deploying is "run the binary with a config", updating is "replace the binary".

Check a configuration before using it:

```sh
paaped --config config.toml --check
```

## Kubernetes

```sh
# edit deploy/kubernetes/config.toml, then
kubectl apply -k deploy/kubernetes
```

This creates the `paapeos` namespace, a service account that can only `get` and `list` nodes, deployments, statefulsets, daemonsets, cronjobs, jobs, persistent volume claims, services, ingresses and Longhorn volumes, the deployment and a service. Add an Ingress for your own host name. The comments in `deploy/kubernetes/paapeos.yaml` say which screen needs each resource; a resource left out of the role shows as failed (HTTP 403) on its screen and nothing else breaks.

The configuration is a generated ConfigMap whose name includes a hash of its content: changing `config.toml` and applying again rolls the pod.

### Persistent state

Without `[state] path` the audit log and the health history are lost when the pod restarts. To keep them, mount a volume (a PersistentVolumeClaim of a few megabytes) at `/var/lib/paapeos` and set:

```toml
[state]
path = "/var/lib/paapeos/state.redb"
```

The state file has a single writer: redb locks it, and a ReadWriteOnce volume attaches to one node. Keep `replicas: 1` and `strategy: Recreate` (as `deploy/kubernetes/paapeos.yaml` does), so an update stops the old pod before the new one opens the file. A rolling update with a surge pod would never finish.

Run one replica: the file is opened by one process at a time.

### Tokens

Create a token with `paaped token new --name agent --role viewer`, and either paste the `[[auth.tokens]]` entry it prints (only the hash), or store the token itself in a Secret, mount it, and point `token_file` at it. Then set `[auth] mode = "token"`.

### Allowing restarts

The shipped role only reads. To let operators restart workloads of a namespace, list it in `[actions] restart_namespaces` and grant `patch` there:

```yaml
apiVersion: rbac.authorization.k8s.io/v1
kind: Role
metadata:
  name: paapeos-restart
  namespace: apps            # one Role and RoleBinding per allowed namespace
rules:
  - apiGroups: [apps]
    resources: [deployments, statefulsets, daemonsets]
    verbs: [patch]
---
apiVersion: rbac.authorization.k8s.io/v1
kind: RoleBinding
metadata:
  name: paapeos-restart
  namespace: apps
roleRef:
  apiGroup: rbac.authorization.k8s.io
  kind: Role
  name: paapeos-restart
subjects:
  - kind: ServiceAccount
    name: paapeos
    namespace: paapeos
```

## Docker Compose

```sh
cd deploy/compose && cp ../../config.example.toml config.toml   # edit it
docker compose up -d
```

## systemd

Download `paaped-amd64` or `paaped-arm64` from the release, check it against `SHA256SUMS`, install it as `/usr/local/bin/paaped`, put the configuration at `/etc/paapeos/config.toml` and install `deploy/systemd/paapeos.service`.

## Offline or private registry

Each release carries the image as an archive (`paapeos-image-<version>-<arch>.tar`). Load it where the node can see it:

```sh
docker load -i paapeos-image-0.9.0-amd64.tar          # Docker
k3s ctr images import paapeos-image-0.9.0-amd64.tar   # k3s, on every node
```

The manifests use `imagePullPolicy: IfNotPresent`, so a loaded image is used without contacting a registry.

## Updating

- **Versions** follow semantic versioning. Within a major version, a configuration file that worked keeps working.
- **Unknown configuration keys are an error**, on purpose: a typo fails at start instead of being silently ignored. Run `--check` with the new version before switching.
- **Kubernetes:** change the image tag and apply. The deployment keeps the old pod until the new one answers `/healthz` (`maxUnavailable: 0`), and the server finishes in-flight requests on SIGTERM.
- **Rolling back** is setting the previous tag. A version before 0.9 refuses a file with `[auth]`, `[actions]` or `[state]` (unknown keys are errors): take those sections out to roll back. The state file is left as it is.
- **Which version is running:** the bottom of the navigation, or `GET /api/v1/version`.

## Releasing (maintainers)

Set the version in `Cargo.toml`, commit, and push a tag `vX.Y.Z`. The release workflow refuses a tag that does not match the version, then tests, builds amd64 and arm64 binaries, pushes the multi-architecture image and publishes the release with checksums.
