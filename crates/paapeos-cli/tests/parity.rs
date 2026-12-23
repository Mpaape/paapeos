//! Every route of the server is reachable from the command line, and the
//! documents say so. See `docs/reference/cli-tui-parity.md`.

use clap::CommandFactory;
use paapeos_cli::args::Cli;
use paapeos_cli::parity::{self, Tui};
use paapeos_cli::tui::app::Tab;
use paapeos_core::model::Module;

fn document(name: &str) -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/reference/");
    std::fs::read_to_string(format!("{path}{name}")).expect("the document exists")
}

#[test]
fn every_route_of_the_catalog_has_a_command() {
    let catalog = paapeos_web::routes::catalog();
    for route in &catalog {
        assert!(
            parity::find(route.method, route.path).is_some(),
            "{} {} has no entry in paapeos_cli::parity::ROUTES; add the command that reaches it",
            route.method,
            route.path
        );
    }
    for entry in parity::ROUTES {
        assert!(
            catalog
                .iter()
                .any(|route| route.method == entry.method && route.path == entry.path),
            "{} {} is not in the catalog any more",
            entry.method,
            entry.path
        );
    }
}

#[test]
fn every_command_named_exists() {
    let cli = Cli::command();
    for entry in parity::ROUTES {
        let mut words = entry.cli.split_whitespace();
        let first = words.next().unwrap_or_default();
        if let Some(option) = first.strip_prefix("--") {
            if option.is_empty() {
                continue; // Nothing to reach, such as the stylesheet.
            }
            assert!(
                cli.get_arguments()
                    .any(|arg| arg.get_long() == Some(option)),
                "--{option} is not an option"
            );
        } else {
            let mut command = cli.find_subcommand(first).unwrap_or_else(|| {
                panic!("{first} is not a command ({} {})", entry.method, entry.path)
            });
            let mut words: Vec<&str> = words.take_while(|word| !word.starts_with('-')).collect();
            // `call <tool>` and `actions run <action>` name what the server
            // offers, not a subcommand.
            if first == "call" && !words.is_empty() {
                let tool = words.remove(0);
                assert!(
                    document("mcp.md").contains(&format!("| `{tool}` |")),
                    "{tool} is not a tool of docs/reference/mcp.md"
                );
            }
            if first == "actions" && words.len() > 1 && words[0] == "run" {
                let action = words.remove(1);
                assert!(
                    paapeos_app::actions::catalog::native()
                        .iter()
                        .any(|spec| spec.id == action),
                    "{action} is not an action of the catalog"
                );
            }
            // `pool machines`: every word that is not an option is a
            // subcommand of the one before.
            for word in words {
                command = command.find_subcommand(word).unwrap_or_else(|| {
                    panic!(
                        "{} is not a command ({} {})",
                        entry.cli, entry.method, entry.path
                    )
                });
            }
        }
        if let Tui::Module(slug) = entry.tui {
            assert!(slug == "*" || Tab::from_slug(slug).is_some(), "{slug}");
        }
    }
}

#[test]
fn the_parity_document_lists_every_route() {
    let text = document("cli-tui-parity.md");
    for entry in parity::ROUTES {
        let row = format!("| `{}` | `{}` |", entry.method, entry.path);
        assert!(
            text.contains(&row),
            "docs/reference/cli-tui-parity.md has no row starting {row}"
        );
    }
}

#[test]
fn the_reference_documents_every_command() {
    let text = document("cli.md");
    for command in Cli::command().get_subcommands() {
        let heading = format!("### `paapeos {}", command.get_name());
        assert!(
            text.contains(&heading),
            "docs/reference/cli.md has no {heading}"
        );
    }
}

#[test]
fn every_module_is_in_the_terminal_interface() {
    for module in Module::ALL {
        assert!(
            parity::ROUTES
                .iter()
                .any(|entry| entry.tui == Tui::Module(module.slug())),
            "{} has no module in the terminal interface",
            module.slug()
        );
    }
    for tab in Tab::all() {
        assert!(
            parity::ROUTES
                .iter()
                .any(|entry| entry.tui == Tui::Module(tab.slug())),
            "the {} tab reaches no route",
            tab.slug()
        );
    }
}
