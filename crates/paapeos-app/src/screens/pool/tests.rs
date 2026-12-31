//! Tests of the pool's screens: built from a real pool over an in-memory
//! store, and from hand-made data for the states a real pool rarely shows.

use super::*;
use paapeos_core::api::pool::{
    CreateEnrolment, HeartbeatRequest, JoinRequest, LogPiece, LogsRequest, ReportRequest,
    SessionRequest, StartRequest, WorkRequest,
};
use paapeos_core::model::{Principal, Role};
use paapeos_core::pool::{
    AttemptKey, EnvVar, LogChunk, Outcome, PoolSettings, ProcessSpec, Profile, Registration,
    RunnerKind, Sample, TaskRequest,
};
use paapeos_core::ports::ManualClock;
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::Target;
use paapeos_store::MemoryStore;
use std::sync::Arc;

/// When the tests start.
const T0: u64 = 1_000_000;
/// A sensitive value a task carries; no screen may show it.
const SECRET: &str = "s3cr3t-value-of-the-screen-test";

fn operator() -> Principal {
    Principal {
        name: "operator".into(),
        role: Role::Operator,
    }
}

fn viewer() -> Principal {
    Principal {
        name: "viewer".into(),
        role: Role::Viewer,
    }
}

fn with<R>(lang: Lang, caller: Option<&Principal>, run: impl FnOnce(&Texts) -> R) -> R {
    let i18n = I18n::load().unwrap();
    run(&Texts {
        i18n: &i18n,
        lang,
        site: "Home lab",
        adapters: &[],
        caller,
        asker: &paapeos_core::people::NOBODY,
    })
}

/// The pool on, with a `build` profile that may run `make`.
fn pool() -> Pool {
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let mut settings = PoolSettings {
        enabled: true,
        ..PoolSettings::default()
    };
    settings.profiles.insert(
        "build".into(),
        Profile {
            commands: vec!["make".into()],
            ..Profile::default()
        },
    );
    Pool::new(store.clone(), store, clock, settings)
}

fn request(name: &str) -> TaskRequest {
    let mut spec = ProcessSpec::new("make");
    spec.args = vec!["all".into()];
    spec.env = vec![
        EnvVar::plain("MODE", "release"),
        EnvVar::sensitive("API_TOKEN", SECRET),
    ];
    TaskRequest::new(name, "build", "build", TaskSpec::Process(spec))
}

/// A Linux amd64 machine with 4 processors and 8 GiB joins `pool`, starts
/// its agent and reports its load. Its id and incarnation.
async fn join(pool: &Pool, name: &str) -> (MachineId, u64) {
    let token = pool
        .create_enrolment(&operator(), CreateEnrolment::default())
        .await
        .unwrap()
        .token;
    let mut registration = Registration::new(
        name,
        &format!("identity-of-{name}-000000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    let joined = pool
        .join(JoinRequest {
            token,
            registration: registration.clone(),
            credential: None,
        })
        .await
        .unwrap();
    let session = pool
        .open_session(joined.machine, SessionRequest { registration })
        .await
        .unwrap();
    pool.heartbeat(
        joined.machine,
        HeartbeatRequest {
            incarnation: session.incarnation,
            sample: Sample {
                seq: 1,
                received_unix: 0,
                cpu_free_millis: 3000,
                memory_free_bytes: 6 << 30,
                disk_free_bytes: 100 << 30,
                usage: Vec::new(),
                interfaces: Vec::new(),
                power: None,
            },
            held: Vec::new(),
            packages: None,
            maintenance: None,
            network: None,
        },
    )
    .await
    .unwrap();
    (joined.machine, session.incarnation)
}

/// A pool with one machine, a task that ran and wrote output (with the
/// sensitive value in it), and a task no machine fits.
async fn busy_pool() -> (Pool, TaskId, TaskId) {
    let pool = pool();
    let (machine, incarnation) = join(&pool, "builder").await;
    let ran = pool
        .submit(&operator(), request("compile"))
        .await
        .unwrap()
        .task
        .id;
    let mut arm = request("arm-only");
    arm.requirements.arch = Some(Arch::Arm64);
    let waits = pool.submit(&operator(), arm).await.unwrap().task.id;
    pool.tick().await.unwrap();
    let work = pool
        .work(
            machine,
            WorkRequest {
                incarnation,
                wait_seconds: 0,
            },
        )
        .await
        .unwrap()
        .work
        .expect("the compile task is handed out");
    assert!(
        pool.start(
            machine,
            StartRequest {
                attempt: work.attempt
            }
        )
        .await
        .unwrap()
        .run
    );
    pool.append_logs(
        machine,
        LogsRequest {
            attempt: work.attempt,
            pieces: vec![
                LogPiece {
                    seq: 1,
                    stream: LogStream::Stdout,
                    text: format!("building\nusing {SECRET}\n"),
                },
                LogPiece {
                    seq: 2,
                    stream: LogStream::Stderr,
                    text: "a warning\n".into(),
                },
            ],
        },
    )
    .await
    .unwrap();
    pool.report(
        machine,
        ReportRequest {
            attempt: work.attempt,
            outcome: Outcome::Succeeded { exit_code: Some(0) },
        },
    )
    .await
    .unwrap();
    (pool, ran, waits)
}

fn json(screen: &Screen) -> String {
    let text = serde_json::to_string(screen).unwrap();
    let back: Screen = serde_json::from_str(&text).unwrap();
    assert_eq!(&back, screen, "the screen reads back as it was sent");
    text
}

fn table<'a>(screen: &'a Screen, title: &str) -> (&'a [Column], &'a [Vec<Cell>]) {
    screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table {
                title: found,
                columns,
                rows,
                ..
            } if found == title => Some((columns.as_slice(), rows.as_slice())),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a table titled {title}"))
}

fn commands(screen: &Screen) -> Vec<&Command> {
    screen
        .blocks
        .iter()
        .flat_map(|block| match block {
            Block::Table { rows, .. } => rows
                .iter()
                .flatten()
                .filter_map(|cell| match cell {
                    Cell::Command { command, .. } => Some(command),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            Block::Cards { cards, .. } => cards
                .iter()
                .filter_map(|card| Some(&card.command.as_ref()?.command))
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

fn targets(screen: &Screen) -> Vec<&Target> {
    screen
        .blocks
        .iter()
        .flat_map(|block| match block {
            Block::Cards { cards, .. } => cards
                .iter()
                .filter_map(|card| card.target.as_ref())
                .collect(),
            Block::Form {
                command: Command::Open { target },
                ..
            } => vec![&**target],
            _ => Vec::new(),
        })
        .collect()
}

/// The rows under `title`.
fn rows<'a>(screen: &'a Screen, title: &str) -> &'a [Card] {
    screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Cards {
                title: found,
                cards,
                ..
            } if found == title => Some(cards.as_slice()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("rows under {title}: {screen:?}"))
}

/// The answer: its number with its unit, its sentence, its detail.
fn answer(screen: &Screen) -> (String, &str, &str) {
    screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Hero {
                eyebrow,
                headline,
                facts,
                ..
            } => {
                let number = facts.first();
                let number = number.map(|one| format!("{} {}", one.value, one.label));
                Some((number.unwrap_or_default(), &**headline, &**eyebrow))
            }
            _ => None,
        })
        .expect("an answer")
}

// --------------------------------------------------------------- overview

#[test]
fn a_pool_that_is_off_says_how_to_turn_it_on_and_nothing_else() {
    let screen = with(Lang::En, Some(&operator()), |tx| {
        overview(tx, &PoolOverview::off(T0))
    });
    assert_eq!(screen.module, Module::Pool);
    assert_eq!(screen.title, "Tasks");
    // The place of the figure, hollow, the sentence, and what to write.
    let (number, sentence, _) = answer(&screen);
    assert_eq!(
        (number.as_str(), sentence),
        ("", "The pool of machines is off")
    );
    assert!(targets(&screen).is_empty() && commands(&screen).is_empty());
    assert_eq!(screen.blocks.len(), 3);
    let Block::Notice {
        tone: Tone::NotConfigured,
        code: Some(code),
        ..
    } = &screen.blocks[2]
    else {
        panic!("a not-configured notice");
    };
    assert!(code.contains("[pool]\nenabled = true"));
    assert!(code.contains("mode = \"token\""));
    assert!(json(&screen).contains("\"type\":\"notice\""));
}

#[tokio::test]
async fn the_pools_page_shows_its_machines_and_tasks_as_they_are() {
    let (pool, ran, waits) = busy_pool().await;
    let data = PoolOverview::load(Some(&pool), T0 + 5).await;
    let screen = with(Lang::En, Some(&operator()), |tx| overview(tx, &data));
    let text = json(&screen);
    assert!(!text.contains(SECRET));

    // What can still be given out, and what waits.
    let (number, sentence, detail) = answer(&screen);
    assert!(number.ends_with(" of 4"), "{number}");
    assert_eq!(sentence, "processors free");
    assert_eq!(detail, "0 running, 1 waiting.");
    let Block::Figure {
        figure:
            Figure::Queue {
                capacity,
                waiting,
                providers,
                done,
                failed,
                ..
            },
        ..
    } = &screen.blocks[0]
    else {
        panic!("the figure first");
    };
    assert_eq!((*waiting, *done, *failed), (1, 1, 0));
    assert_eq!(providers[0].name, "builder");
    assert!(providers[0].accepting && providers[0].free <= Some(*capacity));

    // An operator gets the forms, and a command per machine.
    assert_eq!(
        targets(&screen)[..2],
        [&Target::TaskForm, &Target::EnrolmentForm]
    );
    let machine = &rows(&screen, "1 machine")[0];
    assert_eq!(machine.title, "builder");
    assert_eq!(machine.subtitle.as_deref(), Some("amd64 · linux"));
    assert!(machine.status.is_none() && machine.value.is_some());
    assert_eq!(machine.lines[0], "Online · 5s ago");
    assert!(matches!(
        commands(&screen)[..],
        [Command::DrainMachine { drain: true, .. }]
    ));

    // The agent version `[pool.upgrade]` wants is part of the state.
    let Section::Ready(machines) = &data.machines else {
        panic!("the machines were read");
    };
    let mut view = machines.machines[0].clone();
    view.wanted_agent_version = Some("1.2.4".into());
    assert_eq!(
        with(Lang::En, None, |tx| machine_status(tx, &view)),
        Cell::Status {
            health: Health::Up,
            label: "Online · agent 1.2.4 wanted".into()
        }
    );

    // What waits says for what, and opens its own page; so does what ended.
    let task = &rows(&screen, "1 task")[0];
    assert_eq!(task.title, "arm-only");
    assert_eq!(task.target, Some(Target::Task { task: waits }));
    assert_eq!(
        task.subtitle.as_deref(),
        Some("Queued · builder is amd64, needs arm64")
    );
    let task = &rows(&screen, "1 ended")[0];
    assert_eq!(task.title, "compile");
    assert_eq!(task.target, Some(Target::Task { task: ran }));
    assert!(task
        .subtitle
        .as_deref()
        .unwrap()
        .starts_with("Succeeded · "));
    assert_eq!(task.value.as_deref(), Some("builder"));

    // A viewer reads the same, without a way to change anything.
    let screen = with(Lang::Pt, Some(&viewer()), |tx| overview(tx, &data));
    let to_change = |target: &&&Target| !matches!(target, Target::Task { .. });
    assert_eq!(targets(&screen).iter().filter(to_change).count(), 0);
    assert!(commands(&screen).is_empty());
    assert_eq!(rows(&screen, "1 máquina").len(), 1);

    // A machine that is drained offers nothing new, and says so.
    let mut drained = data.clone();
    let Section::Ready(machines) = &mut drained.machines else {
        panic!("the machines were read");
    };
    machines.machines[0].machine.drain = true;
    let screen = with(Lang::En, Some(&operator()), |tx| overview(tx, &drained));
    let (number, sentence, _) = answer(&screen);
    assert_eq!(
        (number.as_str(), sentence),
        ("0 of 0", "No machine takes work")
    );
    let row = &rows(&screen, "1 machine")[0];
    assert!(row.value.is_none());
    assert_eq!(row.command.as_ref().unwrap().label, "Take work again");
}

#[tokio::test]
async fn an_empty_pool_says_so_and_how_to_fill_it() {
    let pool = pool();
    let data = PoolOverview::load(Some(&pool), T0).await;
    let screen = with(Lang::En, Some(&operator()), |tx| overview(tx, &data));
    let (number, sentence, detail) = answer(&screen);
    assert_eq!(number, "", "no number for capacity nobody offers");
    assert_eq!(sentence, "No machine has joined the pool yet.");
    assert!(detail.contains("paapeos-agent"), "{detail}");
    assert!(matches!(
        &screen.blocks[0],
        Block::Figure { figure, .. } if figure.is_bare()
    ));
    // The one thing to do about it, for who may.
    assert_eq!(targets(&screen), [&Target::EnrolmentForm]);
    assert!(screen.blocks.iter().any(|block| matches!(
        block,
        Block::Notice { tone: Tone::Empty, text, .. }
            if text == "No task has been submitted yet."
    )));
    let screen = with(Lang::En, Some(&viewer()), |tx| overview(tx, &data));
    assert!(targets(&screen).is_empty());
}

#[test]
fn a_part_that_cannot_be_read_is_shown_failed_with_its_error() {
    let data = PoolOverview {
        machines: Section::Failed(Failure::new(FailureKind::Unreachable, "store closed")),
        active: Section::Failed(Failure::new(FailureKind::Unreachable, "store closed")),
        recent: Section::Ready(Vec::new()),
        now: T0,
    };
    let screen = with(Lang::Es, Some(&viewer()), |tx| overview(tx, &data));
    assert!(screen.blocks.iter().any(|block| matches!(
        block,
        Block::Notice { tone: Tone::Failed, code: Some(code), .. } if code == "store closed"
    )));
    // Said once, in the reader's words, with the way to ask again.
    assert_eq!(answer(&screen).1, "El grupo de máquinas no responde");
    assert_eq!(json(&screen).matches("store closed").count(), 1);
    assert_eq!(targets(&screen).len(), 2);
    json(&screen);
}

// ------------------------------------------------------------------- task

#[tokio::test]
async fn a_tasks_page_shows_its_attempts_and_its_output_without_secrets() {
    let (pool, ran, _) = busy_pool().await;
    let page = TaskPage::load(&pool, ran, T0 + 60).await.unwrap();
    let screen = with(Lang::En, Some(&operator()), |tx| task(tx, &page));
    let text = json(&screen);
    assert!(!text.contains(SECRET), "{text}");
    assert_eq!(screen.title, format!("Task #{ran} compile"));

    let Block::Cards { cards, .. } = &screen.blocks[0] else {
        panic!("the task's card first");
    };
    let card = &cards[0];
    assert_eq!(card.status.as_ref().unwrap().label, "Succeeded");
    assert!(card.lines.contains(&"Runs: make all".to_string()));
    assert!(card
        .lines
        .iter()
        .any(|line| line.contains("MODE, API_TOKEN") && line.contains("not shown")));

    // A final task offers no command.
    assert!(commands(&screen).is_empty());
    let (_, rows) = table(&screen, "Attempts");
    assert_eq!(rows[0][1], Cell::text("builder"));
    assert_eq!(rows[0][6], Cell::code("0"));
    assert!(
        matches!(&rows[0][3], Cell::Text { text } if text.contains("free") && text.contains("locality"))
    );

    let logs: Vec<&Block> = screen
        .blocks
        .iter()
        .filter(|block| matches!(block, Block::Log { .. }))
        .collect();
    let [Block::Log { title, note, lines }] = logs[..] else {
        panic!("one log, for the one attempt");
    };
    assert_eq!(title, "Output of attempt 1");
    assert!(note.as_deref().unwrap().contains("best-effort"));
    assert_eq!(
        lines[0],
        LogLine {
            stream: Stream::Output,
            text: "building".into()
        }
    );
    assert!(lines[1].text.starts_with("using ") && !lines[1].text.contains(SECRET));
    assert_eq!(
        lines[2],
        LogLine {
            stream: Stream::Error,
            text: "a warning".into()
        }
    );
}

#[tokio::test]
async fn a_waiting_task_says_why_for_every_machine_and_can_be_cancelled() {
    let (pool, _, waits) = busy_pool().await;
    let page = TaskPage::load(&pool, waits, T0).await.unwrap();
    let screen = with(Lang::En, Some(&operator()), |tx| task(tx, &page));
    json(&screen);
    let (_, rows) = table(&screen, "Scheduler's evaluation of each machine");
    assert_eq!(rows[0][0], Cell::text("builder"));
    assert_eq!(
        rows[0][2],
        Cell::Tags {
            tags: vec!["is amd64, needs arm64".into()]
        }
    );
    assert!(matches!(
        commands(&screen)[..],
        [Command::CancelTask { task }] if *task == waits
    ));
    assert!(screen.blocks.iter().any(|block| matches!(
        block,
        Block::Notice { text, .. } if text == "No attempt yet: the task waits in the queue."
    )));
    assert!(screen.blocks.iter().any(|block| matches!(
        block,
        Block::Notice { text, .. } if text == "The task has written nothing yet."
    )));

    // A viewer reads it without the command.
    let screen = with(Lang::En, Some(&viewer()), |tx| task(tx, &page));
    assert!(commands(&screen).is_empty());
}

#[tokio::test]
async fn a_task_that_does_not_exist_is_said_not_to() {
    let pool = pool();
    let error = TaskPage::load(&pool, TaskId(404), T0).await.unwrap_err();
    let screen = with(Lang::En, None, |tx| task_failed(tx, TaskId(404), &error));
    assert!(matches!(
        &screen.blocks[..],
        [Block::Notice { tone: Tone::Empty, title, .. }] if title == "Task #404"
    ));
    let error = PoolError::Unavailable("disk full".into());
    let screen = with(Lang::En, None, |tx| task_failed(tx, TaskId(1), &error));
    assert!(matches!(
        &screen.blocks[..],
        [Block::Notice { tone: Tone::Failed, code: Some(code), .. }] if code == "disk full"
    ));
}

fn chunk(generation: u32, seq: u64, stream: LogStream, text: &str) -> TaskLogChunk {
    TaskLogChunk {
        attempt: AttemptKey {
            task: TaskId(1),
            generation,
        },
        chunk: LogChunk {
            seq,
            stream,
            received_unix: T0,
            text: text.into(),
        },
    }
}

#[test]
fn output_is_split_in_lines_across_chunks_of_one_stream() {
    let chunks = [
        chunk(1, 1, LogStream::Stdout, "one\ntw"),
        chunk(1, 2, LogStream::Stdout, "o\r\n"),
        chunk(1, 3, LogStream::Stderr, "oops\n"),
        chunk(1, 4, LogStream::Agent, "killed"),
    ];
    let lines = log_lines(&chunks.iter().collect::<Vec<_>>());
    let line = |stream, text: &str| LogLine {
        stream,
        text: text.into(),
    };
    assert_eq!(
        lines,
        [
            line(Stream::Output, "one"),
            line(Stream::Output, "two"),
            line(Stream::Error, "oops"),
            line(Stream::System, "killed"),
        ]
    );
}

fn page_with(logs: Vec<TaskLogChunk>, truncated: bool) -> TaskPage {
    let mut request = request("long");
    request.spec = TaskSpec::Process(ProcessSpec::new("make"));
    let task = Task::new(TaskId(1), request.clone(), request.requirements, "op", T0);
    TaskPage {
        detail: TaskDetail {
            task,
            attempts: Vec::new(),
            why: Vec::new(),
        },
        logs: Section::Ready(logs),
        files: Section::Ready(Vec::new()),
        truncated,
        machines: BTreeMap::new(),
        now: T0,
    }
}

#[test]
fn the_files_a_task_kept_are_listed_and_download_once_whole() {
    let mut page = page_with(Vec::new(), false);
    let none = with(Lang::En, None, |tx| task(tx, &page));
    assert!(!none
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Table { title, .. } if title == "Files it kept")));
    let file = |name: &str, sha256: Option<&str>| paapeos_core::pool::ArtifactInfo {
        generation: 2,
        name: name.into(),
        bytes: 1_500_000,
        sha256: sha256.map(str::to_string),
    };
    page.files = Section::Ready(vec![
        file("out/film #1.mp4", Some("ab")),
        file("partial.log", None),
    ]);
    let screen = with(Lang::En, None, |tx| task(tx, &page));
    let rows = screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table { title, rows, .. } if title == "Files it kept" => Some(rows),
            _ => None,
        })
        .expect("the files");
    assert_eq!(
        rows[0][0],
        Cell::Link {
            text: "out/film #1.mp4".into(),
            url: "/api/v1/tasks/1/artifacts/2/out/film%20%231.mp4".into(),
        }
    );
    assert_eq!(rows[1][0], Cell::text("partial.log"));
}

#[test]
fn only_the_last_lines_of_an_attempt_are_shown_newest_attempt_first() {
    let long: String = (0..LOG_LINES + 10).map(|n| format!("line {n}\n")).collect();
    let page = page_with(
        vec![
            chunk(1, 1, LogStream::Stdout, "first try\n"),
            chunk(2, 1, LogStream::Stdout, &long),
        ],
        false,
    );
    let blocks = with(Lang::En, None, |tx| output_blocks(tx, &page));
    let [Block::Log { title, note, lines }, Block::Log { title: older, .. }] = &blocks[..] else {
        panic!("two logs: {blocks:?}");
    };
    assert_eq!(title, "Output of attempt 2");
    assert_eq!(older, "Output of attempt 1");
    assert_eq!(lines.len(), LOG_LINES);
    assert_eq!(lines[0].text, "line 10");
    assert!(note
        .as_deref()
        .unwrap()
        .contains(&format!("last {LOG_LINES} lines")));

    let page = page_with(vec![chunk(1, 1, LogStream::Stdout, "x\n")], true);
    let blocks = with(Lang::En, None, |tx| output_blocks(tx, &page));
    assert!(matches!(
        &blocks[..],
        [Block::Log { note: Some(note), .. }] if note.contains("more output")
    ));
}

// ------------------------------------------------------------------ forms

fn form(screen: &Screen) -> (&[Field], Option<&String>, &Command) {
    match &screen.blocks[..] {
        [Block::Form {
            fields,
            error,
            command,
            ..
        }] => (fields.as_slice(), error.as_ref(), command),
        other => panic!("one form, not {other:?}"),
    }
}

#[test]
fn a_new_task_form_holds_the_defaults_of_a_request() {
    let profiles = ["build".to_string()];
    let mut values = forms::task::defaults();
    values.insert(forms::task::KEY.into(), "a1b2c3".into());
    let screen = with(Lang::En, Some(&operator()), |tx| {
        task_form(tx, &profiles, &FormState::new(values))
    });
    json(&screen);
    let (fields, error, command) = form(&screen);
    assert_eq!(command, &Command::SubmitTask);
    assert!(error.is_none());
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, forms::task::FIELDS);
    let field = |name: &str| fields.iter().find(|field| field.name == name).unwrap();
    // The only profile is chosen; a new form's values read as a request.
    assert_eq!(field(forms::task::PROFILE).value, "build");
    assert_eq!(field(forms::task::CPU).value, "1");
    assert_eq!(field(forms::task::KEY).kind, FieldKind::Hidden);
    assert_eq!(field(forms::task::KEY).value, "a1b2c3");
    assert_eq!(field(forms::task::NAME).group.as_deref(), Some("What runs"));
    assert_eq!(field(forms::task::KEY).group, None);
    assert!(matches!(
        &field(forms::task::ARCH).kind,
        FieldKind::Choice { options } if options[0].value.is_empty() && options.len() == Arch::ALL.len() + 1
    ));
    let sent: Values = fields
        .iter()
        .map(|field| (field.name.clone(), field.value.clone()))
        .chain([
            (forms::task::NAME.to_string(), "nightly".to_string()),
            (forms::task::KIND.to_string(), "build".to_string()),
            (forms::task::COMMAND.to_string(), "make".to_string()),
        ])
        .collect();
    assert!(forms::task::read(&sent).is_ok());
}

#[test]
fn a_task_form_sent_back_holds_what_was_sent_and_says_what_is_wrong() {
    let profiles = ["build".to_string(), "docs".to_string()];
    let mut values = forms::task::defaults();
    values.insert(forms::task::NAME.into(), "nightly".into());
    values.insert(forms::task::MEMORY.into(), "lots".into());
    values.insert(forms::task::ENV.into(), "no equals sign".into());
    let errors = forms::task::read(&values).unwrap_err();
    let state = FormState {
        values,
        errors,
        refusal: Some("profile docs does not allow make".into()),
    };
    let screen = with(Lang::Pt, Some(&operator()), |tx| {
        task_form(tx, &profiles, &state)
    });
    json(&screen);
    let (fields, error, _) = form(&screen);
    let field = |name: &str| fields.iter().find(|field| field.name == name).unwrap();
    assert_eq!(field(forms::task::NAME).value, "nightly");
    assert_eq!(field(forms::task::MEMORY).value, "lots");
    assert_eq!(
        field(forms::task::MEMORY).error.as_deref(),
        Some("Escreva um número inteiro.")
    );
    assert_eq!(
        field(forms::task::KIND).error.as_deref(),
        Some("Preencha este campo.")
    );
    assert!(field(forms::task::ENV)
        .error
        .as_deref()
        .is_some_and(|error| error.contains("KEY=VALUE")));
    assert!(field(forms::task::CPU).error.is_none());
    // Two profiles: none is chosen for the operator.
    assert_eq!(field(forms::task::PROFILE).value, "");
    let error = error.unwrap();
    assert!(error.contains("profile docs does not allow make"));
    assert!(error.contains("Alguns campos precisam de correção."));
}

#[test]
fn forms_are_only_for_operators() {
    let profiles = ["build".to_string()];
    for caller in [None, Some(viewer())] {
        let screens = with(Lang::En, caller.as_ref(), |tx| {
            [
                task_form(tx, &profiles, &FormState::default()),
                enrolment_form(tx, 3600, &FormState::default()),
            ]
        });
        for screen in screens {
            assert!(matches!(
                &screen.blocks[..],
                [Block::Notice { tone: Tone::Failed, text, .. }] if text == "Only an operator can do this."
            ));
        }
    }
}

#[test]
fn without_a_profile_no_task_can_be_submitted() {
    let screen = with(Lang::En, Some(&operator()), |tx| {
        task_form(tx, &[], &FormState::default())
    });
    assert!(matches!(
        &screen.blocks[..],
        [Block::Notice { tone: Tone::NotConfigured, code: Some(code), .. }] if code == PROFILE_HINT
    ));
}

#[test]
fn the_enrolment_form_offers_the_configured_validity() {
    let screen = with(Lang::En, Some(&operator()), |tx| {
        enrolment_form(tx, 7200, &FormState::default())
    });
    json(&screen);
    let (fields, error, command) = form(&screen);
    assert_eq!(command, &Command::CreateEnrolment);
    assert!(error.is_none());
    assert_eq!(fields[0].name, forms::enrolment::TTL);
    assert_eq!(fields[0].value, "7200");
    let FieldKind::Choice { options } = &fields[0].kind else {
        panic!("a choice of validities");
    };
    let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
    assert_eq!(
        labels,
        ["15 minutes", "1 hour", "2 hours", "1 day", "7 days"]
    );
    assert_eq!(fields[1].name, forms::enrolment::NOTE);

    let values = Values::from([(forms::enrolment::TTL.to_string(), "5".to_string())]);
    let state = FormState {
        errors: forms::enrolment::read(&values).unwrap_err(),
        values,
        refusal: None,
    };
    let screen = with(Lang::Es, Some(&operator()), |tx| {
        enrolment_form(tx, 3600, &state)
    });
    let (fields, _, _) = form(&screen);
    assert_eq!(
        fields[0].error.as_deref(),
        Some("Escribe un número de 60 a 604800.")
    );
}

#[test]
fn a_new_token_is_shown_once_with_the_command_that_joins_a_machine() {
    let created = EnrolmentCreated {
        token: "pe_0123456789".into(),
        expires_at: "2026-12-15T10:00:00Z".into(),
    };
    let screen = with(Lang::En, Some(&operator()), |tx| {
        enrolment(tx, &created, Some("https://paapeos.example.org"), None)
    });
    let [Block::Notice {
        tone: Tone::Good,
        code: Some(code),
        detail: Some(detail),
        ..
    }, Block::Secret { qr: true, .. }] = &screen.blocks[..]
    else {
        panic!("the join, then the phone's code");
    };
    assert_eq!(
        code,
        "PAAPEOS_ENROLMENT_TOKEN=pe_0123456789 paapeos-agent join --url https://paapeos.example.org"
    );
    assert!(detail.contains("2026-12-15 10:00 UTC"));
    assert!(detail.contains("paapeos-agent run"));

    let screen = with(Lang::En, Some(&operator()), |tx| {
        enrolment(tx, &created, None, None)
    });
    let [Block::Notice {
        code: Some(code),
        detail: Some(detail),
        ..
    }] = &screen.blocks[..]
    else {
        panic!("one notice");
    };
    assert!(code.ends_with(&format!("--url {SERVER_PLACEHOLDER}")));
    assert!(detail.contains(SERVER_PLACEHOLDER));
}

#[test]
fn a_new_token_comes_with_the_install_line_of_each_system() {
    use crate::pool::install::Scripts;
    use paapeos_core::pool::{CheckedRelease, FileSum};
    let created = EnrolmentCreated {
        token: "pe_0123456789".into(),
        expires_at: "2026-12-15T10:00:00Z".into(),
    };
    let scripts = Scripts::new(CheckedRelease {
        version: "1.2.3".into(),
        source: "https://mirror.example.org".into(),
        signer: "https://example.org/workflow".into(),
        sums: vec![FileSum {
            name: "paapeos-agent-1.2.3-x86_64-pc-windows-msvc.zip".into(),
            sha256: "c".repeat(64),
        }],
    });
    let screen = with(Lang::Pt, Some(&operator()), |tx| {
        enrolment(
            tx,
            &created,
            Some("https://paapeos.example.org"),
            Some(Ok(&scripts)),
        )
    });
    let codes: Vec<&str> = screen
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Notice {
                code: Some(code), ..
            } => Some(code.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(codes.len(), 4, "the join, then Linux, macOS and Windows");
    assert!(codes[1].starts_with(" f=$(mktemp)"));
    assert!(codes[1].contains("sha256sum -c") && codes[1].contains(&scripts.unix.sha256));
    assert!(codes[2].starts_with(" f=$(mktemp)"));
    assert!(codes[2].contains("shasum -a 256 -c"));
    assert!(!codes[3].starts_with(' '));
    assert!(codes[3].contains(&scripts.windows.sha256));
    assert!(screen.blocks.iter().any(|block| matches!(
        block,
        Block::Secret { qr: true, text, .. }
            if text == "https://paapeos.example.org/pool/phone#pe_0123456789"
    )));
    for code in &codes[1..] {
        assert!(code.contains("https://paapeos.example.org/install"));
        assert!(code.contains("PAAPEOS_ENROLMENT_TOKEN"));
    }

    let screen = with(Lang::En, Some(&operator()), |tx| {
        enrolment(
            tx,
            &created,
            None,
            Some(Err("the release answered 404".into())),
        )
    });
    let [_, Block::Notice {
        tone: Tone::Failed,
        detail: Some(detail),
        code: None,
        ..
    }] = &screen.blocks[..]
    else {
        panic!("the join, then why there is no line");
    };
    assert_eq!(detail, "the release answered 404");
}

// ------------------------------------------------------------------ words

/// Every key the pool's screens use, the ones they build from a prefix
/// included.
fn keys_in_use() -> Vec<String> {
    let mut keys: Vec<String> = include_str!("../pool.rs")
        .split('"')
        .chain(include_str!("place.rs").split('"'))
        .filter(|literal| {
            ["pool.", "form.", "nav.", "state.", "infra.", "action."]
                .iter()
                .any(|namespace| literal.starts_with(namespace))
                && literal
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
                && !literal.ends_with('.')
        })
        .map(str::to_string)
        .collect();
    for name in forms::task::FIELDS.iter().chain(&forms::enrolment::FIELDS) {
        keys.push(format!("pool.field.{name}"));
    }
    for (prefix, values) in [
        ("pool.runner", &forms::task::RUNNERS[..]),
        ("pool.isolation", &forms::task::ISOLATIONS[..]),
        ("pool.network", &forms::task::NETWORKS[..]),
        ("pool.retry", &forms::task::RETRIES[..]),
        ("pool.priority", &forms::task::PRIORITIES[..]),
        (
            "pool.limit",
            &["cpu", "memory", "disk", "time", "network"][..],
        ),
        (
            "pool.resource",
            &["cpu", "memory", "disk", "tasks", "gpus"][..],
        ),
        ("pool.days", &["one", "other"][..]),
        ("pool.hours", &["one", "other"][..]),
        ("pool.minutes", &["one", "other"][..]),
        ("pool.gpus", &["one", "other"][..]),
        ("pool.detail_failed", &["one", "other"][..]),
        ("pool.count_tasks", &["one", "other"][..]),
        ("pool.count_machines", &["one", "other"][..]),
        ("pool.count_ended", &["one", "other"][..]),
    ] {
        keys.extend(values.iter().map(|value| format!("{prefix}.{value}")));
    }
    keys.retain(|key| {
        // Prefixes of the keys above, not keys of their own.
        ![
            "pool.runner",
            "pool.isolation",
            "pool.network",
            "pool.retry",
            "pool.priority",
            "pool.limit",
            "pool.resource",
            "pool.days",
            "pool.hours",
            "pool.minutes",
            "pool.gpus",
            "pool.detail_failed",
            "pool.count_tasks",
            "pool.count_machines",
            "pool.count_ended",
        ]
        .contains(&key.as_str())
    });
    keys.sort();
    keys.dedup();
    keys
}

#[test]
fn every_text_of_the_pools_screens_exists_in_every_language() {
    let i18n = I18n::load().unwrap();
    let keys = keys_in_use();
    assert!(keys.len() > 150, "the scan found only {} keys", keys.len());
    for lang in Lang::ALL {
        for key in &keys {
            assert!(i18n.has(lang, key), "{key} missing in {}", lang.code());
        }
    }
    // Every form hint a field asks for exists too.
    for lang in Lang::ALL {
        let screen = with(lang, Some(&operator()), |tx| {
            task_form(tx, &["build".to_string()], &FormState::default())
        });
        let (fields, _, _) = form(&screen);
        for field in fields {
            assert!(!field.label.starts_with("pool."), "{}", field.label);
            if let Some(hint) = &field.hint {
                assert!(!hint.starts_with("pool."), "{hint}");
            }
        }
    }
}

#[test]
fn the_three_languages_have_the_same_pool_texts() {
    let i18n = I18n::load().unwrap();
    let ours = |lang: Lang| -> Vec<String> {
        let mut keys: Vec<String> = i18n
            .keys(lang)
            .into_iter()
            .filter(|key| {
                key.starts_with("pool.")
                    || key.starts_with("form.")
                    || key.starts_with("copy.")
                    || *key == "nav.pool"
            })
            .map(str::to_string)
            .collect();
        keys.sort();
        keys
    };
    let english = ours(Lang::En);
    assert!(english.len() > 200);
    for lang in Lang::ALL {
        assert_eq!(ours(lang), english, "{}", lang.code());
    }
}

#[test]
fn every_reason_and_score_is_written_out() {
    let reasons = [
        Reason::Offline,
        Reason::Stale,
        Reason::NotReconciled,
        Reason::Draining,
        Reason::Runner,
        Reason::Arch {
            wanted: Arch::Arm64,
            has: Arch::Amd64,
        },
        Reason::Os {
            wanted: Os::Windows,
            has: Os::Linux,
        },
        Reason::Isolation {
            missing: vec![
                paapeos_core::pool::Limit::Memory,
                paapeos_core::pool::Limit::Network,
            ],
        },
        Reason::Label {
            key: "zone".into(),
            wanted: "attic".into(),
            has: Some("garage".into()),
        },
        Reason::Label {
            key: "zone".into(),
            wanted: "attic".into(),
            has: None,
        },
        Reason::TooSmall {
            resource: Resource::Memory,
            requested: 16 << 30,
            allocatable: 8 << 30,
        },
        Reason::Insufficient {
            resource: Resource::Cpu,
            requested: 2500,
            available: 500,
        },
        Reason::Held { task: TaskId(9) },
        Reason::OnBattery { percent: Some(40) },
        Reason::LowBattery {
            percent: 12,
            min: 20,
        },
        Reason::Hot {
            millicelsius: Some(47_400),
        },
        Reason::Hot { millicelsius: None },
        Reason::PowerUnknown,
        Reason::Phone,
        Reason::NotPhone,
    ];
    for lang in Lang::ALL {
        with(lang, None, |tx| {
            for reason in &reasons {
                let text = tx.reason(reason);
                assert!(!text.contains('{') && !text.starts_with("pool."), "{text}");
            }
        });
    }
    with(Lang::En, None, |tx| {
        assert_eq!(tx.reason(&reasons[7]), "cannot enforce: memory, network");
        assert_eq!(
            tx.reason(&reasons[11]),
            "not enough processors free: 2.5 CPU asked, 0.5 CPU free"
        );
        assert_eq!(
            tx.score(&Score {
                total: 70,
                slack: 60,
                spread: 100,
                gpu_penalty: 10,
                locality: 1
            }),
            "70 (free 60%, spread 100%, GPU −10, locality 1)"
        );
    });
}
