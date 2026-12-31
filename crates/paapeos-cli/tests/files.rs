//! `paapeos files` against a real router and a real folder (ADR 36): a
//! person lists, finds and downloads their own files; someone else's
//! folder answers as one that does not exist, for another person and for
//! an operator.

use clap::Parser;
use paapeos_app::{Providers, Service};
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::CliError;
use paapeos_core::config::Config;
use paapeos_core::files::{FileRight, FileSource, Holder, Writing};
use paapeos_core::presentation::i18n::I18n;
use paapeos_providers::files_contract;
use paapeos_providers::folder::Folder;
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const ANA: &str = "paapeos_ana-token-0123456789abcdef01";
const BRUNO: &str = "paapeos_bruno-token-0123456789abcdef";
const ROOT: &str = "paapeos_root-token-0123456789abcdef0";

fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = files
        .path()
        .join(format!("paapeos-cli-files-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn serve(dir: &Path) -> String {
    let ana = dir.join("ana");
    files_contract::write_tree(&ana, &dir.join("outside")).unwrap();
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"ana\"\nrole = \"member\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"bruno\"\nrole = \"member\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"root\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
        hash_token(ANA),
        hash_token(BRUNO),
        hash_token(ROOT)
    );
    let settings: AuthSettings = toml::from_str(&raw).unwrap();
    let ana = Arc::new(Folder::new(ana));
    let writing = Writing {
        editor: ana.clone(),
        people: [("ana".to_string(), FileRight::ALL.into_iter().collect())].into(),
        programs: std::collections::BTreeMap::new(),
    };
    let providers = Providers {
        files: vec![FileSource {
            service: "ana-files".into(),
            name: "Ana".into(),
            holder: Holder::Person("ana".into()),
            library: ana,
            writing: Some(writing),
        }],
        ..Providers::default()
    };
    let store = Arc::new(MemoryStore::default());
    let service =
        Service::new(providers, Vec::new(), Duration::from_secs(5)).with_state(store.clone());
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store, false),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

async fn run(url: &str, token: &str, args: &[&str], config: &Path) -> Result<String, CliError> {
    let all: Vec<&str> = ["paapeos", "--url", url, "--token", token]
        .into_iter()
        .chain(args.iter().copied())
        .collect();
    let cli = Cli::try_parse_from(all).expect("arguments parse");
    let file = UserConfig::load(config).unwrap();
    let settings = Settings::combine(
        &cli.global,
        file,
        config.to_path_buf(),
        &Environment::default(),
    );
    let mut out = Vec::new();
    // A command that hangs fails here, naming itself, instead of holding
    // the whole run.
    eprintln!("running paapeos {}", args.join(" "));
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        execute(&cli, &settings, &mut out),
    )
    .await
    .unwrap_or_else(|_| panic!("paapeos {} did not finish in 60 s", args.join(" ")))?;
    Ok(String::from_utf8(out).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_lists_finds_and_downloads_their_own_files() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    let dir = scratch(&files, "own");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");
    let roots = run(&url, ANA, &["files"], &config).await.unwrap();
    assert!(roots.contains("Ana"), "{roots}");
    let docs = run(&url, ANA, &["files", "ls", "ana-files:docs"], &config)
        .await
        .unwrap();
    assert!(docs.contains("notes.txt"), "{docs}");
    let weird = run(&url, ANA, &["files", "ls", "ana-files:weird"], &config)
        .await
        .unwrap();
    if cfg!(not(windows)) {
        assert!(
            weird.contains("line\\nbreak.txt"),
            "a name breaks a line: {weird}"
        );
    }
    let found = run(&url, ANA, &["files", "find", "BEACH"], &config)
        .await
        .unwrap();
    assert!(found.contains("beach.jpg"), "{found}");

    let out = dir.join("big.bin");
    let said = run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs/big.bin",
            "-o",
            out.to_str().unwrap(),
        ],
        &config,
    )
    .await
    .unwrap();
    assert!(said.contains(&files_contract::BIG.to_string()), "{said}");
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(bytes.len(), files_contract::BIG);
    assert!(bytes
        .iter()
        .enumerate()
        .all(|(i, b)| *b == files_contract::big_byte(i)));
    // Never over a file that is there, unless asked.
    let again = run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs/notes.txt",
            "-o",
            out.to_str().unwrap(),
        ],
        &config,
    )
    .await;
    assert_eq!(again.unwrap_err().exit_code(), 2);
    assert_eq!(std::fs::read(&out).unwrap().len(), files_contract::BIG);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn several_places_or_a_folder_are_saved_one_file_at_a_time() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    let dir = scratch(&files, "several");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");

    let several = dir.join("several");
    let said = run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs/notes.txt",
            "ana-files:photos/beach.jpg",
            "-o",
            several.to_str().unwrap(),
        ],
        &config,
    )
    .await
    .unwrap();
    assert!(
        said.contains("notes.txt") && said.contains("beach.jpg"),
        "{said}"
    );
    assert_eq!(
        std::fs::read_to_string(several.join("docs/notes.txt")).unwrap(),
        files_contract::NOTES
    );
    assert_eq!(
        std::fs::read(several.join("photos/beach.jpg")).unwrap(),
        b"\xFF\xD8\xFF\xE0\0\x10JFIF\0"
    );

    let folder = dir.join("folder");
    run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs",
            "-o",
            folder.to_str().unwrap(),
        ],
        &config,
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.join("docs/notes.txt")).unwrap(),
        files_contract::NOTES
    );
    assert!(folder.join("docs/report.pdf").exists());

    let partial = run(
        &url,
        ANA,
        &["files", "get", "ana-files:docs", "--offset", "0"],
        &config,
    )
    .await
    .unwrap_err();
    assert_eq!(partial.exit_code(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_is_downloaded_as_one_zip() {
    use std::io::Read as _;
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    let dir = scratch(&files, "zip");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");
    let archive = dir.join("docs.zip");
    let said = run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs",
            "--zip",
            "-o",
            archive.to_str().unwrap(),
        ],
        &config,
    )
    .await
    .unwrap();
    assert!(said.contains("docs.zip"), "{said}");
    let bytes = std::fs::read(&archive).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut names: Vec<String> = (0..zip.len())
        .map(|index| zip.by_index(index).unwrap().name().unwrap().to_string())
        .collect();
    names.sort();
    assert!(names.contains(&"docs/notes.txt".to_string()), "{names:?}");
    assert!(names.contains(&"docs/report.pdf".to_string()), "{names:?}");
    let mut notes = String::new();
    zip.by_name("docs/notes.txt")
        .unwrap()
        .read_to_string(&mut notes)
        .unwrap();
    assert_eq!(notes, files_contract::NOTES);
    // The same archive is never overwritten without --force.
    let again = run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs",
            "--zip",
            "-o",
            archive.to_str().unwrap(),
        ],
        &config,
    )
    .await;
    assert_eq!(again.unwrap_err().exit_code(), 2);
    let with_part = run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs",
            "--zip",
            "--offset",
            "0",
            "-o",
            archive.to_str().unwrap(),
        ],
        &config,
    )
    .await;
    assert_eq!(with_part.unwrap_err().exit_code(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn someone_elses_folder_is_not_found_for_a_person_and_an_operator() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    let dir = scratch(&files, "theirs");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");
    for token in [BRUNO, ROOT] {
        let roots = run(&url, token, &["--json", "files"], &config)
            .await
            .unwrap();
        assert!(!roots.contains("ana-files"), "{roots}");
        let theirs = run(&url, token, &["files", "ls", "ana-files:docs"], &config)
            .await
            .unwrap_err();
        let nowhere = run(&url, token, &["files", "ls", "nowhere:docs"], &config)
            .await
            .unwrap_err();
        assert_eq!(theirs.exit_code(), 4);
        assert_eq!(theirs.to_string(), nowhere.to_string());
        let out = dir.join(format!("stolen-{}", &token[8..12]));
        let get = run(
            &url,
            token,
            &[
                "files",
                "get",
                "ana-files:docs/notes.txt",
                "-o",
                out.to_str().unwrap(),
            ],
            &config,
        )
        .await;
        assert_eq!(get.unwrap_err().exit_code(), 4);
        assert!(!out.exists(), "a refused download left a file");
        let found = run(&url, token, &["files", "find", "notes"], &config)
            .await
            .unwrap();
        assert!(!found.contains("notes.txt"));
    }
    let hostile = run(&url, ANA, &["files", "ls", "ana-files:../outside"], &config).await;
    assert_eq!(hostile.unwrap_err().exit_code(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_or_a_drive_in_a_name_reads_nothing_of_the_file() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    // On Windows `notes.txt::$DATA` is the file itself and `notes.txt:s` a
    // stream of it: neither is a file of the folder. Elsewhere they are
    // names that are not there. Either way: not found.
    let dir = scratch(&files, "streams");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");
    for place in [
        "ana-files:docs/notes.txt::$DATA",
        "ana-files:docs/notes.txt:hidden",
        "ana-files:docs::$INDEX_ALLOCATION",
    ] {
        let out = dir.join("out.bin");
        let got = run(
            &url,
            ANA,
            &["files", "get", place, "-o", out.to_str().unwrap()],
            &config,
        )
        .await;
        assert_eq!(got.unwrap_err().exit_code(), 4, "{place}");
        assert!(!out.exists(), "{place} wrote a file");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_download_leaves_the_file_that_was_there() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    let dir = scratch(&files, "keep");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");
    let kept = dir.join("kept.txt");
    std::fs::write(&kept, "mine").unwrap();
    for args in [vec!["--force"], Vec::new()] {
        let mut all = vec![
            "files",
            "get",
            "ana-files:docs/nothing.txt",
            "-o",
            kept.to_str().unwrap(),
        ];
        all.extend(args);
        assert!(run(&url, ANA, &all, &config).await.is_err());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "mine", "{all:?}");
    }
    // A whole download with --force replaces it, and leaves nothing beside.
    run(
        &url,
        ANA,
        &[
            "files",
            "get",
            "ana-files:docs/notes.txt",
            "-o",
            kept.to_str().unwrap(),
            "--force",
        ],
        &config,
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&kept).unwrap(),
        files_contract::NOTES
    );
    let beside: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
        .collect();
    assert!(beside.is_empty(), "a partial file was left");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_sends_moves_and_throws_away_and_takes_back() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-files-").unwrap();
    let dir = scratch(&files, "writes");
    let url = serve(&dir).await;
    let config = dir.join("config.toml");
    let act = |args: &'static [&'static str]| {
        let (url, config) = (url.clone(), config.clone());
        async move { run(&url, ANA, args, &config).await }
    };
    // Larger than one part.
    let whole: Vec<u8> = (0..9_000_000u32).map(|i| (i % 249) as u8).collect();
    let local = dir.join("film.bin");
    std::fs::write(&local, &whole).unwrap();
    let local = local.to_str().unwrap();
    let put = ["files", "put", local, "ana-files:docs/"];
    let sent = run(&url, ANA, &put, &config).await.unwrap();
    assert!(sent.contains("ana-files:docs/film.bin"), "{sent}");
    // The name is taken: nothing is sent, unless it is said what to do.
    assert!(run(&url, ANA, &put, &config).await.is_err());
    let nothing = run(&url, ANA, &[&put[..], &["--resume"]].concat(), &config).await;
    assert_eq!(nothing.unwrap_err().exit_code(), 2);
    let waiting = act(&["--json", "files", "uploads", "ana-files"]).await;
    assert!(waiting.unwrap().contains("[]"));

    act(&["files", "mkdir", "ana-files:films"]).await.unwrap();
    let moved = act(&["files", "mv", "ana-files:docs/film.bin", "ana-files:films"])
        .await
        .unwrap();
    assert!(moved.contains("films/film.bin"), "{moved}");
    let copied = act(&["files", "cp", "ana-files:films", "ana-files:docs"])
        .await
        .unwrap();
    assert!(copied.contains("docs/films"), "{copied}");
    let named = act(&["files", "rename", "ana-files:docs/films", "seen"]).await;
    assert!(named.unwrap().contains("docs/seen"));

    // It asks before the trash; without a terminal it needs --yes.
    let asked = act(&["files", "rm", "ana-files:films"]).await;
    assert_eq!(asked.unwrap_err().exit_code(), 2);
    act(&["files", "rm", "ana-files:films", "--yes"])
        .await
        .unwrap();
    let trash = act(&["--json", "files", "trash", "ana-files"])
        .await
        .unwrap();
    let trash: serde_json::Value = serde_json::from_str(&trash).unwrap();
    let id = trash["trashed"][0]["id"].as_str().unwrap();
    run(&url, ANA, &["files", "restore", "ana-files", id], &config)
        .await
        .unwrap();

    let out = dir.join("part.bin");
    let get = [
        "files",
        "get",
        "ana-files:films/film.bin",
        "--offset",
        "100",
    ];
    let get = [&get[..], &["--length", "300", "-o", out.to_str().unwrap()]].concat();
    run(&url, ANA, &get, &config).await.unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), whole[100..400]);
    let recent = act(&["files", "recent"]).await.unwrap();
    assert!(recent.contains("restored"), "{recent}");
}
