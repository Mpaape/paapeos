//! The release workflow keeps building apart from signing (ADR 43): a job
//! that may ask for an OpenID Connect token, and so for a Fulcio
//! certificate in the release workflow's name, runs no cargo and restores
//! no cache, so no build script, procedural macro or poisoned cache ever
//! sees that token. The job that holds the package repositories' signing key
//! is kept to the same rule. A key that signs is a secret of an environment,
//! which the tags of a release reach and a branch does not.

const WORKFLOW: &str = include_str!("../../../.github/workflows/release.yml");
const PAGES: &str = include_str!("../../../.github/workflows/pages.yml");
/// What the release calls to build the programs of macOS.
const MACOS: &str = include_str!("../../../.github/workflows/macos-programs.yml");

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
fn a_job_that_names_a_secret_names_an_environment() {
    // The workflow file of any pushed branch reads the repository's secrets.
    let mut naming: Vec<(String, String)> = Vec::new();
    let mut inside = 0;
    for (id, body) in jobs(WORKFLOW) {
        let body = code(&body);
        let secrets = secrets_of(&body);
        inside += secrets.len();
        if secrets.iter().all(|secret| secret == "GITHUB_TOKEN") {
            continue;
        }
        let environment = body
            .lines()
            .find_map(|line| line.strip_prefix("    environment: "))
            .unwrap_or_else(|| panic!("the job {id} names {secrets:?} and no environment"));
        naming.push((id, environment.to_string()));
    }
    assert_eq!(
        naming,
        [
            ("android-sign".to_string(), "android-signing".to_string()),
            ("repositories".to_string(), "repository-signing".to_string()),
        ]
    );
    // Nowhere else, such as the workflow's own `env`, nor by another form.
    assert_eq!(secrets_of(&code(WORKFLOW)).len(), inside);
    assert!(!code(WORKFLOW).contains("secrets["));
    assert!(!code(WORKFLOW).contains("toJSON(secrets"));
}

/// The secrets `body` names, each time it does.
fn secrets_of(body: &str) -> Vec<String> {
    body.split("secrets.")
        .skip(1)
        .map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        })
        .collect()
}

#[test]
fn a_pre_release_is_the_latest_of_nothing() {
    let meta = job("meta");
    assert!(meta.contains("prerelease: ${{ steps.version.outputs.prerelease }}"));
    let (alone, whole) = meta.split_once("exit 0").unwrap();
    assert!(whole
        .contains("if [[ \"$version\" == *-* ]]; then prerelease=true; else prerelease=false; fi"));
    assert!(whole.contains("echo \"prerelease=$prerelease\" >> \"$GITHUB_OUTPUT\""));
    // The Android client alone works only as the latest, so it has none.
    let refused = alone.find("[[ \"$version\" != *-* ]] ||").unwrap();
    assert!(refused < alone.find("version-codes.txt").unwrap());
    assert!(alone.contains("echo \"prerelease=false\" >> \"$GITHUB_OUTPUT\""));
    // Published as one, which the address of the latest never answers with.
    let release = steps(&job("publish"))
        .into_iter()
        .find(|step| step.contains("softprops/action-gh-release") && step.contains("== 'all'"))
        .expect("a release of everything is published");
    assert!(release.contains("prerelease: ${{ needs.meta.outputs.prerelease == 'true' }}\n"));
    assert!(release.contains(
        "make_latest: ${{ needs.meta.outputs.prerelease == 'true' && 'false' || 'true' }}\n"
    ));
    // The image has no other line that moves `latest`.
    let image = job("image");
    let latest: Vec<&str> = image
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("latest") && !line.starts_with("runs-on:"))
        .collect();
    assert_eq!(
        latest,
        ["${{ needs.meta.outputs.prerelease == 'false' && format('{0}:latest', env.IMAGE) || '' }}"]
    );
    // Nor do the package repositories take it for the newest.
    const NEWEST: &str = include_str!("../../../.github/scripts/newest-full-release.sh");
    assert!(code(NEWEST).contains(" --exclude-pre-releases "));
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
            "packaging/android-tv/",
            "packaging/tv/",
            "wasm-bindgen",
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
    for (building, artifact) in [
        ("android", "name: android-unsigned"),
        ("android-tv", "name: android-tv-unsigned"),
    ] {
        let uploads = steps(&job(building))
            .into_iter()
            .filter(|step| step.contains("actions/upload-artifact"))
            .collect::<Vec<_>>();
        assert_eq!(uploads.len(), 1, "{building}");
        assert!(uploads[0].contains(artifact), "{building}");
        assert!(job("android-sign").contains(artifact), "{artifact}");
    }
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

/// The owner of the project has no computer with macOS: its programs are
/// built beside the release, which takes those that are ready.
#[test]
fn nothing_of_a_release_waits_for_macos() {
    for (id, body) in jobs(WORKFLOW) {
        let body = code(&body);
        let needs = body
            .lines()
            .filter_map(|line| line.strip_prefix("    needs: "))
            .flat_map(|list| list.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')))
            .collect::<Vec<_>>();
        assert!(!needs.contains(&"macos"), "{id} waits for macOS");
        // A list of needs written over several lines would not be read above.
        assert!(!body.lines().any(|line| line == "    needs:"), "{id}");
    }
    let built = code(WORKFLOW);
    for line in built.lines() {
        // The release names macOS's files to leave out those that came late.
        assert!(
            !line.contains("apple-darwin") || line.contains("*-apple-darwin.tar.gz"),
            "{line}"
        );
        assert!(!line.contains("macos-1"), "{line}");
    }
    let call = job("macos");
    for line in [
        "    needs: [meta]",
        WHOLE_ONLY,
        "    uses: ./.github/workflows/macos-programs.yml",
    ] {
        assert!(call.lines().any(|found| found == line), "{line}");
    }
}

#[test]
fn the_macos_programs_are_built_with_read_access_and_each_on_its_own() {
    let macos = code(MACOS);
    for forbidden in ["id-token", ": write", "secrets", "environment:"] {
        assert!(!macos.contains(forbidden), "{forbidden:?}");
    }
    let jobs = jobs(MACOS);
    assert_eq!(jobs.len(), 2);
    for (id, body) in jobs {
        let body = code(&body);
        // A failure is not the release's, and stops no other target.
        assert!(body.contains("    continue-on-error: true\n"), "{id}");
        assert!(body.contains("      fail-fast: false\n"), "{id}");
        assert!(
            body.contains(&format!("name: release-{id}-${{{{ matrix.target }}}}")),
            "{id}"
        );
        for target in ["x86_64-apple-darwin", "aarch64-apple-darwin"] {
            assert!(body.contains(target), "{id}: {target}");
        }
    }
}

#[test]
fn a_file_of_macos_that_came_late_is_left_out_and_its_absence_is_told() {
    // What the index and the formulas saw is what is published.
    let manifests = job("manifests");
    assert!(manifests.contains("      macos: ${{ steps.macos.outputs.files }}\n"));
    let publish = job("publish");
    let steps = steps(&publish);
    let at = |what: &str| {
        steps
            .iter()
            .position(|step| step.contains(what))
            .unwrap_or_else(|| panic!("no step with {what:?}"))
    };
    let dropped = at("LISTED: ${{ needs.manifests.outputs.macos }}");
    assert!(dropped < at("xargs sha256sum > SHA256SUMS"));
    assert!(steps[dropped].contains("rm \"$file\""));
    let notes = &steps[at("compgen -G 'dist/*-apple-darwin.tar.gz'")];
    assert!(notes.contains("This version has no macOS programs."));
}

/// The package repositories are served once the release is published, not
/// once every job of its run has ended.
#[test]
fn the_package_repositories_do_not_wait_for_the_whole_run() {
    assert!(!code(PAGES).contains("workflow_run"));
    let site = job("site");
    for line in [
        "    needs: [meta, publish]",
        "    if: ${{ !cancelled() && !failure() }}",
        "      actions: write",
    ] {
        assert!(site.lines().any(|found| found == line), "{line}");
    }
    assert!(site.contains("gh workflow run pages.yml --repo \"$GITHUB_REPOSITORY\" --ref main"));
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

/// Everything of a tag is built while the checks of its commit end; what
/// signs, pushes or publishes waits for them, wherever they run.
#[test]
fn nothing_is_signed_or_published_before_the_checks_passed() {
    let mut waiting = 0;
    for (id, body) in jobs(WORKFLOW) {
        let body = code(&body);
        let gives = [
            "    environment: ",
            "id-token: write",
            "packages: write",
            "contents: write",
        ];
        if !gives.iter().any(|gives| body.contains(gives)) {
            continue;
        }
        waiting += 1;
        let needs = body
            .lines()
            .find_map(|line| line.strip_prefix("    needs: [meta, tested, checks, "));
        assert!(needs.is_some(), "{id} does not wait for the checks");
        // `checks` is skipped when main ran them; that alone must not skip
        // this job, and one that failed must.
        let condition = body
            .lines()
            .find_map(|line| line.strip_prefix("    if: ${{ "))
            .unwrap_or_else(|| panic!("{id} has no condition"));
        assert!(
            condition.starts_with("!cancelled() && !failure()"),
            "{id}: {condition}"
        );
    }
    assert_eq!(waiting, 4, "the two keys, the image and the release");
}

/// Main's word is taken for this very commit, and only when every check of it
/// passed; without it they run in the release.
#[test]
fn the_checks_of_a_release_are_those_of_main_or_its_own() {
    let tested = job("tested");
    assert!(tested.contains("workflows/ci.yml/runs?branch=main&event=push&head_sha=$GITHUB_SHA"));
    assert_eq!(tested.matches("passed=true").count(), 1);
    let (_, after) = tested.split_once("\"completed success\")").unwrap();
    assert!(after.trim_start().starts_with("echo \"passed=true\""));
    let checks = job("checks");
    for line in [
        "    needs: tested",
        "    if: needs.tested.outputs.passed != 'true'",
        "    uses: ./.github/workflows/ci.yml",
    ] {
        assert!(checks.lines().any(|found| found == line), "{line}");
    }
}

/// The condition of a job that a release of one program skips.
const WHOLE_ONLY: &str = "    if: needs.meta.outputs.program == 'all'";
/// The same, of one that waits for the checks.
const WHOLE_ONLY_AND_CHECKED: &str =
    "    if: ${{ !cancelled() && !failure() && needs.meta.outputs.program == 'all' }}";

/// The job `name`, without its comments.
fn job(name: &str) -> String {
    let (_, body) = jobs(WORKFLOW)
        .into_iter()
        .find(|(id, _)| id == name)
        .unwrap_or_else(|| panic!("no job {name}"));
    code(&body)
}

/// The steps of a job, one text each.
fn steps(body: &str) -> Vec<String> {
    let (_, steps) = body.split_once("    steps:\n").expect("the job has steps");
    let mut found: Vec<String> = Vec::new();
    for line in steps.lines() {
        if line.starts_with("      - ") {
            found.push(String::new());
        }
        let step = found.last_mut().expect("a step begins with a dash");
        step.push_str(line);
        step.push('\n');
    }
    found
}

#[test]
fn a_tag_of_the_android_client_builds_the_client_and_nothing_else() {
    assert!(WORKFLOW.contains("tags: [\"v*.*.*\", \"android-v*.*.*\"]"));
    let running: Vec<(String, String)> = jobs(WORKFLOW)
        .into_iter()
        .map(|(id, body)| (id, code(&body)))
        .filter(|(_, body)| {
            !body
                .lines()
                .any(|line| line == WHOLE_ONLY || line == WHOLE_ONLY_AND_CHECKED)
        })
        .collect();
    let ids: Vec<&str> = running.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "meta",
            "tested",
            "checks",
            "android",
            "android-sign",
            "manifests",
            "publish",
            "site"
        ]
    );
    for (id, body) in &running {
        for forbidden in [
            "cargo build",
            "cross@",
            "-p paaped",
            "docker/",
            "packaging/debian",
            "packaging/rpm",
            "packaging/repo",
            "packaging/windows",
        ] {
            assert!(!body.contains(forbidden), "{id} has {forbidden:?}");
        }
    }
    // A job whose needs were skipped is skipped too, unless it says so.
    for id in ["android-sign", "manifests", "publish", "site"] {
        let line = "    if: ${{ !cancelled() && !failure() }}";
        assert!(job(id).lines().any(|found| found == line), "{id}");
    }
}

#[test]
fn a_tag_of_the_android_client_is_refused_before_anything_is_built() {
    let meta = job("meta");
    let (_, rest) = meta
        .split_once("if [[ \"$GITHUB_REF_NAME\" == android-v* ]]; then")
        .expect("the tag is told apart");
    let (alone, whole) = rest.split_once("exit 0").expect("it ends there");
    let at = |what: &str| alone.find(what).unwrap_or_else(|| panic!("no {what:?}"));
    let allowed = at("program=android");
    // Its version has its code, or nothing would sign it.
    assert!(at("packaging/android/version-codes.txt") < allowed);
    // The newest full release reads its index, or every server loses it all.
    assert!(at("newest-full-release.sh") < at("grep -qF 'Tag::Program'"));
    assert!(at("publish a full release first") < allowed);
    assert_eq!(alone.matches("exit 1").count(), 5);
    // What that check looks for is in this tree, so in the next release.
    let reader = "crates/paapeos-provenance/src/lib.rs";
    assert!(alone.contains(reader));
    assert!(include_str!("../../paapeos-provenance/src/lib.rs").contains("Tag::Program"));
    // Neither the crate's version nor a section of the changelog is asked.
    assert!(!code(alone).contains("CHANGELOG.md") && !alone.contains("sed "));
    assert!(whole.contains("CHANGELOG.md") && whole.contains("program=all"));
}

#[test]
fn the_android_client_alone_is_published_signed_or_not_at_all() {
    let sign = job("android-sign");
    let (_, missing) = sign
        .split_once("if [ -z \"$ANDROID_KEYSTORE_BASE64\" ]; then")
        .expect("a missing key is told");
    let refused = missing.find("if [ \"$PROGRAM\" = android ]; then").unwrap();
    assert!(refused < missing.find("exit 1").unwrap());
    assert!(missing.find("exit 1").unwrap() < missing.find("signed=false").unwrap());

    let publish = job("publish");
    let needs = publish
        .lines()
        .find(|line| line.trim_start().starts_with("needs: ["))
        .unwrap();
    assert!(needs.contains(" android-sign,"), "{needs}");

    let alone = "if: needs.meta.outputs.program == 'android'";
    let release = steps(&publish)
        .into_iter()
        .find(|step| step.contains("softprops/action-gh-release") && step.contains(alone))
        .expect("the client alone is published");
    let (_, files) = release.split_once("files: |\n").unwrap();
    let files: Vec<&str> = files.lines().map(str::trim).collect();
    assert_eq!(
        files,
        [
            "dist/paapeos-android-${{ needs.meta.outputs.version }}-arm64-v8a.apk",
            "dist/paapeos-android-${{ needs.meta.outputs.version }}-x86_64.apk",
            "dist/index.json",
            "dist/SHA256SUMS",
            "dist/SHA256SUMS.sigstore.json",
        ]
    );
    // Servers read the index of the latest release.
    assert!(release.contains("make_latest: \"true\""));
}

#[test]
fn the_television_s_packages_come_from_one_module_file_and_only_with_everything() {
    // Built once, and published as it is.
    let module = job("tv-module");
    assert!(module.lines().any(|line| line == WHOLE_ONLY));
    assert!(module.contains("packaging/tv/build.sh"));
    assert!(module.contains("name: release-tv-module"));
    // The Android one is made of that file, with no server and no key.
    let android = job("android-tv");
    assert!(android.lines().any(|line| line == WHOLE_ONLY));
    assert!(android.contains("name: release-tv-module"));
    assert!(android.contains("packaging/android-tv/build.sh"));
    assert!(!android.contains("secrets.") && !android.contains("--server"));
    // Signed only where there is one to sign.
    let taken = steps(&job("android-sign"))
        .into_iter()
        .find(|step| step.contains("name: android-tv-unsigned"))
        .expect("the job that signs takes it");
    assert!(taken.contains("if: needs.meta.outputs.program == 'all'"));
    // Published when signed, and else the notes say why there is none.
    let publish = job("publish");
    let (_, signed) = publish
        .split_once("if [ \"$SIGNED\" = true ]; then")
        .unwrap();
    let (signed, unsigned) = signed.split_once("else").unwrap();
    assert!(signed.contains("dist/paapeos-android-tv-$VERSION.apk"));
    assert!(unsigned.contains("no key to sign it with"));
    for id in ["manifests", "publish"] {
        assert!(job(id).contains(" tv-module,"), "{id}");
    }
}

#[test]
fn a_pull_request_makes_the_television_s_packages_as_a_release_does() {
    const CI: &str = include_str!("../../../.github/workflows/ci.yml");
    const LIVE: &str = include_str!("../../../.github/live/tv/packages.sh");
    assert!(code(CI).contains("bash .github/live/tv/packages.sh"));
    for script in [
        "packaging/tv/build.sh",
        "packaging/android-tv/build.sh",
        "packaging/android/sign.sh",
    ] {
        assert!(LIVE.contains(script), "{script}");
        assert!(WORKFLOW.contains(script), "{script}");
    }
    assert!(!LIVE.contains("secrets."));
}

/// The Android client was handed to its owner before anybody had seen it run.
/// A release calls `ci.yml` and builds nothing until it passed, and there the
/// package that a release makes is walked on a telephone, whatever changed.
#[test]
fn no_release_goes_out_before_its_android_client_was_opened_on_a_telephone() {
    const CI: &str = include_str!("../../../.github/workflows/ci.yml");
    const WALK: &str = include_str!("../../../.github/live/android/phone.sh");
    let checks = jobs(CI);
    let of = |id: &str| {
        let found = checks.iter().find(|(found, _)| found == id);
        code(&found.unwrap_or_else(|| panic!("ci.yml has no job {id}")).1)
    };
    let telephone = of("telephone");
    assert!(telephone.contains("bash .github/live/android/phone.sh"));
    assert!(telephone.contains("name: paapeos-android-release-throwaway-key"));
    assert!(!telephone.contains("continue-on-error"));
    assert!(of("android-release").contains("name: paapeos-android-release-throwaway-key"));
    // Only a pull request, or a branch without one, goes by what it changed.
    assert!(of("changes").contains("telephone=$programs"));
    assert!(code(&job("checks")).contains("uses: ./.github/workflows/ci.yml"));
    // Every other job of a release waits for the checks, or for one that does.
    let release = jobs(WORKFLOW);
    let mut waiting = vec!["checks".to_string()];
    while let Some((id, _)) = release.iter().find(|(id, body)| {
        let needs = body
            .lines()
            .find_map(|line| line.strip_prefix("    needs: ["));
        !waiting.contains(id)
            && needs.is_some_and(|needs| {
                let mut needs = needs.trim_end_matches(']').split(", ");
                needs.any(|need| waiting.iter().any(|waits| waits == need))
            })
    }) {
        waiting.push(id.clone());
    }
    for (id, _) in &release {
        assert!(id == "meta" || waiting.contains(id), "{id} does not wait");
    }
    // The package of a release, and not one that can be debugged.
    assert!(WALK.contains("packaging/android/build.sh"));
    assert!(!WALK.contains("assembleDebug") && !WALK.contains("secrets."));
}

#[test]
fn every_step_of_publishing_knows_what_it_publishes() {
    // What names the files of one kind of release runs for that kind alone.
    for step in steps(&job("publish")) {
        if ["sha256sum", "notes.md", "CHANGELOG.md"]
            .iter()
            .any(|what| step.contains(what))
        {
            assert!(
                step.contains("if: needs.meta.outputs.program == '"),
                "{step}"
            );
        }
    }
}

#[test]
fn the_index_before_may_be_of_either_release_and_of_no_other() {
    let job = index_job();
    assert!(job.contains("[[ \"$tag\" =~ ^(android-)?v[0-9][0-9A-Za-z.-]*$ ]] ||"));
    assert_eq!(job.matches("=~").count(), 1);
    // The client alone needs one, and hands over no app's manifest.
    let missing = job.split_once("[ \"$status\" = 404 ]").unwrap().1;
    let refused = missing.find("[ \"$PROGRAM\" = all ] || {").unwrap();
    assert!(refused < missing.find("exit 0").unwrap());
    assert!(job.contains("if [ \"$PROGRAM\" = all ]; then apps=("));
}

#[test]
fn nothing_takes_the_latest_release_for_one_of_everything() {
    const CI: &str = include_str!("../../../.github/workflows/ci.yml");
    const NEWEST: &str = include_str!("../../../.github/scripts/newest-full-release.sh");
    for workflow in [CI, PAGES] {
        for forbidden in ["releases/latest", "isLatest"] {
            assert!(!workflow.contains(forbidden), "{forbidden}");
        }
        assert!(code(workflow).contains("$(bash .github/scripts/newest-full-release.sh)"));
    }
    assert!(NEWEST.contains("test(\"^v[0-9]\")"));
    // Here only the index is read from it: every release carries the whole.
    let latest: Vec<&str> = WORKFLOW
        .lines()
        .filter(|line| line.contains("/latest"))
        .collect();
    assert_eq!(latest.len(), 1);
    assert!(latest[0].contains("/latest/download/index.json"));
    // Nor does a page that sends a person to the server's files, in any
    // language.
    for page in [
        include_str!("../../../README.md"),
        include_str!("../../../README.es.md"),
        include_str!("../../../README.pt-BR.md"),
        include_str!("../../../site/index.html"),
        include_str!("../../../site/es/index.html"),
        include_str!("../../../site/pt/index.html"),
    ] {
        assert!(page.contains("/paapeos/releases"));
        assert!(!page.contains("releases/latest"));
    }
}
