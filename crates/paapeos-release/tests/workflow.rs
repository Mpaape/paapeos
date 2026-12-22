//! The release workflow keeps building apart from signing (ADR 43): a job
//! that may ask for an OpenID Connect token, and so for a Fulcio
//! certificate in the release workflow's name, runs no cargo and restores
//! no cache, so no build script, procedural macro or poisoned cache ever
//! sees that token. The job that holds the package repositories' signing key
//! is kept to the same rule.

const WORKFLOW: &str = include_str!("../../../.github/workflows/release.yml");

/// What runs third-party code at build time, or restores what such code left.
const BUILDS: [&str; 5] = [
    "cargo ",
    "setup-rust",
    "rust-cache",
    "actions/cache",
    "rustup ",
];

/// Each job of the workflow: its id and its lines.
fn jobs(workflow: &str) -> Vec<(String, String)> {
    let mut jobs: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    for line in workflow.lines() {
        if line == "jobs:" {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if !line.starts_with(' ') && !line.trim().is_empty() {
            break;
        }
        let job = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with(' ') && !rest.starts_with('#'))
            .and_then(|rest| rest.strip_suffix(':'));
        match job {
            Some(id) => jobs.push((id.to_string(), String::new())),
            None => {
                if let Some((_, body)) = jobs.last_mut() {
                    body.push_str(line);
                    body.push('\n');
                }
            }
        }
    }
    jobs
}

/// The lines that are not comments.
fn code(body: &str) -> String {
    body.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_jobs_are_found() {
    let ids: Vec<String> = jobs(WORKFLOW).into_iter().map(|(id, _)| id).collect();
    for id in ["meta", "manifests", "publish"] {
        assert!(ids.iter().any(|found| found == id), "{id} in {ids:?}");
    }
}

#[test]
fn a_job_that_can_sign_builds_nothing() {
    let mut signing = 0;
    for (id, body) in jobs(WORKFLOW) {
        let body = code(&body);
        if !body.contains("id-token: write") {
            continue;
        }
        signing += 1;
        for forbidden in BUILDS {
            assert!(
                !body.contains(forbidden),
                "the job {id} may get a signing token and runs {forbidden:?}"
            );
        }
    }
    assert!(
        signing >= 1,
        "no job signs: the test reads the workflow wrong"
    );
}

#[test]
fn a_job_that_holds_the_repository_key_builds_nothing() {
    const KEY: &str = "secrets.PAAPEOS_REPO_SIGNING_KEY";
    let mut inside = 0;
    for (id, body) in jobs(WORKFLOW) {
        let body = code(&body);
        if !body.contains(KEY) {
            continue;
        }
        inside += body.matches(KEY).count();
        for forbidden in BUILDS {
            assert!(
                !body.contains(forbidden),
                "the job {id} holds the signing key and runs {forbidden:?}"
            );
        }
    }
    assert!(inside >= 1, "no job signs the package repositories");
    // Nowhere else: not in the workflow's environment, nor handed to a
    // workflow it calls.
    assert_eq!(code(WORKFLOW).matches(KEY).count(), inside);
    assert!(!code(WORKFLOW).contains("secrets: inherit"));
}

#[test]
fn the_manifests_are_written_without_a_token() {
    let (_, body) = jobs(WORKFLOW)
        .into_iter()
        .find(|(_, body)| code(body).contains("-p paapeos-release"))
        .expect("a job runs paapeos-release");
    let body = code(&body);
    assert!(!body.contains("id-token"));
    assert!(!body.contains("contents: write"));
    assert!(!body.contains("rust-cache") && !body.contains("setup-rust"));
}

#[test]
fn the_checksums_are_signed_in_rekor_v1() {
    // The server checks Rekor v1's signed entry timestamp offline; a log
    // chosen by the signing configuration could be one it cannot read.
    let sign = WORKFLOW
        .lines()
        .find(|line| line.contains("cosign sign-blob"))
        .expect("the checksums are signed");
    assert!(sign.contains("--use-signing-config=false"), "{sign}");
}

#[test]
fn each_file_is_summed_once() {
    // The globs overlap (`paapeos-agent_X.deb` is also `paapeos-*`): 0.12.0
    // listed every Debian package twice.
    let summing: Vec<&str> = WORKFLOW
        .lines()
        .filter(|line| line.contains("sha256sum") && !line.trim_start().starts_with('#'))
        .collect();
    assert!(!summing.is_empty());
    for line in summing {
        assert!(line.contains("| sort -u | xargs sha256sum"), "{line}");
    }
}

#[test]
fn the_job_with_the_android_key_builds_nothing() {
    let holding: Vec<(String, String)> = jobs(WORKFLOW)
        .into_iter()
        .map(|(id, body)| (id, code(&body)))
        .filter(|(_, body)| body.contains("ANDROID_KEYSTORE"))
        .collect();
    assert_eq!(holding.len(), 1, "one job holds the key");
    for (id, body) in holding {
        for forbidden in [
            "cargo ",
            "gradle",
            "setup-rust",
            "rust-cache",
            "actions/cache",
            "id-token",
            "packaging/android/build.sh",
        ] {
            assert!(
                !body.contains(forbidden),
                "the job {id} holds the Android key and has {forbidden:?}"
            );
        }
    }
}

#[test]
fn an_unsigned_android_package_is_never_published() {
    let jobs = jobs(WORKFLOW);
    let job = |name: &str| {
        let (_, body) = jobs.iter().find(|(id, _)| id == name).expect(name);
        code(body)
    };
    // `publish` downloads `release-*` and nothing else.
    let artifact = "name: android-unsigned";
    assert!(job("android").contains(artifact));
    assert!(!job("android").contains("name: release-"));
    assert!(job("android-sign").contains(artifact));
    let publish = job("publish");
    assert!(publish.contains("pattern: release-*"));
    assert!(!publish.contains("unsigned"));
}

#[test]
fn the_release_waits_for_every_job_that_makes_a_file() {
    let jobs = jobs(WORKFLOW);
    let (_, publish) = jobs
        .iter()
        .find(|(id, _)| id == "publish")
        .expect("a job publishes");
    let needs = publish
        .lines()
        .find_map(|line| line.trim().strip_prefix("needs: ["))
        .and_then(|rest| rest.strip_suffix(']'))
        .expect("the publishing job waits for others");
    let needs: Vec<&str> = needs.split(", ").collect();
    let mut making = 0;
    for (id, body) in &jobs {
        if code(body).contains("          name: release-") {
            making += 1;
            assert!(needs.contains(&id.as_str()), "publish does not need {id}");
        }
    }
    assert!(making >= 1, "no job uploads a file of the release");
}

/// The job that writes `index.json`, without its comments.
fn index_job() -> String {
    let writing: Vec<String> = jobs(WORKFLOW)
        .into_iter()
        .map(|(_, body)| code(&body))
        .filter(|body| body.contains("--bin paapeos-index"))
        .collect();
    assert_eq!(writing.len(), 1, "one job writes the index");
    writing.into_iter().next().unwrap()
}

#[test]
fn the_index_is_written_without_a_token() {
    let job = index_job();
    for forbidden in ["id-token", "contents: write", "secrets."] {
        assert!(!job.contains(forbidden), "{forbidden:?}");
    }
}

#[test]
fn the_index_is_summed_published_and_so_signed() {
    let summing = WORKFLOW
        .lines()
        .find(|line| line.contains("xargs sha256sum > SHA256SUMS"))
        .expect("the release is summed");
    assert!(summing.contains(" index.json "), "{summing}");
    assert!(summing.contains("app-*.toml"), "{summing}");
    assert!(index_job().contains("manifests/index.json"));
    assert!(index_job().contains("manifests/app-*.toml"));
    let jobs = jobs(WORKFLOW);
    let (_, publish) = jobs.iter().find(|(id, _)| id == "publish").unwrap();
    assert!(publish.contains("dist/index.json\n"));
    assert!(publish.contains("compgen -G 'dist/app-*.toml'"));
}

#[test]
fn the_previous_index_is_verified_before_the_tool_reads_it() {
    let job = index_job();
    let at = |what: &str| job.find(what).unwrap_or_else(|| panic!("no {what:?}"));
    let signed = at("cosign verify-blob previous/SHA256SUMS");
    let listed = at("grep -qxF \"$sum  index.json\" previous/SHA256SUMS");
    let used = at("--previous previous/index.json");
    assert!(signed < listed && listed < used);
    assert!(job.contains("/.github/workflows/release.yml@refs/tags/$tag\""));
    assert!(job.contains("https://token.actions.githubusercontent.com"));
    // Only "not found" means there is none.
    assert!(job.contains("[ \"$status\" = 404 ]"));
    assert!(job.contains("[ \"$status\" = 200 ] ||"));
}
