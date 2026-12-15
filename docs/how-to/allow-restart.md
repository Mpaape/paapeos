# How to allow the restart action

paapeOS has one action: a rolling restart of a Deployment, StatefulSet or
DaemonSet, the way `kubectl rollout restart` does it. It is off until you
allow it, in three places that must all agree.

1. **Name the namespaces** whose workloads may be restarted:

   ```toml
   [actions]
   restart_namespaces = ["apps", "media"]
   ```

   Empty, the default, switches restarting off.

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
  workloads of the allowed namespaces. It asks for confirmation first.
- **Command line:** `paapeos restart apps/deployment/wiki` (asks first;
  `--yes` skips the question).
- **API:** `POST /api/v1/actions/restart` with
  `{"namespace":"apps","kind":"Deployment","name":"wiki"}`.
- **MCP:** the `restart_workload` tool, with an operator's bearer token.

## Reading the audit log

```sh
paapeos audit
curl -s -H "Authorization: Bearer $TOKEN" https://paapeos.homelab.example/api/v1/audit
```

Each attempt appears twice, `requested` then its result (`succeeded`,
`failed`); a refusal appears once, with the reason. Status codes and the
answer are in [the API reference](../reference/api.md#actions).
