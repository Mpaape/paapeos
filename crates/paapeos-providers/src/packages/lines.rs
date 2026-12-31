//! The exact lines a device uses a repository with (ADR 91).
//!
//! Every address was checked when the service was built, and every name and
//! version when its reference was made, so none is more than text to a shell.

use super::Whereabouts;
use paapeos_core::packages::{PackageRef, Step, StepKind, Way, TOKEN_HERE, USER_HERE};

fn way(system: &str, steps: impl IntoIterator<Item = Option<Step>>) -> Way {
    Way {
        system: system.to_string(),
        steps: steps.into_iter().flatten().collect(),
    }
}

/// Docker and Podman, for the images of a registry.
pub(crate) fn images(at: &Whereabouts, package: Option<&PackageRef>) -> Vec<Way> {
    let host = at.public_host();
    let plain_http = at.public.scheme() == "http";
    let get = |program: &str| {
        package.map(|package| {
            // A digest is after an @, a tag after a colon.
            let mark = if package.version().starts_with("sha256:") {
                '@'
            } else {
                ':'
            };
            let (name, version) = (package.name(), package.version());
            Step::run(
                StepKind::Get,
                format!("{program} pull {host}/{name}{mark}{version}"),
            )
        })
    };
    let sign_in = |program: &str| {
        at.signs_in.then(|| {
            Step::run(
                StepKind::SignIn,
                format!("{program} login {host} --username {USER_HERE}"),
            )
        })
    };
    // Both refuse a registry without TLS until they are told of it.
    let docker = plain_http.then(|| {
        let text = format!("{{\n  \"insecure-registries\": [\"{host}\"]\n}}\n");
        Step::write(StepKind::Trust, "/etc/docker/daemon.json", text)
    });
    let podman = plain_http.then(|| {
        let text = format!("[[registry]]\nlocation = \"{host}\"\ninsecure = true\n");
        let file = format!("/etc/containers/registries.conf.d/{}.conf", at.id);
        Step::write(StepKind::Trust, file, text)
    });
    vec![
        way("Docker", [docker, sign_in("docker"), get("docker")]),
        way("Podman", [podman, sign_in("podman"), get("podman")]),
    ]
}

/// The place of a repository of Debian packages: its distribution and its
/// component.
pub(crate) struct Suite<'a> {
    pub(crate) distribution: &'a str,
    pub(crate) component: &'a str,
}

/// APT, for the Debian packages served under `base`, whose key is at
/// `base/repository.key`.
pub(crate) fn debian(
    at: &Whereabouts,
    base: &str,
    suite: &Suite<'_>,
    package: Option<&PackageRef>,
) -> Vec<Way> {
    let id = &at.id;
    let host = at.public_host();
    let key = format!("/etc/apt/keyrings/{id}.asc");
    let user = at.signs_in.then(|| {
        Step::write(
            StepKind::SignIn,
            format!("/etc/apt/auth.conf.d/{id}.conf"),
            format!(
                "machine {}://{host} login {USER_HERE} password {TOKEN_HERE}\n",
                at.public.scheme()
            ),
        )
    });
    let credential = if at.signs_in {
        format!("--user {USER_HERE} ")
    } else {
        String::new()
    };
    let steps = [
        Some(Step::run(
            StepKind::Trust,
            format!("sudo curl -fsSL {credential}-o {key} {base}/repository.key"),
        )),
        user,
        Some(Step::write(
            StepKind::AddSource,
            format!("/etc/apt/sources.list.d/{id}.list"),
            format!(
                "deb [signed-by={key}] {base} {} {}\n",
                suite.distribution, suite.component
            ),
        )),
        Some(Step::run(StepKind::Refresh, "sudo apt update")),
        package.map(|package| {
            Step::run(
                StepKind::Get,
                format!("sudo apt install {}={}", package.name(), package.version()),
            )
        }),
    ];
    vec![way("Debian, Ubuntu", steps)]
}

/// DNF and Zypper, for the RPM packages whose source file is at `repo`.
pub(crate) fn rpm(at: &Whereabouts, repo: &str, package: Option<&PackageRef>) -> Vec<Way> {
    let id = &at.id;
    let credential = if at.signs_in {
        format!("--user {USER_HERE} ")
    } else {
        String::new()
    };
    let add = |folder: &str| {
        Some(Step::run(
            StepKind::AddSource,
            format!("sudo curl -fsSL {credential}-o {folder}/{id}.repo {repo}"),
        ))
    };
    // DNF reads them in the file of the source; Zypper asks for them.
    let user = at.signs_in.then(|| {
        let lines = format!("username={USER_HERE}\\npassword={TOKEN_HERE}\\n");
        Step::run(
            StepKind::SignIn,
            format!("printf '{lines}' | sudo tee -a /etc/yum.repos.d/{id}.repo"),
        )
    });
    let get = |program: &str, between: char| {
        package.map(|package| {
            let (name, version) = (package.name(), package.version());
            Step::run(
                StepKind::Get,
                format!("sudo {program} install {name}{between}{version}"),
            )
        })
    };
    let refresh = |line: &str| Some(Step::run(StepKind::Refresh, line));
    vec![
        way(
            "Fedora, RHEL",
            [
                add("/etc/yum.repos.d"),
                user,
                refresh("sudo dnf makecache"),
                get("dnf", '-'),
            ],
        ),
        way(
            "openSUSE",
            [
                add("/etc/zypp/repos.d"),
                refresh("sudo zypper refresh"),
                get("zypper", '='),
            ],
        ),
    ]
}

/// Chocolatey and the .NET command, for a feed: `chocolatey` and `dotnet` are
/// the addresses each asks.
pub(crate) fn nuget(
    at: &Whereabouts,
    chocolatey: &str,
    dotnet: Option<&str>,
    package: Option<&PackageRef>,
) -> Vec<Way> {
    let id = &at.id;
    let choco_user = if at.signs_in {
        format!(" --user={USER_HERE} --password={TOKEN_HERE}")
    } else {
        String::new()
    };
    let dotnet_user = if at.signs_in {
        format!(" --username {USER_HERE} --password {TOKEN_HERE}")
    } else {
        String::new()
    };
    let mut ways = vec![way(
        "Windows (Chocolatey)",
        [
            Some(Step::run(
                StepKind::AddSource,
                format!("choco source add --name={id} --source={chocolatey}{choco_user}"),
            )),
            package.map(|package| {
                let (name, version) = (package.name(), package.version());
                Step::run(
                    StepKind::Get,
                    format!("choco install {name} --version={version} --source={id}"),
                )
            }),
        ],
    )];
    ways.extend(dotnet.map(|dotnet| {
        way(
            ".NET",
            [
                Some(Step::run(
                    StepKind::AddSource,
                    format!("dotnet nuget add source {dotnet} --name {id}{dotnet_user}"),
                )),
                package.map(|package| {
                    let (name, version) = (package.name(), package.version());
                    Step::run(
                        StepKind::Get,
                        format!("dotnet add package {name} --version {version} --source {id}"),
                    )
                }),
            ],
        )
    }));
    ways
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::packages::Limits;

    fn at(address: &str, signs_in: bool) -> Whereabouts {
        Whereabouts {
            id: "lab".into(),
            asked: "http://inside.example.org".parse().unwrap(),
            public: address.parse().unwrap(),
            signs_in,
            limits: Limits::default(),
        }
    }

    fn texts(way: &Way) -> Vec<&str> {
        way.steps.iter().map(|step| step.text.as_str()).collect()
    }

    #[test]
    fn an_image_is_taken_by_the_address_of_the_devices() {
        let tag: PackageRef = "image:lab/team/site@1.4.2".parse().unwrap();
        let open = images(&at("https://images.example.org", false), Some(&tag));
        assert_eq!(
            texts(&open[0]),
            ["docker pull images.example.org/team/site:1.4.2"]
        );
        let digest = format!("image:lab/team/site@sha256:{}", "0a".repeat(32));
        let digest: PackageRef = digest.parse().unwrap();
        let own = images(&at("http://192.0.2.7:5000", true), Some(&digest));
        let steps = texts(&own[1]);
        assert!(steps[0].contains("location = \"192.0.2.7:5000\""));
        assert_eq!(steps[1], "podman login 192.0.2.7:5000 --username <user>");
        assert!(steps[2].starts_with("podman pull 192.0.2.7:5000/team/site@sha256:0a"));
        assert!(own[1].steps[0].file.is_some(), "a file is said by its path");
    }

    #[test]
    fn a_debian_source_is_signed_and_its_credential_is_filled_in() {
        let suite = Suite {
            distribution: "stable",
            component: "main",
        };
        let base = "https://git.example.org/api/packages/team/debian";
        let place = at("https://git.example.org", true);
        let tool: PackageRef = "deb:lab/tool@1.0-1".parse().unwrap();
        let ways = debian(&place, base, &suite, Some(&tool));
        let steps = texts(&ways[0]);
        assert_eq!(
            steps[2],
            "deb [signed-by=/etc/apt/keyrings/lab.asc] https://git.example.org/api/packages/team/debian stable main\n"
        );
        assert_eq!(steps[4], "sudo apt install tool=1.0-1");
        assert!(ways[0].steps[1].to_fill());
        assert_eq!(
            debian(&at("https://h", false), base, &suite, None)[0]
                .steps
                .len(),
            3
        );
    }

    #[test]
    fn windows_and_rpm_systems_have_their_own() {
        let place = at("https://git.example.org", false);
        let tool: PackageRef = "nupkg:lab/Tool@1.0.0".parse().unwrap();
        let ways = nuget(
            &place,
            "https://h/nuget",
            Some("https://h/nuget/index.json"),
            Some(&tool),
        );
        assert_eq!(
            texts(&ways[0]),
            [
                "choco source add --name=lab --source=https://h/nuget",
                "choco install Tool --version=1.0.0 --source=lab"
            ]
        );
        assert_eq!(ways.len(), 2);
        let tool: PackageRef = "rpm:lab/tool@1.0-1".parse().unwrap();
        let ways = rpm(&place, "https://h/rpm.repo", Some(&tool));
        assert_eq!(
            texts(&ways[0]),
            [
                "sudo curl -fsSL -o /etc/yum.repos.d/lab.repo https://h/rpm.repo",
                "sudo dnf makecache",
                "sudo dnf install tool-1.0-1"
            ]
        );
        assert_eq!(texts(&ways[1])[2], "sudo zypper install tool=1.0-1");
    }
}
