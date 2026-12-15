# How to use Kubernetes nodes as machines of the pool

The machine pool (ADR 9) runs tasks on machines whose agent joined it. A
Kubernetes cluster can lend its nodes too, without an agent on them: paaped
then runs container tasks itself, as Jobs. The scheduler of paapeOS still
picks the node; Kubernetes only runs what it is given, pinned to that node.
Off by default.

## Before you start

- The pool is on: `[pool] enabled = true`, which needs `[auth] mode =
  "token"`, and `[state] path` set so the pool survives a restart.
- paaped runs in the cluster, as in `deploy/kubernetes/paapeos.yaml` (or
  outside it with `url`, `token_file` and `ca_file`).
- A profile lets the images run (`images` in `[pool.profiles.<name>]`).

## 1. Grant the permissions

Read `deploy/kubernetes/pool-jobs.yaml` first: it lets paaped create and
delete Jobs and pods in the namespace `paapeos-tasks`, create Secrets there,
read one Secret there, and list the cluster's nodes and pods. It is not
applied with the rest of the deployment:

```sh
kubectl apply -f deploy/kubernetes/pool-jobs.yaml
```

## 2. Give tasks their secrets (optional)

A task can name a secret (`paapeos tasks run --secret API_TOKEN=registry`)
instead of carrying its value. On the cluster, the value comes from one
Secret of yours in `paapeos-tasks`, one key per secret name:

```sh
kubectl -n paapeos-tasks create secret generic paapeos-task-secrets \
  --from-literal=registry="$(cat /path/to/token)"
```

The node reads it when the pod starts; paaped reads it only to check that a
task's keys exist and to redact the values from the output. Without
`secret`, a task that names a secret is refused on the cluster (see
[what the cluster runner does not do](#what-the-cluster-runner-does-not-do)).

## 3. Turn the runner on

```toml
[pool.kubernetes]
enabled = true
namespace = "paapeos-tasks"
node_selector = "paapeos.example.org/pool=true"   # every node when not given
secret = "paapeos-task-secrets"
pending_seconds = 600

[[pool.kubernetes.tolerations]]
key = "example.org/gpu"
operator = "Exists"
effect = "NoSchedule"
```

Every key is in the [configuration reference](../reference/configuration.md).
`paaped --check` reads it, and refuses `enabled = true` without the pool.
Restart paaped. At the first pass the nodes join the pool:

```sh
paapeos pool machines
```

Each node is a machine of origin `cluster` with the `cluster` runner, its
architecture and system from the `kubernetes.io/arch` and `kubernetes.io/os`
labels, and what it offers: its allocatable resources, minus what the other
pods request or use. A cordoned node, or one with a taint that keeps pods
away and that `tolerations` does not tolerate, offers nothing. A node that
is not ready is left out.

A host that runs the agent and is a node too is **one** machine with both
runners: the node is matched by the physical identity the agent derives,
never by name alone. Its load then comes from its agent's heartbeats. A
node whose name an agent of another host already has is a machine of its
own, named `<node>-node`.

## 4. Run a task there

```sh
paapeos tasks run --profile web --image registry.example.org/team/tool:1 \
  --cpu 2 --memory 4G --runner cluster -f -- make test
```

`--runner cluster` keeps it on the cluster; without it the scheduler may
choose an agent's container runner too. To keep a profile's tasks on the
cluster, or off it, set the profile's `runners`.

Each attempt is one Job, `paapeos-<task>-<attempt>`, in `paapeos-tasks`:

- pinned to the node by a **required** node affinity on its name;
- with requests equal to limits, from what the task asked for, and a
  scratch directory at `/work` of the size it asked for;
- never retried by Kubernetes (`backoffLimit: 0`, `restartPolicy: Never`):
  the task's own `--retry` policy decides, in paapeos;
- with its sensitive variables in a Secret of its own, deleted with it.

## What happens when something goes wrong

- **paaped stops, or loses the cluster.** A Job's `activeDeadlineSeconds` is
  the attempt's lease, pushed one lease ahead only while paaped follows it.
  Unfollowed, the cluster stops it before paaped's own lease of it runs out,
  as an agent kills an attempt it can no longer renew. After a restart,
  paaped reconciles what the cluster runs before the scheduler places
  anything, and stops every Job it does not know.
- **A node stops being ready.** Its attempts' leases are no longer renewed:
  they become uncertain and their Jobs are deleted; then a `never` task
  waits for an operator (`paapeos tasks retry`) and an `idempotent` one runs
  again. A pod on a node cut off from the cluster keeps running until the
  node comes back, since Kubernetes cannot reach it either: that is why a
  `never` task is not run again on its own.
- **A Job cannot start** (an image that cannot be pulled, a node that does
  not admit it). After `pending_seconds` it is stopped and its attempt ends
  as fenced, then the retry policy decides. A pod the node refused at
  admission ends its attempt as refused, and the task goes back to the queue.
- **You cancel the task.** Its Job is deleted; the task is cancelled once the
  Job is gone.
- **A Job disappears** (deleted by hand). Its attempt ends as fenced: its
  outcome is not known, so a `never` task waits for an operator.

## What the cluster runner does not do

- **Inputs, and secrets without `secret`.** Such a task is refused when its
  Job would be created, before anything runs, and goes back to the queue.
  The scheduler does not know why, so it may place it on a node again,
  until its attempts run out: keep such tasks off the cluster with their
  profile's `runners` (or `--runner`).
- **Network limits.** The runner enforces processors, memory, scratch disk
  and time, not the network: a task with `--no-network --isolated` is never
  placed on a node.
- **GPU devices.** A node's GPUs are its extended resources
  (`gpu_resources`), counted; Kubernetes picks the device. The pool is
  offered only the devices that pods outside it do not request, so a
  reservation never waits for a GPU another workload holds.
