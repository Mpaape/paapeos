//! The machine pool's routes: what operators and viewers call
//! (`/api/v1/pool/...` and `/api/v1/tasks/...`), and what a machine's
//! agent calls with its own credential. Bodies and answers are the
//! contract types of [`paapeos_core::api::pool`].
//!
//! A call the pool refuses comes back as [`ClientError::Refused`], whose
//! [`kind`](paapeos_core::api::pool::PoolRefusalKind) tells an agent what
//! to do: kill and forget an attempt that is no longer current, start a
//! new session after an older incarnation, wait while the pool is off.

use crate::{decode, Client, ClientError};
use paapeos_core::api::pool::{
    CreateEnrolment, DrainRequest, EnrolmentCreated, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, JoinResponse, LabelsRequest, LogsQuery, LogsRequest, LogsResponse, MachineList,
    MachineRemoved, MachineView, ReportRequest, ReportResponse, SessionRequest, SessionResponse,
    StartRequest, StartResponse, TaskChanged, TaskDetail, TaskList, TaskLogs, TaskSubmitted,
    WorkRequest, WorkResponse,
};
use paapeos_core::pool::{Digest, LogCursor, MachineId, TaskId, TaskRequest};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;

/// How much longer than the wait it asks for a long poll may take before
/// the client gives up: the server answers when the wait ends, and the
/// answer still has to arrive.
const POLL_SLACK: Duration = Duration::from_secs(15);

/// How long the last piece of a bundle may take to be answered: the server
/// first hashes the whole bundle.
const BUNDLE_CHECK_LIMIT: Duration = Duration::from_secs(600);

/// Which tasks to list (`GET /api/v1/tasks`): the contract's own type.
pub use paapeos_core::api::pool::TasksQuery as TaskQuery;

/// `path`, with `query` after a `?` when there is one.
fn with_query(path: &str, query: &str) -> String {
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    }
}

impl Client {
    /// Sends `body` as JSON with `method` and reads the answer into `T`.
    async fn call<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        timeout: Option<Duration>,
    ) -> Result<T, ClientError> {
        let body = body
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| ClientError::Config(format!("cannot encode the body: {error}")))?;
        let text = self.text_with(method, path, body.as_ref(), timeout).await?;
        decode(path, &text)
    }

    /// `POST` `body` to a path and read the answer into `T`.
    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ClientError> {
        self.call(Method::POST, path, Some(body), None).await
    }

    // ------------------------------------------------------------ operators

    /// `GET /api/v1/pool/machines`: every machine of the pool, with whether
    /// the server hears from it and what is free on it.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn pool_machines(&self) -> Result<MachineList, ClientError> {
        self.get("api/v1/pool/machines").await
    }

    /// `GET /api/v1/pool/machines/{id}`: one machine of the pool.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] for a machine the
    /// pool does not have.
    pub async fn pool_machine(&self, machine: MachineId) -> Result<MachineView, ClientError> {
        self.get(&format!("api/v1/pool/machines/{machine}")).await
    }

    /// `POST /api/v1/pool/enrolments` (operator): a single-use enrolment
    /// token, shown this once, for the agent of a machine that joins.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Forbidden`] for a viewer.
    pub async fn create_enrolment(
        &self,
        request: &CreateEnrolment,
    ) -> Result<EnrolmentCreated, ClientError> {
        self.post("api/v1/pool/enrolments", request).await
    }

    /// `POST /api/v1/pool/machines/{id}/drain` (operator): `true` drains
    /// the machine (it finishes what it runs and takes nothing new),
    /// `false` lets it take work again.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] for a machine the
    /// pool does not have.
    pub async fn drain_machine(
        &self,
        machine: MachineId,
        drain: bool,
    ) -> Result<MachineView, ClientError> {
        self.post(
            &format!("api/v1/pool/machines/{machine}/drain"),
            &DrainRequest { drain },
        )
        .await
    }

    /// `PUT /api/v1/pool/machines/{id}/labels` (operator): the operator's
    /// labels of a machine, replacing the ones it had. Labels under
    /// `self.` belong to the machine and are refused.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn set_machine_labels(
        &self,
        machine: MachineId,
        labels: BTreeMap<String, String>,
    ) -> Result<MachineView, ClientError> {
        self.call(
            Method::PUT,
            &format!("api/v1/pool/machines/{machine}/labels"),
            Some(&LabelsRequest { labels }),
            None,
        )
        .await
    }

    /// `DELETE /api/v1/pool/machines/{id}` (operator): removes a machine
    /// from the pool, which revokes its credential.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn remove_machine(&self, machine: MachineId) -> Result<MachineRemoved, ClientError> {
        self.call::<(), _>(
            Method::DELETE,
            &format!("api/v1/pool/machines/{machine}"),
            None,
            None,
        )
        .await
    }

    /// `POST /api/v1/tasks` (operator): submits a task. The same
    /// idempotency key returns the task the first submit created.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] for a request its
    /// profile does not allow, or that breaks a rule.
    pub async fn submit_task(&self, request: &TaskRequest) -> Result<TaskSubmitted, ClientError> {
        self.post("api/v1/tasks", request).await
    }

    /// `GET /api/v1/tasks`: tasks, newest first.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn tasks(&self, query: TaskQuery) -> Result<TaskList, ClientError> {
        self.get(&with_query("api/v1/tasks", &query.query_string()))
            .await
    }

    /// `GET /api/v1/tasks/{id}`: one task, its attempts, and why it went
    /// where it went (or waits).
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn task(&self, task: TaskId) -> Result<TaskDetail, ClientError> {
        self.get(&format!("api/v1/tasks/{task}")).await
    }

    /// `GET /api/v1/tasks/{id}/logs`: a task's output after `after` (from
    /// the start when not given), oldest first, redacted on a best-effort
    /// basis.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn task_logs(
        &self,
        task: TaskId,
        after: Option<LogCursor>,
    ) -> Result<TaskLogs, ClientError> {
        let query = LogsQuery::after(after).query_string();
        self.get(&with_query(&format!("api/v1/tasks/{task}/logs"), &query))
            .await
    }

    /// `POST /api/v1/tasks/{id}/cancel` (operator).
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] for a task that has
    /// ended.
    pub async fn cancel_task(&self, task: TaskId) -> Result<TaskChanged, ClientError> {
        self.post(
            &format!("api/v1/tasks/{task}/cancel"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/v1/tasks/{id}/retry` (operator): runs again a task that
    /// waits after an attempt whose outcome is not known, knowing it may
    /// run twice.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] unless the task waits
    /// for an operator.
    pub async fn retry_task(&self, task: TaskId) -> Result<TaskChanged, ClientError> {
        self.post(
            &format!("api/v1/tasks/{task}/retry"),
            &serde_json::json!({}),
        )
        .await
    }

    // ------------------------------------------------------------- machines

    /// `POST /api/v1/pool/join`: a machine joins with a single-use
    /// enrolment token, and gets its own credential, once. Needs no
    /// sign-in.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] with
    /// [`PoolRefusalKind::Enrolment`](paapeos_core::api::pool::PoolRefusalKind::Enrolment)
    /// for a token that is unknown, used or expired.
    pub async fn pool_join(&self, request: &JoinRequest) -> Result<JoinResponse, ClientError> {
        self.post("api/v1/pool/join", request).await
    }

    /// `POST /api/v1/pool/session` (machine): the agent started; a new
    /// incarnation, which every later call names.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Unauthorized`] for a credential
    /// the server no longer accepts.
    pub async fn pool_session(
        &self,
        request: &SessionRequest,
    ) -> Result<SessionResponse, ClientError> {
        self.post("api/v1/pool/session", request).await
    }

    /// `POST /api/v1/pool/heartbeat` (machine): load, and the attempts the
    /// agent holds; the answer renews leases and names what to fence or
    /// stop.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] with
    /// [`PoolRefusalKind::OldIncarnation`](paapeos_core::api::pool::PoolRefusalKind::OldIncarnation)
    /// from an older start of the agent.
    pub async fn pool_heartbeat(
        &self,
        request: &HeartbeatRequest,
    ) -> Result<HeartbeatResponse, ClientError> {
        self.post("api/v1/pool/heartbeat", request).await
    }

    /// `POST /api/v1/pool/work` (machine): a long poll for an attempt to
    /// run. This request may take `wait_seconds` plus a margin, whatever
    /// the client's own time limit.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn pool_work(&self, request: &WorkRequest) -> Result<WorkResponse, ClientError> {
        let timeout = Duration::from_secs(request.wait_seconds) + POLL_SLACK;
        self.call(
            Method::POST,
            "api/v1/pool/work",
            Some(request),
            Some(timeout),
        )
        .await
    }

    /// `POST /api/v1/pool/attempts/start` (machine): may the agent run the
    /// attempt now? It only runs it when the answer says so.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] with
    /// [`PoolRefusalKind::NotCurrent`](paapeos_core::api::pool::PoolRefusalKind::NotCurrent)
    /// for an attempt that is no longer current.
    pub async fn pool_start(&self, request: &StartRequest) -> Result<StartResponse, ClientError> {
        self.post("api/v1/pool/attempts/start", request).await
    }

    /// `POST /api/v1/pool/attempts/logs` (machine): output of an attempt,
    /// in numbered pieces; a resent piece is ignored.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn pool_logs(&self, request: &LogsRequest) -> Result<LogsResponse, ClientError> {
        self.post("api/v1/pool/attempts/logs", request).await
    }

    /// `POST /api/v1/pool/attempts/report` (machine): how an attempt ended.
    /// Accepted only from the task's current attempt.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn pool_report(
        &self,
        request: &ReportRequest,
    ) -> Result<ReportResponse, ClientError> {
        self.post("api/v1/pool/attempts/report", request).await
    }

    /// `PUT /api/v1/pool/attempts/artifacts` (machine): a piece of a file
    /// the current attempt left; the whole file's SHA-256 with the last.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] when refused.
    pub async fn pool_put_artifact(
        &self,
        piece: &paapeos_core::api::pool::ArtifactPiece,
        bytes: Vec<u8>,
    ) -> Result<paapeos_core::api::pool::ArtifactAnswer, ClientError> {
        let path = "api/v1/pool/attempts/artifacts";
        let response = self
            .http
            .put(self.url(path)?)
            .query(piece)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(bytes)
            .send()
            .await
            .map_err(|error| crate::describe(&error, path))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| crate::describe(&error, path))?;
        if !status.is_success() {
            return Err(ClientError::from_status(status.as_u16(), path, &text));
        }
        crate::decode(path, &text)
    }

    /// `PUT /api/v1/pool/bundles/{digest}` (operator): a piece of an input
    /// bundle, the last one marked so. The server answers that one after it
    /// hashed the whole bundle, so it may take longer than the others.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] when refused.
    pub async fn pool_put_bundle(
        &self,
        digest: &Digest,
        piece: &paapeos_core::api::pool::BundlePiece,
        bytes: Vec<u8>,
    ) -> Result<paapeos_core::api::pool::BundleAnswer, ClientError> {
        let path = format!("api/v1/pool/bundles/{digest}");
        let mut request = self
            .http
            .put(self.url(&path)?)
            .query(piece)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(bytes);
        if piece.last {
            request = request.timeout(BUNDLE_CHECK_LIMIT);
        }
        let response = request
            .send()
            .await
            .map_err(|error| crate::describe(&error, &path))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| crate::describe(&error, &path))?;
        if !status.is_success() {
            return Err(ClientError::from_status(status.as_u16(), &path, &text));
        }
        crate::decode(&path, &text)
    }

    /// `GET /api/v1/pool/bundles`: the input bundles the server keeps.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn pool_bundles(&self) -> Result<paapeos_core::api::pool::BundleList, ClientError> {
        self.get("api/v1/pool/bundles").await
    }

    /// `DELETE /api/v1/pool/bundles/{digest}` (operator).
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] while a task that is
    /// not over names the bundle.
    pub async fn pool_delete_bundle(
        &self,
        digest: &Digest,
    ) -> Result<paapeos_core::api::pool::BundleRemoved, ClientError> {
        let path = format!("api/v1/pool/bundles/{digest}");
        let text = self.text(Method::DELETE, &path, None).await?;
        decode(&path, &text)
    }

    /// `GET /api/v1/pool/attempts/bundles/{digest}` (machine): writes the
    /// bundle to `into` as it arrives, within `timeout`. The caller checks
    /// what was written against the digest: a download the server cut
    /// short does not match it.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Refused`] when no current
    /// attempt of the machine names the bundle;
    /// [`ClientError::Config`] when `into` cannot be written.
    pub async fn pool_get_bundle<W: std::io::Write>(
        &self,
        digest: &Digest,
        into: &mut W,
        timeout: Duration,
    ) -> Result<(), ClientError> {
        let path = format!("api/v1/pool/attempts/bundles/{digest}");
        let mut response = self
            .http
            .get(self.url(&path)?)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| crate::describe(&error, &path))?;
        let status = response.status();
        if !status.is_success() {
            let text = response
                .text()
                .await
                .map_err(|error| crate::describe(&error, &path))?;
            return Err(ClientError::from_status(status.as_u16(), &path, &text));
        }
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| crate::describe(&error, &path))?
        {
            into.write_all(&chunk)
                .map_err(|error| ClientError::Config(format!("the bundle: {error}")))?;
        }
        Ok(())
    }

    /// `GET /api/v1/tasks/{id}/artifacts`: the files a task's attempts left.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn task_artifacts(
        &self,
        task: TaskId,
    ) -> Result<paapeos_core::api::pool::ArtifactList, ClientError> {
        self.get(&format!("api/v1/tasks/{task}/artifacts")).await
    }

    /// `GET /api/v1/tasks/{id}/artifacts/{generation}/{name}`: one complete
    /// artifact's bytes.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn task_artifact(
        &self,
        task: TaskId,
        generation: u32,
        name: &str,
    ) -> Result<Vec<u8>, ClientError> {
        let name: Vec<String> = name.split('/').map(crate::apps::encode).collect();
        self.bytes(&format!(
            "api/v1/tasks/{task}/artifacts/{generation}/{}",
            name.join("/")
        ))
        .await
        .map(|(_, bytes)| bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_query_becomes_a_query_string() {
        let path = |query: TaskQuery| with_query("api/v1/tasks", &query.query_string());
        assert_eq!(path(TaskQuery::default()), "api/v1/tasks");
        let query = TaskQuery {
            active: true,
            before: Some(TaskId(9)),
            limit: Some(20),
        };
        assert_eq!(path(query), "api/v1/tasks?active=true&before=9&limit=20");
    }
}
