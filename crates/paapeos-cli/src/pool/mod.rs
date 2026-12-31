//! The machine pool and its tasks, from the command line (`paapeos pool`,
//! `paapeos tasks`) and in the terminal interface's Pool tab.
//!
//! The server decides everything: which machine a task goes to, whether a
//! caller may submit, cancel or drain, what is redacted. This module reads
//! what people type ([`parse`]), loads what the server answers
//! ([`load_pool`], [`load_task`]) and draws it ([`view`]).

pub(crate) mod commands;
mod pack;
pub mod parse;
pub mod view;

use paapeos_client::{Client, ClientError, TaskQuery};
use paapeos_core::api::pool::{MachineList, TaskDetail, TaskList, TaskLogChunk};
use paapeos_core::model::Module;
use paapeos_core::pool::{LogCursor, TaskId};
use paapeos_core::presentation::ui::Block;

/// The most chunks of output a read asks for.
pub const LOG_PAGE: usize = 500;

/// The machines and the newest tasks, as the Pool tab shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct PoolData {
    /// Every machine of the pool.
    pub machines: MachineList,
    /// The newest tasks.
    pub tasks: TaskList,
    /// When they were read, by this computer's clock, in seconds since
    /// 1970: "last seen 4s ago" is counted from here.
    pub now: u64,
    /// The blocks of the pool's screen, for its answer and its figure; none
    /// when it could not be read, which leaves the rest as it is.
    pub screen: Vec<Block>,
}

/// Loads the machines and the newest `limit` tasks at once.
///
/// # Errors
///
/// The first [`ClientError`] of the two requests.
pub async fn load_pool(client: &Client, limit: usize) -> Result<PoolData, ClientError> {
    let query = TaskQuery {
        limit: Some(limit),
        ..TaskQuery::default()
    };
    let (machines, tasks, screen) = tokio::join!(
        client.pool_machines(),
        client.tasks(query),
        client.screen(Module::Pool)
    );
    Ok(PoolData {
        screen: screen.map(|screen| screen.blocks).unwrap_or_default(),
        machines: machines?,
        tasks: tasks?,
        now: paapeos_core::model::time::now_unix(),
    })
}

/// One task as its view shows it: the task, its attempts and why, the
/// names of the machines involved, and the end of its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskData {
    /// The task, its attempts and the scheduler's verdicts.
    pub detail: TaskDetail,
    /// The names of the machines, from the list and the verdicts.
    pub names: view::Names,
    /// Its output, oldest first; only the last chunks when there are many.
    pub output: Vec<TaskLogChunk>,
}

/// Loads a task, the machines' names (best effort: a failed list leaves
/// ids) and, when `output` is not zero, its last `output` chunks of output.
///
/// # Errors
///
/// A [`ClientError`] of the task or of its output.
pub async fn load_task(
    client: &Client,
    id: TaskId,
    output: usize,
) -> Result<TaskData, ClientError> {
    let (detail, machines) = tokio::join!(client.task(id), client.pool_machines());
    let detail = detail?;
    let mut names = machines.map(|list| view::names(&list)).unwrap_or_default();
    for verdict in &detail.why {
        names
            .entry(verdict.machine)
            .or_insert_with(|| verdict.name.clone());
    }
    let mut chunks = Vec::new();
    if output > 0 {
        // A task keeps a bounded amount of output (`[pool] task_log_bytes`),
        // so reading all of it to keep its end is cheap.
        (chunks, _) = read_output(client, id, None).await?;
        chunks.drain(..chunks.len().saturating_sub(output));
    }
    Ok(TaskData {
        detail,
        names,
        output: chunks,
    })
}

/// Reads every chunk of output after `cursor`, page by page, and where the
/// next read starts.
///
/// # Errors
///
/// Any [`ClientError`].
pub async fn read_output(
    client: &Client,
    id: TaskId,
    mut cursor: Option<LogCursor>,
) -> Result<(Vec<TaskLogChunk>, Option<LogCursor>), ClientError> {
    let mut chunks = Vec::new();
    loop {
        let page = client.task_logs(id, cursor).await?;
        let full = page.chunks.len() >= LOG_PAGE;
        let moved = page.next != cursor;
        chunks.extend(page.chunks);
        cursor = page.next.or(cursor);
        if !full || !moved {
            return Ok((chunks, cursor));
        }
    }
}
