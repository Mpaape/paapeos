//! The smallest paapeOS front end: what a phone, desktop or terminal app
//! does, in text. Start from it to build one (see
//! `docs/how-to/build-a-client-app.md`).
//!
//! ```sh
//! cargo run -p paapeos-client --example shell -- http://192.0.2.10:8080
//! cargo run -p paapeos-client --example shell -- http://192.0.2.10:8080 pool
//! cargo run -p paapeos-client --example shell -- http://192.0.2.10:8080 pool 2
//! ```
//!
//! 1. Signs in: with `PAAPEOS_TOKEN` when set, otherwise by approving this
//!    device from one already signed in (RFC 8628), which is how an app
//!    signs in without anyone typing a token.
//! 2. Reads the navigation (`/api/v1/sections`).
//! 3. Draws one section's screen as text, numbering everything that can be
//!    pressed: a place a card or cell leads to, a button, a form.
//! 4. With a number, presses it and draws what comes back: a place opens
//!    (`/api/v1/ui/open`), a button or form runs (`/api/v1/commands`).
//!
//! It holds no rule of its own: what to show, in which language, and who
//! may press what are the server's.

use paapeos_client::{Client, ClientConfig, ClientError, DevicePoll};
use paapeos_core::api::commands::CommandAnswer;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Cell, Command, Screen, Target};
use paapeos_core::session::DeviceRefusal;
use std::collections::BTreeMap;
use std::time::Duration;

/// Something on a screen a person can press.
enum Press {
    /// Open the place it leads to.
    Open(Target),
    /// Run a command, with a form's fields.
    Run(Command, BTreeMap<String, String>),
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let url = args
        .next()
        .ok_or("usage: shell <server url> [section] [number to press]")?;
    let section = args.next();
    let number: Option<usize> = args.next().map(|n| n.parse()).transpose()?;

    let client = sign_in(&url).await?;
    let me = client.whoami().await?;
    println!(
        "Signed in to {url} as {} ({})",
        me.name.unwrap_or_default(),
        me.role.unwrap_or_default()
    );

    // The navigation: built-in modules and declared sections, in order.
    let sections = client.sections().await?.sections;
    let Some(section) = section else {
        for section in &sections {
            println!("  {:<12} {}", section.id.to_string(), section.names.en);
        }
        println!("Pass a section's id to open it.");
        return Ok(());
    };
    let chosen = sections
        .iter()
        .find(|s| s.id.to_string() == section)
        .ok_or("no such section")?;
    // A built-in section is a module's screen; a declared one lists the
    // apps placed in it.
    let screen = match chosen.module {
        Some(module) => client.screen(module).await?,
        None => client.section_apps(&section).await?,
    };
    let presses = draw(&screen);

    let Some(number) = number else {
        return Ok(());
    };
    let press = presses
        .into_iter()
        .nth(number.wrapping_sub(1))
        .ok_or("nothing has that number")?;
    match press {
        Press::Open(target) => {
            let opened = client.open(&target).await?;
            println!("-- opened (HTTP {}) --", opened.status);
            draw(&opened.screen);
        }
        Press::Run(command, fields) => {
            let ran = client.run_command(&command, &fields).await?;
            println!("-- answer (HTTP {}) --", ran.status);
            match ran.answer {
                CommandAnswer::Done { target, .. } => {
                    // Done: show the place that shows what changed.
                    draw(&client.open(&target).await?.screen);
                }
                CommandAnswer::Screen { screen } => {
                    draw(&screen);
                }
                _ => println!("An answer this version does not know: show the screen again."),
            }
        }
    }
    Ok(())
}

/// A client signed in with `PAAPEOS_TOKEN`, or by device approval.
async fn sign_in(url: &str) -> Result<Client, Box<dyn std::error::Error>> {
    let config = ClientConfig::new(url)?.with_lang(Lang::En);
    if let Ok(token) = std::env::var("PAAPEOS_TOKEN") {
        return Ok(Client::new(config.with_token(token))?);
    }
    let anonymous = Client::new(config.clone())?;
    let asked = anonymous.device_code("paapeos example shell").await?;
    println!(
        "Approve this device from one already signed in:\n  {}\n  code {}",
        asked.verification_uri_complete, asked.user_code
    );
    let mut wait = asked.interval.max(1);
    loop {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        match anonymous.device_token(&asked.device_code).await? {
            DevicePoll::Approved(credential) => {
                // A real app keeps this in the system's key store (Android
                // Keystore, the desktop's keyring), never in a plain file
                // or a log.
                return Ok(Client::new(config.with_token(credential.access_token))?);
            }
            DevicePoll::Refused(refusal) if refusal.error.keep_polling() => {
                if refusal.error == DeviceRefusal::SlowDown {
                    wait += 5;
                }
            }
            DevicePoll::Refused(refusal) => {
                return Err(Box::new(ClientError::Status {
                    status: 400,
                    message: refusal.error_description,
                }))
            }
        }
    }
}

/// Draws a screen as text and returns what can be pressed, in the order it
/// is numbered. A block or cell this version does not know is skipped, as
/// every front end must, so a newer server never breaks it.
fn draw(screen: &Screen) -> Vec<Press> {
    let mut presses = Vec::new();
    let number = |presses: &mut Vec<Press>, press: Press| {
        presses.push(press);
        presses.len()
    };
    println!("== {} ==", screen.title);
    for block in &screen.blocks {
        match block {
            Block::Hero {
                headline, facts, ..
            } => {
                println!("{headline}");
                for fact in facts {
                    println!("  {}: {}", fact.label, fact.value);
                }
            }
            Block::Table {
                title,
                columns,
                rows,
                ..
            } => {
                println!("-- {title} --");
                let heading: Vec<&str> = columns.iter().map(|c| c.label.as_str()).collect();
                println!("  {}", heading.join(" | "));
                for row in rows {
                    let cells: Vec<String> = row
                        .iter()
                        .map(|cell| match cell {
                            Cell::Command { label, command } => {
                                let n = number(
                                    &mut presses,
                                    Press::Run(command.clone(), BTreeMap::new()),
                                );
                                format!("({n}) {label}")
                            }
                            Cell::Open { text, target } => {
                                let n = number(&mut presses, Press::Open(target.clone()));
                                format!("({n}) {text}")
                            }
                            other => cell_text(other),
                        })
                        .collect();
                    println!("  {}", cells.join(" | "));
                }
            }
            Block::Cards { title, cards, .. } => {
                println!("-- {title} --");
                for card in cards {
                    let place = card
                        .target
                        .clone()
                        .or_else(|| card.module.map(|module| Target::Module { module }));
                    let mark = match place {
                        Some(target) => format!("({}) ", number(&mut presses, Press::Open(target))),
                        None => String::new(),
                    };
                    println!("  {mark}[{}] {}", card.title, card.lines.join(" · "));
                }
            }
            Block::Notice {
                text, detail, code, ..
            } => {
                println!("! {text}");
                for extra in [detail, code].into_iter().flatten() {
                    println!("  {extra}");
                }
            }
            Block::Form {
                title,
                command,
                fields,
                submit,
                error,
                ..
            } => {
                println!("-- {title} --");
                if let Some(error) = error {
                    println!("  ! {error}");
                }
                // A real app asks for each field; this one sends what the
                // form already holds.
                let values: BTreeMap<String, String> = fields
                    .iter()
                    .map(|field| {
                        println!("  {}: {}", field.label, field.value);
                        (field.name.clone(), field.value.clone())
                    })
                    .collect();
                let n = number(&mut presses, Press::Run(command.clone(), values));
                println!("  ({n}) {submit}");
            }
            Block::Log { title, lines, .. } => {
                println!("-- {title} --");
                for line in lines {
                    println!("  {}", line.text);
                }
            }
            _ => {}
        }
    }
    presses
}

fn cell_text(cell: &Cell) -> String {
    match cell {
        Cell::Text { text } | Cell::Code { text } | Cell::Warning { text } => text.clone(),
        Cell::Link { text, .. } | Cell::Open { text, .. } => text.clone(),
        Cell::Command { label, .. } => label.clone(),
        Cell::Status { label, .. } | Cell::Meter { label, .. } | Cell::Trend { label, .. } => {
            label.clone()
        }
        Cell::Tags { tags } => tags.join(", "),
        _ => "—".to_string(),
    }
}
