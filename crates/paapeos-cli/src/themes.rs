//! Colour themes of the terminal: the built-in ones, the person's own, and
//! `paapeos theme`.
//!
//! A theme is a `colors.toml` ([`Palette`]). Built-in ones are compiled in
//! (see `themes/README.md`); a person's own are files under `themes/` beside
//! the configuration file, where `paapeos theme add` puts them. The theme in
//! use is the `theme` key of that file.

use crate::args::ThemeCommand;
use crate::config::{self, Settings};
use crate::{CliError, Texts};
use paapeos_core::presentation::palette::{Palette, Rgb, MAX_THEME_BYTES};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The name of paapeOS's own look, which is no file.
pub const DEFAULT: &str = "paapeos";

macro_rules! omarchy {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../themes/omarchy/", $name, ".toml")),
        )
    };
}

/// The built-in themes.
const BUILT_IN: &[(&str, &str)] = &[
    ("cyberpunk", include_str!("../themes/cyberpunk.toml")),
    omarchy!("anduril-bluechip"),
    omarchy!("catppuccin"),
    omarchy!("catppuccin-latte"),
    omarchy!("ethereal"),
    omarchy!("everforest"),
    omarchy!("flexoki-light"),
    omarchy!("gruvbox"),
    omarchy!("hackerman"),
    omarchy!("jade-horse"),
    omarchy!("kanagawa"),
    omarchy!("last-horizon"),
    omarchy!("lumon"),
    omarchy!("lupine"),
    omarchy!("matte-black"),
    omarchy!("miasma"),
    omarchy!("nord"),
    omarchy!("retro-82"),
    omarchy!("ristretto"),
    omarchy!("rose-pine"),
    omarchy!("solitude"),
    omarchy!("starship"),
    omarchy!("tokyo-night"),
    omarchy!("vantablack"),
    omarchy!("white"),
];

/// How many colours this terminal shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// The sixteen, as the terminal has them.
    Basic,
    /// The Linux console (a screen with no graphical system): sixteen, which
    /// a program may redefine, so a theme shows with its own colours.
    Console,
    /// 256 fixed colours.
    Indexed,
    /// Any colour.
    True,
}

impl Depth {
    /// What the environment says.
    #[must_use]
    pub fn detect() -> Depth {
        let get = |name: &str| std::env::var(name).unwrap_or_default();
        Depth::of(
            &get("TERM"),
            &get("COLORTERM"),
            !get("WT_SESSION").is_empty(),
        )
    }

    /// The pure part of [`Depth::detect`].
    #[must_use]
    pub fn of(term: &str, colorterm: &str, windows_terminal: bool) -> Depth {
        if term == "linux" {
            Depth::Console
        } else if windows_terminal || matches!(colorterm, "truecolor" | "24bit") {
            Depth::True
        } else if term.contains("256color") {
            Depth::Indexed
        } else if term.contains("direct") || term.contains("kitty") || term.contains("ghostty") {
            Depth::True
        } else {
            Depth::Basic
        }
    }
}

/// The escape sequences that give a terminal the sixteen colours, the
/// background and the text of a theme, for every program in it.
#[must_use]
pub fn paint_terminal(palette: &Palette, depth: Depth) -> String {
    let bare = |Rgb(r, g, b): Rgb| format!("{r:02x}{g:02x}{b:02x}");
    let mut out = String::new();
    if depth == Depth::Console {
        // Its background is colour 0 and its text colour 7.
        let mut colours = palette.ansi;
        colours[0] = palette.background;
        colours[7] = palette.text();
        colours[8] = palette.muted();
        for (index, colour) in colours.into_iter().enumerate() {
            out.push_str(&format!("\x1b]P{index:x}{}", bare(colour)));
        }
    } else {
        for (index, colour) in palette.ansi.into_iter().enumerate() {
            out.push_str(&format!("\x1b]4;{index};{colour}\x1b\\"));
        }
        for (code, colour) in [
            (10, palette.text()),
            (11, palette.background),
            (12, palette.title()),
        ] {
            out.push_str(&format!("\x1b]{code};{colour}\x1b\\"));
        }
    }
    out
}

/// The sequences that give the terminal its own colours back.
#[must_use]
pub fn restore_terminal(depth: Depth) -> &'static str {
    if depth == Depth::Console {
        "\x1b]R"
    } else {
        "\x1b]104\x1b\\\x1b]110\x1b\\\x1b]111\x1b\\\x1b]112\x1b\\"
    }
}

/// A theme of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its name.
    pub name: String,
    /// Whether it is the person's own file.
    pub own: bool,
    /// Its colours; none for paapeOS's own look.
    pub palette: Option<Palette>,
}

/// Where the person's own themes are: `themes/` beside the configuration.
#[must_use]
pub fn directory(config: &Path) -> PathBuf {
    config.with_file_name("themes")
}

/// Whether a theme may have this name, which is also its file's.
fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// Every theme that can be read: paapeOS's look, then by name. A file of the
/// person's own replaces a built-in theme of the same name.
#[must_use]
pub fn all(directory: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            let name = path.file_stem()?.to_str()?.to_string();
            let is_theme = path.extension()? == "toml" && valid_name(&name) && name != DEFAULT;
            let palette = is_theme.then(|| read(&path).ok()).flatten()?;
            Some(Entry {
                name,
                own: true,
                palette: Some(palette),
            })
        })
        .collect();
    for (name, text) in BUILT_IN {
        if entries.iter().all(|entry| entry.name != *name) {
            entries.push(Entry {
                name: (*name).to_string(),
                own: false,
                palette: Palette::parse(text).ok(),
            });
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries.insert(
        0,
        Entry {
            name: DEFAULT.into(),
            own: false,
            palette: None,
        },
    );
    entries
}

fn read(path: &Path) -> Result<Palette, CliError> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_THEME_BYTES as u64 {
        return Err(CliError::Usage(format!(
            "{}: the theme file is too large",
            path.display()
        )));
    }
    let text = std::fs::read_to_string(path)?;
    Palette::parse(&text).map_err(|e| CliError::Usage(format!("{}: {e}", path.display())))
}

/// The addresses a theme may be at: for a repository on GitHub, the files a
/// theme has at its root; otherwise the address itself.
fn addresses(source: &str) -> Vec<String> {
    let repository = source.strip_prefix("https://github.com/").and_then(|rest| {
        let rest = rest.trim_end_matches('/').trim_end_matches(".git");
        let mut parts = rest.split('/');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(owner), Some(name), None) if !owner.is_empty() && !name.is_empty() => {
                Some(format!("{owner}/{name}"))
            }
            _ => None,
        }
    });
    match repository {
        Some(repository) => ["colors.toml", "alacritty.toml"]
            .iter()
            .map(|file| format!("https://raw.githubusercontent.com/{repository}/HEAD/{file}"))
            .collect(),
        None => vec![source.to_string()],
    }
}

/// A name for a theme, from where it came:
/// `https://github.com/someone/omarchy-ash-theme` is `ash`.
fn name_from(source: &str) -> String {
    let last = source
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let last = last.strip_suffix(".toml").unwrap_or(last).to_lowercase();
    let last = last.strip_prefix("omarchy-").unwrap_or(&last);
    let last = last.strip_suffix("-theme").unwrap_or(last);
    last.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// Reads a theme from the network: HTTPS only, no more than a theme needs.
async fn download(source: &str) -> Result<String, CliError> {
    let failed = |error: &dyn std::fmt::Display| CliError::Usage(format!("{source}: {error}"));
    let http = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| failed(&e))?;
    let mut last = None;
    for address in addresses(source) {
        let mut response = http.get(&address).send().await.map_err(|e| failed(&e))?;
        if !response.status().is_success() {
            last = Some(response.status());
            continue;
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| failed(&e))? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_THEME_BYTES {
                return Err(failed(&"the theme file is too large"));
            }
        }
        return String::from_utf8(body).map_err(|e| failed(&e));
    }
    Err(failed(&last.map_or_else(
        || "nothing there".to_string(),
        |status| status.to_string(),
    )))
}

/// Keeps a theme as a file of the person's own. Returns its name.
async fn add(directory: &Path, source: &str, name: Option<&str>) -> Result<String, CliError> {
    let text = if source.contains("://") {
        download(source).await?
    } else {
        read(Path::new(source))?;
        std::fs::read_to_string(source)?
    };
    Palette::parse(&text).map_err(|e| CliError::Usage(format!("{source}: {e}")))?;
    let name = name.map_or_else(|| name_from(source), str::to_string);
    if !valid_name(&name) || name == DEFAULT {
        return Err(CliError::Usage(format!(
            "{name:?} cannot be a theme's name: lower-case letters, digits, - and _; pass --name"
        )));
    }
    std::fs::create_dir_all(directory)?;
    std::fs::write(directory.join(format!("{name}.toml")), text)?;
    Ok(name)
}

/// Saves the theme in use.
///
/// # Errors
///
/// [`CliError::Config`] when the configuration file cannot be written.
pub fn save(config: &Path, name: &str) -> Result<(), CliError> {
    config::update_file(config, |table| {
        table.insert("theme".into(), name.into());
    })?;
    Ok(())
}

/// The theme in use, by the configuration.
#[must_use]
pub fn current(settings: &Settings) -> &str {
    settings.file.theme.as_deref().unwrap_or(DEFAULT)
}

/// The colours of the theme in use; none for paapeOS's own look, or when the
/// theme is gone.
#[must_use]
pub fn current_palette(settings: &Settings) -> Option<Palette> {
    let name = current(settings);
    all(&directory(&settings.path))
        .into_iter()
        .find(|entry| entry.name == name)?
        .palette
}

/// A few of a theme's colours, as blocks.
fn swatch(palette: &Palette, depth: Depth) -> String {
    let back = |colour: Rgb| match depth {
        Depth::True => format!("\x1b[48;2;{};{};{}m", colour.0, colour.1, colour.2),
        _ => format!("\x1b[48;5;{}m", colour.to_256()),
    };
    let mut out = String::new();
    for colour in [
        palette.background,
        palette.foreground,
        palette.accent,
        palette.error(),
        palette.success(),
        palette.warning(),
        palette.ansi[4],
        palette.ansi[6],
    ] {
        out.push_str(&back(colour));
        out.push_str("  ");
    }
    out.push_str("\x1b[0m");
    out
}

/// Runs `paapeos theme`.
///
/// # Errors
///
/// [`CliError::Usage`] for a theme that does not exist or cannot be read.
pub async fn run(
    command: &ThemeCommand,
    settings: &Settings,
    texts: &Texts,
    out: &mut dyn Write,
) -> Result<(), CliError> {
    let directory = directory(&settings.path);
    let used = |name: &str| texts.fill("cli.theme.used", &[("name", name)]);
    match command {
        ThemeCommand::List => {
            let depth = Depth::detect();
            let current = current(settings);
            let entries = all(&directory);
            if settings.json {
                let list: Vec<_> = entries
                    .iter()
                    .map(|entry| {
                        json!({
                            "name": entry.name,
                            "own": entry.own,
                            "current": entry.name == current,
                            "accent": entry.palette.map(|p| p.accent.to_string()),
                            "background": entry.palette.map(|p| p.background.to_string()),
                        })
                    })
                    .collect();
                writeln!(out, "{:#}", json!(list))?;
                return Ok(());
            }
            let width = entries.iter().map(|e| e.name.len()).max().unwrap_or(0);
            for entry in entries {
                let mark = if entry.name == current { "▸" } else { " " };
                let colours = match entry.palette {
                    Some(palette) if settings.color && depth as u8 >= Depth::Indexed as u8 => {
                        swatch(&palette, depth)
                    }
                    _ => String::new(),
                };
                let line = format!("{mark} {:<width$}  {colours}", entry.name);
                writeln!(out, "{}", line.trim_end())?;
            }
        }
        ThemeCommand::Use { name } => {
            let Some(entry) = all(&directory).into_iter().find(|e| e.name == *name) else {
                return Err(CliError::Usage(
                    texts.fill("cli.theme.unknown", &[("name", name)]),
                ));
            };
            save(&settings.path, name)?;
            // With the shell integration on, this terminal changes now.
            if settings.color && settings.file.shell.palette.unwrap_or(true) && integrated() {
                let depth = Depth::detect();
                match entry.palette {
                    Some(palette) => out.write_all(paint_terminal(&palette, depth).as_bytes())?,
                    None => out.write_all(restore_terminal(depth).as_bytes())?,
                }
            }
            writeln!(out, "{}", used(name))?;
        }
        ThemeCommand::Add { source, name } => {
            let name = add(&directory, source, name.as_deref()).await?;
            writeln!(out, "{}", texts.fill("cli.theme.added", &[("name", &name)]))?;
        }
        ThemeCommand::Remove { name } => {
            let path = directory.join(format!("{name}.toml"));
            if !valid_name(name) || !path.is_file() {
                return Err(CliError::Usage(
                    texts.fill("cli.theme.not_yours", &[("name", name)]),
                ));
            }
            std::fs::remove_file(path)?;
            writeln!(
                out,
                "{}",
                texts.fill("cli.theme.removed", &[("name", name)])
            )?;
        }
    }
    Ok(())
}

/// Whether this runs in a shell that `paapeos shell init` set up.
fn integrated() -> bool {
    std::env::var_os("PAAPEOS_SHELL").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("paapeos-themes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn every_built_in_theme_is_read_and_has_a_valid_name() {
        for (name, text) in BUILT_IN {
            assert!(valid_name(name), "{name}");
            Palette::parse(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let names = all(Path::new("/nonexistent"));
        assert_eq!(names[0].name, DEFAULT);
        assert_eq!(names.len(), BUILT_IN.len() + 1);
    }

    #[test]
    fn a_repository_is_read_at_its_root_and_names_its_theme() {
        let source = "https://github.com/someone/omarchy-ash-theme";
        assert_eq!(
            addresses(source)[0],
            "https://raw.githubusercontent.com/someone/omarchy-ash-theme/HEAD/colors.toml"
        );
        assert_eq!(name_from(source), "ash");
        assert_eq!(name_from("https://example.org/t/Deep_Sea.toml"), "deep-sea");
        assert_eq!(addresses("https://example.org/t.toml").len(), 1);
    }

    #[tokio::test]
    async fn a_theme_of_ones_own_is_added_and_wins_over_a_built_in_one() {
        let dir = scratch("own");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("nord.toml");
        std::fs::write(&file, "background = \"#010203\"\nforeground = \"#ffffff\"").unwrap();
        let themes = dir.join("themes");
        let name = add(&themes, file.to_str().unwrap(), None).await.unwrap();
        assert_eq!(name, "nord");
        let nord: Vec<_> = all(&themes)
            .into_iter()
            .filter(|e| e.name == "nord")
            .collect();
        assert_eq!(nord.len(), 1);
        assert!(nord[0].own);
        assert!(add(&themes, file.to_str().unwrap(), Some("../x"))
            .await
            .is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_depth_comes_from_the_environment() {
        assert_eq!(Depth::of("linux", "truecolor", false), Depth::Console);
        assert_eq!(Depth::of("xterm-256color", "", false), Depth::Indexed);
        assert_eq!(Depth::of("xterm-256color", "truecolor", false), Depth::True);
        assert_eq!(Depth::of("vt100", "", false), Depth::Basic);
    }

    #[test]
    fn the_console_gets_the_colours_of_the_theme() {
        let palette = Palette::parse(BUILT_IN[0].1).unwrap();
        let text = paint_terminal(&palette, Depth::Console);
        assert!(text.starts_with("\x1b]P008070f"));
        assert!(text.contains("\x1b]Pf"));
        assert!(paint_terminal(&palette, Depth::True).contains("\x1b]11;#08070f\x1b\\"));
    }
}
