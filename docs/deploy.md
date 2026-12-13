# Deploy and update

paapeOS is one static binary with no database. All state is the configuration file, so deploying is "run the binary with a config" and updating is "replace the binary".

Check a configuration before using it:

```sh
paaped --config config.toml --check
```

## Kubernetes

```sh
# edit deploy/kubernetes/config.toml, then
kubectl apply -k deploy/kubernetes
```

This creates the `paapeos` namespace, a service account that can only `get` and `list` nodes, deployments, statefulsets, ingresses and Longhorn volumes, the deployment and a service. Add an Ingress for your own host name.

The configuration is a generated ConfigMap whose name includes a hash of its content: changing `config.toml` and applying again rolls the pod.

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
docker load -i paapeos-image-0.2.0-amd64.tar          # Docker
k3s ctr images import paapeos-image-0.2.0-amd64.tar   # k3s, on every node
```

The manifests use `imagePullPolicy: IfNotPresent`, so a loaded image is used without contacting a registry.

## Updating

- **Versions** follow semantic versioning. Within a major version, a configuration file that worked keeps working.
- **Unknown configuration keys are an error**, on purpose: a typo fails at start instead of being silently ignored. Run `--check` with the new version before switching.
- **Kubernetes:** change the image tag and apply. The deployment keeps the old pod until the new one answers `/healthz` (`maxUnavailable: 0`), and the server finishes in-flight requests on SIGTERM.
- **Rolling back** is setting the previous tag. There is no data to migrate.
- **Which version is running:** the bottom of the navigation, or `GET /api/v1/version`.

## Releasing (maintainers)

Set the version in `Cargo.toml`, commit, and push a tag `vX.Y.Z`. The release workflow refuses a tag that does not match the version, then tests, builds amd64 and arm64 binaries, pushes the multi-architecture image and publishes the release with checksums.
