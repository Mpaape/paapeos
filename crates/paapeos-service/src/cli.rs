//! The `install` and `uninstall` commands as both binaries run them: find
//! the system, plan, print the plan, check the privileges, execute, and
//! end with the documented exit code.

use crate::exec::{execute, Options, Secret};
use crate::facts::{self, Facts};
use crate::layout::{Description, Layout};
use crate::plan::{self, Refusal, Setup, Upgrades};
use std::path::Path;

/// It was done (or, with `--dry-run`, planned).
pub const EXIT_DONE: i32 = 0;
/// A step failed; what this run did was undone, and what was left is said.
pub const EXIT_FAILED: i32 = 1;
/// Refused before changing anything: not root or administrator, no
/// service manager known, a package owns the service, an unsafe directory.
pub const EXIT_REFUSED: i32 = 4;

/// Decides what runs once while installing (the agent's join), from the
/// layout and the facts; may refuse.
pub type DecideSetup<'a> = dyn Fn(&Layout, &Facts) -> Result<Option<Setup>, Refusal> + 'a;

/// What to do.
pub enum Action<'a> {
    /// Install, or upgrade what is installed.
    Install {
        /// Decides what runs once while installing.
        setup: &'a DecideSetup<'a>,
        /// The secrets a setup step may be handed.
        secrets: &'a [Secret<'a>],
        /// Whether the service may upgrade itself.
        upgrades: &'a Upgrades,
        /// Whether it may ask for the system's security updates; `None`
        /// leaves that as it was.
        updates: Option<bool>,
    },
    /// Remove; with `purge`, also the configuration, the data and the
    /// account.
    Uninstall {
        /// `--purge`.
        purge: bool,
    },
}

/// A request from the command line.
pub struct Request<'a> {
    /// The command as a person types it (`paapeos-agent install`).
    pub command: &'a str,
    /// The service.
    pub description: &'a Description,
    /// `--config`, for a service that has a configuration.
    pub config: Option<&'a Path>,
    /// `--dry-run`: print the plan and change nothing.
    pub dry_run: bool,
    /// Lines printed once it is done (what to run next).
    pub after: &'a dyn Fn(&Layout) -> Vec<String>,
}

/// Runs the request and returns the exit code.
#[must_use]
pub fn run(request: &Request<'_>, action: &Action<'_>) -> i32 {
    let system = match facts::system() {
        Ok(system) => system,
        Err(error) => {
            eprintln!("error: {error}; nothing was changed");
            return EXIT_REFUSED;
        }
    };
    let description = request.description;
    let layout = Layout::new(description, &system, request.config);
    let facts = facts::gather(description, &system, &layout);
    let planned = match action {
        Action::Install {
            setup,
            upgrades,
            updates,
            ..
        } => setup(&layout, &facts).and_then(|setup| {
            plan::install(
                description,
                &system,
                &layout,
                &facts,
                setup.as_ref(),
                upgrades,
                *updates,
            )
        }),
        Action::Uninstall { purge } => {
            plan::uninstall(description, &system, &layout, &facts, *purge)
        }
    };
    let plan = match planned {
        Ok(plan) => plan,
        Err(refusal) => {
            eprintln!("error: {refusal}");
            return EXIT_REFUSED;
        }
    };
    let manager = system.manager.map_or("no service manager", |m| m.name());
    if request.dry_run {
        println!(
            "{} would do, with {manager} (dry run, nothing changed):",
            request.command
        );
        print!("{plan}");
        if !facts.admin {
            println!("note: {}", plan::not_admin(request.command, system.os));
        }
        return EXIT_DONE;
    }
    if !facts.admin {
        eprintln!("error: {}", plan::not_admin(request.command, system.os));
        return EXIT_REFUSED;
    }
    if plan.steps.is_empty() {
        print!("{plan}");
        println!("Nothing to do.");
        return EXIT_DONE;
    }
    println!("{}, with {manager}:", request.command);
    print!("{plan}");
    let secrets: &[Secret<'_>] = match action {
        Action::Install { secrets, .. } => secrets,
        Action::Uninstall { .. } => &[],
    };
    let mut out = std::io::stdout();
    match execute(&plan, secrets, Options { set_owners: true }, &mut out) {
        Ok(()) => {
            println!("Done.");
            if matches!(action, Action::Install { .. }) {
                for line in (request.after)(&layout) {
                    println!("{line}");
                }
            }
            EXIT_DONE
        }
        Err(failure) => {
            eprintln!("error: {failure}");
            EXIT_FAILED
        }
    }
}
