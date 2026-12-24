# Tutorial: your first paapeOS on Kubernetes

In this tutorial you deploy paapeOS inside a Kubernetes cluster with the
manifests in `deploy/kubernetes/`, see the cluster's nodes and workloads on
the Infrastructure screen, and become its administrator. Its users, audit log
and health history are kept on a volume. It takes about fifteen minutes.

## What you need

- A cluster and `kubectl` with the right to create a namespace, a
  ClusterRole and a ClusterRoleBinding.
- A copy of this repository.
- The image `ghcr.io/mpaape/paapeos:<version>` must be pullable by your
  nodes. If your nodes cannot reach that registry, load the image archive of
  the release first: [Install without a registry](../how-to/install-offline.md).

## 1. Look at what you are about to apply

```sh
less deploy/kubernetes/paapeos.yaml
```

It creates:

- the `paapeos` namespace and a service account;
- a ClusterRole that can only `get` and `list` nodes, deployments,
  statefulsets, daemonsets, cronjobs, jobs, persistent volume claims,
  services, ingresses and Longhorn volumes. It never reads Secrets or
  ConfigMaps, and it cannot change anything. The comments say which screen
  needs each resource; a resource you remove from the role shows as failed
  (HTTP 403) on its screen and nothing else breaks;
- a PersistentVolumeClaim of 1 GiB for paapeOS's own state, from the
  cluster's default storage class;
- a Deployment of one replica, non-root, with a read-only root file system
  and every capability dropped;
- a Service on port 80.

## 2. Write the configuration

`deploy/kubernetes/config.toml` is the smallest configuration that reads the
cluster. Inside a cluster the `kubernetes` adapter needs no address and no
token: it uses the pod's service account.

```toml
[server]
default_lang = "en"

[[services]]
id = "kubernetes"
adapter = "kubernetes"

[services.options]
discover_ingresses = true

[auth]
mode = "token"

[state]
path = "/var/lib/paapeos/state.redb"
```

Add any other service you run (Prometheus, Alertmanager, Gatus...) as more
`[[services]]` blocks; [config.example.toml](../../config.example.toml) has
one of each.

## 3. Apply

```sh
kubectl apply -k deploy/kubernetes
kubectl -n paapeos rollout status deployment/paapeos
```

The configuration becomes a ConfigMap whose name includes a hash of its
content, so changing `config.toml` and applying again replaces the pod.

## 4. Look at it

```sh
kubectl -n paapeos port-forward service/paapeos 8080:80
```

Open `http://localhost:8080`. The page **Initial setup** shows a two-digit
code and a line. Run it in another terminal and type the code:

```sh
kubectl exec -it -n paapeos deploy/paapeos -- paaped approve
```

The page then asks for your name, and you are its administrator
([more](../how-to/sign-in-for-the-first-time.md)).

Open `http://localhost:8080/infra`. You see the cluster's nodes with their
roles and version, and every deployment and stateful set with its ready and
desired replicas. **Apps** lists every Ingress host, already checked.

To reach it from other devices, add an Ingress for a host name of yours
(for example `paapeos.homelab.example`) pointing at the `paapeos` service.

## 5. Its own state

`[state] path` is on the volume the manifest mounts at `/var/lib/paapeos`: the
users, the signed-in devices, the audit log and the health history. In a
cluster with no default storage class, set `storageClassName` in the claim.

The state file has a single writer: redb locks it, and a ReadWriteOnce volume
attaches to one node. Keep `replicas: 1` and `strategy: Recreate`, as the
shipped manifest does, so an update stops the old pod before the new one
opens the file. A rolling update with a surge pod would wait for the lock
forever. The cost is a few seconds without the panel during an update.

Open **Services**: after a few minutes each service shows its latest health
samples as a small line.

## What you learned

- paapeOS reads the cluster with a role that cannot write or read secrets.
- The configuration is a ConfigMap, rolled on every change.
- Its own state is one file with one writer.

## Next steps

- [Let your other devices in](../how-to/sign-in-on-a-new-device.md).
- [Allow the restart action](../how-to/allow-restart.md) for the namespaces
  you choose.
- [Connect an agent over MCP](../how-to/connect-an-agent-mcp.md).
- [Update paapeOS](../how-to/update.md).
