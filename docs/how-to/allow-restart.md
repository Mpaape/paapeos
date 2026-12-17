# How to allow the restart action

paapeOS has one action on workloads: a rolling restart, every instance
replaced one at a time (for Kubernetes, what `kubectl rollout restart`
does to a deployment, stateful set or daemon set). It is off until you
allow it, in places that must all agree. A source restarts only what its
adapter can: the Kubernetes adapter can, the Docker adapter is read-only.

1. **Name the scopes, per source,** whose workloads may be restarted: the
   key is the `id` of the `[[services]]` entry, the scopes its namespaces.

   ```toml
   [actions.allowed_scopes]
   cluster = ["apps", "media"]
   ```

   Empty, the default, switches restarting off. Before 0.10 this was
   `[actions] restart_namespaces = ["apps", "media"]`; that key is still
   read, for every source, and `paaped --check` prints a warning with the
   line to write instead.

2. **Grant `patch`** to paapeOS's service account in each of those
   namespaces. The shipped role only reads. One Role and one RoleBinding per
   namespace:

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

3. **Give operators a token** of role `operator`
   ([token sign-in](enable-token-login.md)). Even in open mode, an action
   needs an operator token.

4. **Keep the audit log.** Every attempt is recorded before anything
   changes, and an action that cannot be recorded is not carried out. Without
   `[state] path` the log is kept in memory and lost on restart; set a path
   to keep it ([persistent state](../tutorials/first-deploy-kubernetes.md#5-keep-the-audit-log-and-the-health-history)).

## Restarting

- **Web:** on **Infrastructure**, an operator sees a restart button on the
  workloads of the allowed scopes. It asks for confirmation first.
- **Command line:** `paapeos restart cluster/apps/service/wiki` (asks first;
  `--yes` skips the question).
- **API:** `POST /api/v1/actions/restart` with
  `{"source":"cluster","scope":"apps","kind":"service","name":"wiki"}`.
- **MCP:** the `restart_workload` tool, with an operator's bearer token.

## Reading the audit log

```sh
paapeos audit
curl -s -H "Authorization: Bearer $TOKEN" https://paapeos.homelab.example/api/v1/audit
```

Each attempt appears twice, `requested` then its result (`succeeded`,
`failed`); a refusal appears once, with the reason. Status codes and the
answer are in [the API reference](../reference/api.md#actions).
