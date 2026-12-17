//! What the runner writes to the cluster: the `Job` of an attempt, the
//! `Secret` that carries its sensitive values, and the labels that tie
//! both, and their pods, to the attempt.

use super::JobRunnerSettings;
use paapeos_core::pool::{AttemptKey, AttemptRef, EnvVar, MachineId, Task, TaskId, TaskSpec};
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// The label every object of the runner carries, with [`MANAGER`].
pub(crate) const MANAGED_BY: &str = "app.kubernetes.io/managed-by";
/// The value of [`MANAGED_BY`].
pub(crate) const MANAGER: &str = "paapeos";
const TASK: &str = "paapeos/task";
const GENERATION: &str = "paapeos/generation";
const MACHINE: &str = "paapeos/machine";
const INCARNATION: &str = "paapeos/incarnation";
/// The annotation with the task's own time limit, in seconds.
pub(crate) const TIMEOUT: &str = "paapeos/timeout-seconds";
/// The annotation with the names of the operator's secrets the attempt
/// reads, so that its output can be redacted.
pub(crate) const SECRETS: &str = "paapeos/secrets";
const TASK_NAME: &str = "paapeos/task-name";
/// The name of the task's container in the pod.
pub(crate) const CONTAINER: &str = "task";
/// Where the attempt's scratch space is mounted, and its working directory,
/// as with the agent's container runner.
const WORKDIR: &str = "/work";
/// How long a finished Job stays for the server to read its outcome. The
/// server deletes it as soon as it did; this is only the safety net.
const FINISHED_TTL_SECONDS: u64 = 86_400;
/// How long a stopped container has between its signal and being killed.
const GRACE_SECONDS: u64 = 10;
/// The variables the runner sets itself; a task's own value is dropped.
const OWN_VARIABLES: [&str; 3] = ["PAAPEOS_SCRATCH", "PAAPEOS_TASK", "PAAPEOS_ATTEMPT"];

/// The name of the attempt's `Job`, and of its `Secret`.
pub(crate) fn job_name(key: AttemptKey) -> String {
    format!("paapeos-{}-{}", key.task.0, key.generation)
}

/// The label selector of everything the runner made.
pub(crate) fn managed() -> String {
    format!("{MANAGED_BY}={MANAGER}")
}

/// The label selector of what the runner made for one attempt.
pub(crate) fn selector(key: AttemptKey) -> String {
    format!(
        "{},{TASK}={},{GENERATION}={}",
        managed(),
        key.task.0,
        key.generation
    )
}

fn labels(reference: &AttemptRef) -> Value {
    json!({
        "app.kubernetes.io/managed-by": MANAGER,
        "paapeos/task": reference.task.0.to_string(),
        "paapeos/generation": reference.generation.to_string(),
        "paapeos/machine": reference.machine.0.to_string(),
        "paapeos/incarnation": reference.incarnation.to_string(),
    })
}

/// The attempt an object of the runner belongs to, from its labels; `None`
/// for an object the runner did not make.
pub(crate) fn reference(object: &Value) -> Option<AttemptRef> {
    let labels = object.pointer("/metadata/labels")?;
    let label = |key: &str| labels.get(key).and_then(Value::as_str);
    if label(MANAGED_BY)? != MANAGER {
        return None;
    }
    Some(AttemptRef {
        task: TaskId(label(TASK)?.parse().ok()?),
        generation: label(GENERATION)?.parse().ok()?,
        machine: MachineId(label(MACHINE)?.parse().ok()?),
        incarnation: label(INCARNATION)?.parse().ok()?,
    })
}

/// Whether `text` is a key a `Secret` may hold.
pub(crate) fn is_secret_key(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The resource name of a GPU the runner described as `<resource with ':'
/// for '/'>-<index>` (`nvidia.com:gpu-0` is a `nvidia.com/gpu`).
pub(crate) fn gpu_resource(id: &str) -> Option<String> {
    let (resource, index) = id.rsplit_once('-')?;
    index.parse::<u32>().ok()?;
    let (domain, name) = resource.split_once(':')?;
    Some(format!("{domain}/{name}"))
}

/// The objects of one attempt, ready to send.
#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    /// The Job's name.
    pub name: String,
    /// The Job, suspended.
    pub job: Value,
    /// The sensitive values, by variable name, for the attempt's Secret.
    pub sensitive: BTreeMap<String, String>,
    /// The keys of the operator's Secret the attempt reads.
    pub secret_keys: Vec<String>,
}

impl Prepared {
    /// The Secret with the sensitive values, owned by the Job with `uid` so
    /// it goes with it; `None` when there are none.
    pub fn secret(&self, namespace: &str, reference: &AttemptRef, uid: &str) -> Option<Value> {
        if self.sensitive.is_empty() {
            return None;
        }
        Some(json!({
            "apiVersion": "v1",
            "kind": "Secret",
            "metadata": {
                "name": self.name,
                "namespace": namespace,
                "labels": labels(reference),
                "ownerReferences": [{
                    "apiVersion": "batch/v1",
                    "kind": "Job",
                    "name": self.name,
                    "uid": uid,
                }],
            },
            "type": "Opaque",
            "stringData": self.sensitive,
        }))
    }
}

/// The resources of the attempt, both requested and as limits, so that
/// the node admits it for what the scheduler reserved and holds it to that.
fn resources(task: &Task, gpus: &[String]) -> ProviderResult<Value> {
    let needs = &task.requirements;
    let mut amounts = Map::new();
    amounts.insert("cpu".into(), json!(format!("{}m", needs.cpu_millis)));
    amounts.insert("memory".into(), json!(needs.memory_bytes.to_string()));
    if needs.disk_bytes > 0 {
        amounts.insert(
            "ephemeral-storage".into(),
            json!(needs.disk_bytes.to_string()),
        );
    }
    let mut devices: BTreeMap<String, u32> = BTreeMap::new();
    for id in gpus {
        let resource = gpu_resource(id).ok_or_else(|| {
            ProviderError::Invalid(format!(
                "kubernetes jobs: GPU \"{id}\" is not one the cluster runner described"
            ))
        })?;
        *devices.entry(resource).or_default() += 1;
    }
    for (resource, count) in devices {
        amounts.insert(resource, json!(count.to_string()));
    }
    let amounts = Value::Object(amounts);
    Ok(json!({ "requests": amounts.clone(), "limits": amounts }))
}

/// The tolerations of the settings, as the API writes them.
pub(crate) fn tolerations(settings: &JobRunnerSettings) -> Value {
    Value::Array(
        settings
            .tolerations
            .iter()
            .map(|toleration| {
                let mut object = Map::new();
                let mut put = |key: &str, value: Option<Value>| {
                    if let Some(value) = value {
                        object.insert(key.to_string(), value);
                    }
                };
                put("key", toleration.key.clone().map(Value::from));
                put("operator", toleration.operator.clone().map(Value::from));
                put("value", toleration.value.clone().map(Value::from));
                put("effect", toleration.effect.clone().map(Value::from));
                put(
                    "tolerationSeconds",
                    toleration.toleration_seconds.map(Value::from),
                );
                Value::Object(object)
            })
            .collect(),
    )
}

/// The `Job` of `attempt` of `task` on the node `node`, with the devices
/// `gpus`, and what goes with it.
///
/// The Job is created **suspended**: nothing runs until the runner
/// releases it, once its Secret is in place. It is pinned to `node` with a
/// required node affinity on the node's name, never a preference;
/// Kubernetes never retries it (`backoffLimit: 0`, `restartPolicy:
/// Never`); requests equal limits; its deadline starts at one lease and is
/// pushed on while the server lists it, never past the task's own time
/// limit.
///
/// # Errors
///
/// [`ProviderError::Unsupported`] for a task the cluster runner cannot
/// carry out (not a container, inputs to fetch, a secret without
/// `[pool.kubernetes] secret`), and [`ProviderError::Invalid`] for a
/// secret name a `Secret` cannot hold or a GPU it did not describe.
pub(crate) fn prepare(
    task: &Task,
    reference: &AttemptRef,
    node: &str,
    gpus: &[String],
    settings: &JobRunnerSettings,
    lease_seconds: u64,
) -> ProviderResult<Prepared> {
    let TaskSpec::Container(container) = &task.spec else {
        return Err(ProviderError::Unsupported(
            "kubernetes jobs: the cluster runner only runs containers".into(),
        ));
    };
    if !task.inputs.is_empty() {
        return Err(ProviderError::Unsupported(
            "kubernetes jobs: the cluster runner cannot fetch a task's inputs; \
             let a profile with inputs accept only the agent's runners"
                .into(),
        ));
    }
    if task.artifacts.is_some() {
        return Err(ProviderError::Unsupported(
            "kubernetes jobs: the cluster runner does not collect artifacts; \
             let a profile whose tasks keep artifacts accept only the agent's runners"
                .into(),
        ));
    }
    let name = job_name(reference.key());
    let mut env: Vec<Value> = Vec::new();
    let mut sensitive = BTreeMap::new();
    let mut secret_keys: Vec<String> = Vec::new();
    for var in &container.env {
        if OWN_VARIABLES.contains(&var.name.as_str()) {
            continue;
        }
        env.push(variable(
            var,
            &name,
            settings,
            &mut sensitive,
            &mut secret_keys,
        )?);
    }
    secret_keys.sort();
    secret_keys.dedup();
    env.push(json!({ "name": "PAAPEOS_SCRATCH", "value": WORKDIR }));
    env.push(json!({ "name": "PAAPEOS_TASK", "value": task.id.0.to_string() }));
    env.push(json!({ "name": "PAAPEOS_ATTEMPT", "value": reference.generation.to_string() }));

    let timeout = task.requirements.timeout_seconds.max(1);
    let mut annotations = Map::new();
    annotations.insert(TIMEOUT.into(), json!(timeout.to_string()));
    annotations.insert(TASK_NAME.into(), json!(task.name));
    if !secret_keys.is_empty() {
        annotations.insert(SECRETS.into(), json!(secret_keys.join(",")));
    }
    let labels = labels(reference);

    let mut main = json!({
        "name": CONTAINER,
        "image": container.image,
        "args": container.args,
        "workingDir": WORKDIR,
        "env": env,
        "resources": resources(task, gpus)?,
        "volumeMounts": [{ "name": "work", "mountPath": WORKDIR }],
    });
    if let Some(command) = &container.command {
        main["command"] = json!([command]);
    }
    let mut scratch = Map::new();
    if task.requirements.disk_bytes > 0 {
        scratch.insert(
            "sizeLimit".into(),
            json!(task.requirements.disk_bytes.to_string()),
        );
    }
    let job = json!({
        "apiVersion": "batch/v1",
        "kind": "Job",
        "metadata": {
            "name": name,
            "namespace": settings.namespace,
            "labels": labels,
            "annotations": annotations,
        },
        "spec": {
            "suspend": true,
            "backoffLimit": 0,
            "activeDeadlineSeconds": timeout.min(lease_seconds.max(1)),
            "ttlSecondsAfterFinished": FINISHED_TTL_SECONDS,
            "template": {
                "metadata": { "labels": labels, "annotations": annotations },
                "spec": {
                    "restartPolicy": "Never",
                    "terminationGracePeriodSeconds": GRACE_SECONDS,
                    "automountServiceAccountToken": false,
                    "enableServiceLinks": false,
                    "affinity": { "nodeAffinity": {
                        "requiredDuringSchedulingIgnoredDuringExecution": {
                            "nodeSelectorTerms": [{ "matchFields": [{
                                "key": "metadata.name",
                                "operator": "In",
                                "values": [node],
                            }] }]
                        }
                    } },
                    "tolerations": tolerations(settings),
                    "containers": [main],
                    "volumes": [{ "name": "work", "emptyDir": scratch }],
                },
            },
        },
    });
    Ok(Prepared {
        name,
        job,
        sensitive,
        secret_keys,
    })
}

/// One variable of the container: a plain value inline; a sensitive value
/// from the attempt's own Secret, so it is not in the Job for whoever reads
/// Jobs; a secret by reference from the operator's Secret, resolved by the
/// node.
fn variable(
    var: &EnvVar,
    job: &str,
    settings: &JobRunnerSettings,
    sensitive: &mut BTreeMap<String, String>,
    secret_keys: &mut Vec<String>,
) -> ProviderResult<Value> {
    let from = |secret: &str, key: &str| json!({ "name": var.name, "valueFrom": { "secretKeyRef": { "name": secret, "key": key } } });
    match (&var.value, &var.secret) {
        (Some(value), _) if !var.sensitive => Ok(json!({ "name": var.name, "value": value })),
        (Some(value), _) => {
            sensitive.insert(var.name.clone(), value.clone());
            Ok(from(job, &var.name))
        }
        (None, Some(secret)) => {
            let Some(operator_secret) = &settings.secret else {
                return Err(ProviderError::Unsupported(format!(
                    "kubernetes jobs: variable {} reads a secret, and [pool.kubernetes] names no secret to read it from",
                    var.name
                )));
            };
            if !is_secret_key(secret) {
                return Err(ProviderError::Invalid(format!(
                    "kubernetes jobs: \"{secret}\" cannot be a key of a Kubernetes Secret"
                )));
            }
            secret_keys.push(secret.clone());
            Ok(from(operator_secret, secret))
        }
        (None, None) => Err(ProviderError::Invalid(format!(
            "kubernetes jobs: variable {} has neither a value nor a secret",
            var.name
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kubernetes_jobs::Toleration;
    use paapeos_core::pool::{
        ContainerSpec, Input, ProcessSpec, Requirements, TaskRequest, TaskSpec,
    };

    pub(crate) fn task(spec: TaskSpec) -> Task {
        let request = TaskRequest::new("render", "batch", "default", spec);
        let requirements = Requirements {
            cpu_millis: 1500,
            memory_bytes: 1 << 30,
            disk_bytes: 2 << 30,
            timeout_seconds: 600,
            ..Requirements::default()
        };
        Task::new(TaskId(12), request, requirements, "operator", 1_000)
    }

    fn attempt() -> AttemptRef {
        AttemptRef {
            task: TaskId(12),
            generation: 2,
            machine: MachineId(7),
            incarnation: 0,
        }
    }

    fn settings() -> JobRunnerSettings {
        JobRunnerSettings {
            enabled: true,
            secret: Some("task-secrets".into()),
            tolerations: vec![Toleration {
                key: Some("dedicated".into()),
                operator: Some("Equal".into()),
                value: Some("batch".into()),
                effect: Some("NoSchedule".into()),
                toleration_seconds: None,
            }],
            ..JobRunnerSettings::default()
        }
    }

    fn container() -> ContainerSpec {
        ContainerSpec {
            image: "registry.example.org/render:1".into(),
            command: Some("render".into()),
            args: vec!["--fast".into()],
            env: vec![
                EnvVar::plain("MODE", "draft"),
                EnvVar::sensitive("TOKEN", "hunter22"),
                EnvVar::secret("REGISTRY", "registry-password"),
                EnvVar::plain("PAAPEOS_TASK", "spoofed"),
            ],
        }
    }

    #[test]
    fn the_job_is_pinned_suspended_never_retried_and_sized_to_the_reservation() {
        let task = task(TaskSpec::Container(container()));
        let gpus = vec!["nvidia.com:gpu-0".to_string(), "nvidia.com:gpu-1".into()];
        let prepared = prepare(&task, &attempt(), "node-a", &gpus, &settings(), 45).unwrap();
        let job = &prepared.job;
        assert_eq!(prepared.name, "paapeos-12-2");
        assert_eq!(job["spec"]["suspend"], true);
        assert_eq!(job["spec"]["backoffLimit"], 0);
        assert_eq!(job["spec"]["activeDeadlineSeconds"], 45, "one lease");
        let pod = &job["spec"]["template"]["spec"];
        assert_eq!(pod["restartPolicy"], "Never");
        let required = &pod["affinity"]["nodeAffinity"]
            ["requiredDuringSchedulingIgnoredDuringExecution"]["nodeSelectorTerms"][0]
            ["matchFields"][0];
        assert_eq!(required["key"], "metadata.name");
        assert_eq!(required["operator"], "In");
        assert_eq!(required["values"], json!(["node-a"]));
        assert!(
            pod["affinity"]["nodeAffinity"]
                .get("preferredDuringSchedulingIgnoredDuringExecution")
                .is_none(),
            "never a preference"
        );
        assert_eq!(pod["tolerations"][0]["key"], "dedicated");
        assert_eq!(pod["tolerations"][0]["effect"], "NoSchedule");
        let main = &pod["containers"][0];
        assert_eq!(main["command"], json!(["render"]));
        assert_eq!(main["args"], json!(["--fast"]));
        let resources = &main["resources"];
        assert_eq!(resources["requests"], resources["limits"]);
        assert_eq!(resources["requests"]["cpu"], "1500m");
        assert_eq!(resources["requests"]["memory"], (1u64 << 30).to_string());
        assert_eq!(
            resources["requests"]["ephemeral-storage"],
            (2u64 << 30).to_string()
        );
        assert_eq!(resources["requests"]["nvidia.com/gpu"], "2");
        assert_eq!(
            pod["volumes"][0]["emptyDir"]["sizeLimit"],
            (2u64 << 30).to_string()
        );
        let labels = &job["metadata"]["labels"];
        assert_eq!(labels, &pod_labels(job));
        assert_eq!(reference(job), Some(attempt()));
    }

    fn pod_labels(job: &Value) -> Value {
        job["spec"]["template"]["metadata"]["labels"].clone()
    }

    #[test]
    fn sensitive_values_and_secrets_are_never_in_the_job() {
        let task = task(TaskSpec::Container(container()));
        let prepared = prepare(&task, &attempt(), "node-a", &[], &settings(), 45).unwrap();
        let text = prepared.job.to_string();
        assert!(!text.contains("hunter22"));
        let env = prepared.job["spec"]["template"]["spec"]["containers"][0]["env"]
            .as_array()
            .unwrap()
            .clone();
        let find = |name: &str| env.iter().find(|var| var["name"] == name).cloned();
        assert_eq!(find("MODE").unwrap()["value"], "draft");
        assert_eq!(
            find("TOKEN").unwrap()["valueFrom"]["secretKeyRef"],
            json!({ "name": "paapeos-12-2", "key": "TOKEN" })
        );
        assert_eq!(
            find("REGISTRY").unwrap()["valueFrom"]["secretKeyRef"],
            json!({ "name": "task-secrets", "key": "registry-password" })
        );
        assert_eq!(find("PAAPEOS_TASK").unwrap()["value"], "12", "ours wins");
        assert_eq!(
            env.iter()
                .filter(|var| var["name"] == "PAAPEOS_TASK")
                .count(),
            1
        );
        assert_eq!(find("PAAPEOS_SCRATCH").unwrap()["value"], "/work");
        assert_eq!(
            prepared.job["metadata"]["annotations"][SECRETS],
            "registry-password"
        );
        let secret = prepared.secret("tasks", &attempt(), "uid-1").unwrap();
        assert_eq!(secret["stringData"]["TOKEN"], "hunter22");
        assert_eq!(secret["metadata"]["ownerReferences"][0]["uid"], "uid-1");
        assert_eq!(secret["metadata"]["ownerReferences"][0]["kind"], "Job");
    }

    #[test]
    fn what_the_cluster_runner_cannot_do_is_refused_before_anything_is_written() {
        let process = task(TaskSpec::Process(ProcessSpec::new("cargo")));
        assert!(matches!(
            prepare(&process, &attempt(), "node-a", &[], &settings(), 45),
            Err(ProviderError::Unsupported(_))
        ));
        let mut with_inputs = task(TaskSpec::Container(ContainerSpec::new("img")));
        with_inputs.inputs.push(Input::Git {
            url: "https://git.example.org/repo.git".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            path: Some("src".into()),
        });
        assert!(matches!(
            prepare(&with_inputs, &attempt(), "node-a", &[], &settings(), 45),
            Err(ProviderError::Unsupported(_))
        ));
        let mut keeping = task(TaskSpec::Container(ContainerSpec::new("img")));
        keeping.artifacts = Some("out".into());
        assert!(matches!(
            prepare(&keeping, &attempt(), "node-a", &[], &settings(), 45),
            Err(ProviderError::Unsupported(message)) if message.contains("artifacts")
        ));
        let unconfigured = JobRunnerSettings {
            secret: None,
            ..settings()
        };
        let secretive = task(TaskSpec::Container(container()));
        assert!(matches!(
            prepare(&secretive, &attempt(), "node-a", &[], &unconfigured, 45),
            Err(ProviderError::Unsupported(_))
        ));
        let plain = task(TaskSpec::Container(ContainerSpec::new("img")));
        assert!(matches!(
            prepare(
                &plain,
                &attempt(),
                "node-a",
                &["gpu0".into()],
                &settings(),
                45
            ),
            Err(ProviderError::Invalid(_))
        ));
    }

    #[test]
    fn the_deadline_never_starts_past_the_tasks_time_limit() {
        let mut short = task(TaskSpec::Container(ContainerSpec::new("img")));
        short.requirements.timeout_seconds = 20;
        let prepared = prepare(&short, &attempt(), "n", &[], &settings(), 45).unwrap();
        assert_eq!(prepared.job["spec"]["activeDeadlineSeconds"], 20);
        assert_eq!(prepared.job["metadata"]["annotations"][TIMEOUT], "20");
        assert!(prepared.secret("tasks", &attempt(), "uid").is_none());
    }

    #[test]
    fn labels_that_are_not_the_runners_name_no_attempt() {
        assert_eq!(reference(&json!({})), None);
        let other = json!({ "metadata": { "labels": {
            "app.kubernetes.io/managed-by": "helm", "paapeos/task": "1",
            "paapeos/generation": "1", "paapeos/machine": "1", "paapeos/incarnation": "0"
        } } });
        assert_eq!(reference(&other), None);
        assert_eq!(
            gpu_resource("nvidia.com:gpu-3").as_deref(),
            Some("nvidia.com/gpu")
        );
        assert_eq!(gpu_resource("gpu0"), None);
        assert!(is_secret_key("registry-password"));
        assert!(!is_secret_key("../etc"));
        assert_eq!(
            selector(AttemptKey {
                task: TaskId(3),
                generation: 1
            }),
            "app.kubernetes.io/managed-by=paapeos,paapeos/task=3,paapeos/generation=1"
        );
    }
}
