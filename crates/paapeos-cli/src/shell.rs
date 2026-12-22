//! `paapeos shell`: the person's own shell, modern, as settings.
//!
//! `paapeos shell install` adds one block to `.bashrc` or `.zshrc` that
//! evaluates what [`script`] writes; `uninstall` takes it out. Nothing else of
//! the person's files is touched, and what the script does is decided by the
//! `[shell]` section of the configuration at each start. A tool that is not
//! installed is left out. The way it feels follows Omarchy's terminal; the
//! script is paapeOS's own.

use crate::args::{ShellCommand, ShellKind};
use crate::config::{self, Settings};
use crate::themes::{self, Depth};
use crate::{CliError, Texts};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Which prompt the shell has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Prompt {
    /// paapeOS's: where you are, the git branch, the last error. Starts no
    /// program, so it is quick on an old machine.
    #[default]
    Paapeos,
    /// Starship, with your own configuration of it; paapeOS's when it is not
    /// installed.
    Starship,
    /// The one you had.
    None,
}

/// The `[shell]` section of the configuration. Everything is on by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellConfig {
    /// The prompt.
    pub prompt: Option<Prompt>,
    /// Use eza, fzf, zoxide and bat where they are installed.
    pub tools: Option<bool>,
    /// The arrows search the history by what is typed, completion ignores
    /// case, and the history is long and shared.
    pub keys: Option<bool>,
    /// Give the terminal the colours of the theme in use.
    pub palette: Option<bool>,
    /// Short names for commands.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, String>,
}

/// The first line of the block in the shell's file.
const OPEN: &str = "# >>> paapeos shell >>>";
/// Its last line.
const CLOSE: &str = "# <<< paapeos shell <<<";

impl ShellKind {
    fn name(self) -> &'static str {
        match self {
            ShellKind::Bash => "bash",
            ShellKind::Zsh => "zsh",
        }
    }

    /// The shell of the person, by `SHELL`.
    fn detect(texts: &Texts) -> Result<ShellKind, CliError> {
        let shell = std::env::var("SHELL").unwrap_or_default();
        match shell.rsplit('/').next() {
            Some("bash") => Ok(ShellKind::Bash),
            Some("zsh") => Ok(ShellKind::Zsh),
            _ => Err(CliError::Usage(texts.t("cli.shell.which"))),
        }
    }

    /// The file the shell reads when it starts.
    fn file(self) -> Result<PathBuf, CliError> {
        let home = dirs::home_dir().ok_or(config::ConfigError::NoDirectory)?;
        Ok(match self {
            ShellKind::Bash => home.join(".bashrc"),
            ShellKind::Zsh => std::env::var_os("ZDOTDIR")
                .map_or(home, PathBuf::from)
                .join(".zshrc"),
        })
    }
}

/// Text as one word of a shell, whatever it holds.
pub(crate) fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Whether a short name is safe to define.
fn valid_alias(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The branch of the directory, read from git's files without starting git.
const BRANCH: &str = r#"
  __paapeos_branch() {
    local dir=$PWD git head
    __paapeos_git=
    while [[ -n $dir ]]; do
      if [[ -d $dir/.git ]]; then git=$dir/.git
      elif [[ -f $dir/.git ]]; then
        read -r head < "$dir/.git"; git=${head#gitdir: }
        [[ $git == /* ]] || git=$dir/$git
      fi
      if [[ -n $git ]]; then
        [[ -r $git/HEAD ]] && read -r head < "$git/HEAD" || return 0
        case $head in
          'ref: refs/heads/'*) head=${head#ref: refs/heads/} ;;
          *) head=${head:0:7} ;;
        esac
        __paapeos_git=" ${head//[^[:print:]]/}"
        return 0
      fi
      dir=${dir%/*}
    done
  }
"#;

/// The prompt of bash. What comes from outside (the branch) is a variable
/// the prompt names, so bash never runs it.
const BASH_PROMPT: &str = r#"
  __paapeos_prompt() {
    local code=$?
    if (( code )); then __paapeos_code="$code "; else __paapeos_code=; fi
    __paapeos_branch
    return "$code"
  }
  if [[ ${PROMPT_COMMAND[*]} != *__paapeos_prompt* ]]; then
    PROMPT_COMMAND="__paapeos_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
  fi
  PROMPT_DIRTRIM=3
  __paapeos_mark='❯'; [[ $TERM == linux ]] && __paapeos_mark='>'
  __paapeos_host=
  if [[ -n $SSH_CONNECTION || $EUID == 0 ]]; then __paapeos_host='\[\e[90m\]\u@\h '; fi
  PS1="$__paapeos_host"'\[\e[1;34m\]\w\[\e[0;35m\]${__paapeos_git}\n\[\e[1;31m\]${__paapeos_code}\[\e[1;36m\]'"$__paapeos_mark"'\[\e[0m\] '
"#;

/// The prompt of zsh, the same way.
const ZSH_PROMPT: &str = r#"
  setopt prompt_subst
  autoload -Uz add-zsh-hook
  add-zsh-hook precmd __paapeos_branch
  __paapeos_mark='❯'; [[ $TERM == linux ]] && __paapeos_mark='>'
  __paapeos_host=
  if [[ -n $SSH_CONNECTION || $EUID == 0 ]]; then __paapeos_host='%F{8}%n@%m '; fi
  PROMPT="$__paapeos_host"'%B%F{4}%3~%b%F{5}${__paapeos_git//\%/%%}'$'\n''%(?..%B%F{1}%? )%B%F{6}'"$__paapeos_mark"'%b%f '
"#;

/// Keys and history of bash.
const BASH_KEYS: &str = r#"
  bind '"\e[A": history-search-backward'
  bind '"\e[B": history-search-forward'
  bind '"\eOA": history-search-backward'
  bind '"\eOB": history-search-forward'
  bind 'set completion-ignore-case on'
  bind 'set show-all-if-ambiguous on'
  bind 'set colored-stats on'
  bind 'set mark-symlinked-directories on'
  shopt -s histappend checkwinsize
  HISTCONTROL=ignoreboth:erasedups
  (( ${HISTSIZE:-0} < 50000 )) && HISTSIZE=50000
  (( ${HISTFILESIZE:-0} < 100000 )) && HISTFILESIZE=100000
"#;

/// Keys and history of zsh.
const ZSH_KEYS: &str = r#"
  autoload -Uz up-line-or-beginning-search down-line-or-beginning-search compinit
  zle -N up-line-or-beginning-search
  zle -N down-line-or-beginning-search
  bindkey '\e[A' up-line-or-beginning-search
  bindkey '\e[B' down-line-or-beginning-search
  bindkey '\eOA' up-line-or-beginning-search
  bindkey '\eOB' down-line-or-beginning-search
  (( $+functions[compdef] )) || compinit
  zstyle ':completion:*' matcher-list 'm:{a-z}={A-Z}'
  zstyle ':completion:*' menu select
  setopt append_history share_history hist_ignore_all_dups hist_ignore_space
  : "${HISTFILE:=$HOME/.zsh_history}"
  (( HISTSIZE < 50000 )) && HISTSIZE=50000
  (( SAVEHIST < 50000 )) && SAVEHIST=50000
"#;

/// The tools, each only where it is installed. `SHELL_NAME` is replaced.
const TOOLS: &str = r#"
  if command -v eza >/dev/null; then
    alias ls='eza --group-directories-first' ll='eza -l --group-directories-first --git' lt='eza --tree --level=2'
  elif ls --color=auto -d / >/dev/null 2>&1; then
    alias ls='ls --color=auto' ll='ls -lh --color=auto'
  else
    alias ll='ls -lh'
  fi
  alias grep='grep --color=auto' ..='cd ..' ...='cd ../..'
  command -v batcat >/dev/null && ! command -v bat >/dev/null && alias bat=batcat
  export BAT_THEME="${BAT_THEME:-ansi}"
  if command -v fzf >/dev/null; then
    export FZF_DEFAULT_OPTS="${FZF_DEFAULT_OPTS:---height=40% --layout=reverse --border=rounded --color=16}"
    if fzf --SHELL_NAME >/dev/null 2>&1; then eval "$(fzf --SHELL_NAME)"
    elif [[ -r /usr/share/doc/fzf/examples/key-bindings.SHELL_NAME ]]; then
      source /usr/share/doc/fzf/examples/key-bindings.SHELL_NAME
    fi
  fi
"#;

/// The directory changer, which must come after the prompt.
const ZOXIDE: &str =
    "  command -v zoxide >/dev/null && eval \"$(zoxide init --cmd cd SHELL_NAME)\"\n";

/// What the shell evaluates when it starts.
#[must_use]
pub fn script(kind: ShellKind, config: &ShellConfig, painted: bool) -> String {
    let on = |setting: Option<bool>| setting.unwrap_or(true);
    let mut out = String::from(
        "# Written by `paapeos shell init`; change it with `paapeos shell set`.\n\
         if [[ $- == *i* && $TERM != dumb ]]; then\n  export PAAPEOS_SHELL=1\n",
    );
    if on(config.palette) && painted {
        // The colours go back when the shell the terminal started ends.
        out.push_str("  if [[ -t 1 ]]; then\n    command paapeos shell paint\n");
        out.push_str(match kind {
            ShellKind::Bash => "    [[ $SHLVL == 1 && -z $(trap -p EXIT) ]] && trap 'command paapeos shell paint --restore' EXIT\n",
            ShellKind::Zsh => "    __paapeos_exit() { command paapeos shell paint --restore }\n    autoload -Uz add-zsh-hook\n    [[ $SHLVL == 1 ]] && add-zsh-hook zshexit __paapeos_exit\n",
        });
        out.push_str("  fi\n");
    }
    if on(config.keys) {
        out.push_str(match kind {
            ShellKind::Bash => BASH_KEYS,
            ShellKind::Zsh => ZSH_KEYS,
        });
    }
    if on(config.tools) {
        out.push_str(&TOOLS.replace("SHELL_NAME", kind.name()));
    }
    let own = || {
        let prompt = match kind {
            ShellKind::Bash => BASH_PROMPT,
            ShellKind::Zsh => ZSH_PROMPT,
        };
        format!("{BRANCH}{prompt}")
    };
    match config.prompt.unwrap_or_default() {
        Prompt::None => {}
        Prompt::Paapeos => out.push_str(&own()),
        Prompt::Starship => {
            let _ = write!(
                out,
                "  if command -v starship >/dev/null; then\n    eval \"$(starship init {})\"\n  else\n{}  fi\n",
                kind.name(),
                own()
            );
        }
    }
    if on(config.tools) {
        out.push_str(&ZOXIDE.replace("SHELL_NAME", kind.name()));
    }
    for (name, command) in &config.aliases {
        if valid_alias(name) {
            let _ = writeln!(out, "  alias {name}={}", quote(command));
        }
    }
    out.push_str("fi\n");
    out
}

/// A shell's file with the block, or without it.
fn with_block(text: &str, block: Option<&str>) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.lines() {
        match line.trim() {
            // An opening without its end is text of the person's: kept.
            OPEN if text.contains(CLOSE) => inside = true,
            CLOSE if inside => inside = false,
            _ if inside => {}
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if let Some(block) = block {
        let _ = write!(out, "{OPEN}\n{block}\n{CLOSE}\n");
    }
    out
}

/// Changes a shell's file in place, so a link to it stays one.
fn change_file(path: &Path, block: Option<&str>) -> Result<bool, CliError> {
    let before = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(CliError::Io(format!("{}: {error}", path.display()))),
    };
    let after = with_block(&before, block);
    if before == after {
        return Ok(false);
    }
    std::fs::write(path, after).map_err(|e| CliError::Io(format!("{}: {e}", path.display())))?;
    Ok(true)
}

/// Runs `paapeos shell`.
///
/// # Errors
///
/// [`CliError::Usage`] when the shell is not known or a value is not one of
/// the setting's, and any error reading or writing the files.
pub fn run(
    command: &ShellCommand,
    settings: &Settings,
    texts: &Texts,
    out: &mut dyn Write,
) -> Result<(), CliError> {
    let shell = &settings.file.shell;
    match command {
        ShellCommand::Show => {
            let on = |setting: Option<bool>| setting.unwrap_or(true);
            if settings.json {
                let value = serde_json::json!({
                    "theme": themes::current(settings),
                    "prompt": shell.prompt.unwrap_or_default(),
                    "tools": on(shell.tools),
                    "keys": on(shell.keys),
                    "palette": on(shell.palette),
                    "aliases": shell.aliases,
                });
                writeln!(out, "{value:#}")?;
                return Ok(());
            }
            let prompt = toml::Value::try_from(shell.prompt.unwrap_or_default())
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default();
            writeln!(out, "theme    {}", themes::current(settings))?;
            writeln!(out, "prompt   {prompt}")?;
            writeln!(out, "tools    {}", on(shell.tools))?;
            writeln!(out, "keys     {}", on(shell.keys))?;
            writeln!(out, "palette  {}", on(shell.palette))?;
            for (name, command) in &shell.aliases {
                writeln!(out, "alias    {name} = {}", crate::text::clean(command))?;
            }
        }
        ShellCommand::Init { shell: kind } => {
            let painted = themes::current_palette(settings).is_some();
            out.write_all(script(*kind, shell, painted).as_bytes())?;
        }
        ShellCommand::Paint { restore } => {
            // Evaluated by a shell that already checked it has a terminal.
            let depth = Depth::detect();
            if *restore {
                out.write_all(themes::restore_terminal(depth).as_bytes())?;
            } else if let Some(palette) = themes::current_palette(settings) {
                out.write_all(themes::paint_terminal(&palette, depth).as_bytes())?;
            }
            out.flush()?;
        }
        ShellCommand::Install { shell: kind } => {
            let kind = kind.map_or_else(|| ShellKind::detect(texts), Ok)?;
            let path = kind.file()?;
            let block = format!(
                "command -v paapeos >/dev/null && eval \"$(command paapeos shell init {})\"",
                kind.name()
            );
            change_file(&path, Some(&block))?;
            let path = path.display().to_string();
            writeln!(
                out,
                "{}",
                texts.fill("cli.shell.installed", &[("file", &path)])
            )?;
        }
        ShellCommand::Uninstall { shell: kind } => {
            let kind = kind.map_or_else(|| ShellKind::detect(texts), Ok)?;
            let path = kind.file()?;
            let key = if change_file(&path, None)? {
                "cli.shell.uninstalled"
            } else {
                "cli.shell.not_installed"
            };
            let path = path.display().to_string();
            writeln!(out, "{}", texts.fill(key, &[("file", &path)]))?;
        }
        ShellCommand::Set { key, value } => {
            let parsed: toml::Value = match (key.as_str(), value.as_str()) {
                ("prompt", "paapeos" | "starship" | "none") => value.as_str().into(),
                ("tools" | "keys" | "palette", "true" | "on") => true.into(),
                ("tools" | "keys" | "palette", "false" | "off") => false.into(),
                _ => {
                    return Err(CliError::Usage(
                        texts.fill("cli.shell.bad_value", &[("key", key), ("value", value)]),
                    ))
                }
            };
            change_config(settings, |shell| {
                shell.insert(key.clone(), parsed);
            })?;
            writeln!(out, "{}", texts.t("cli.shell.saved"))?;
        }
        ShellCommand::Alias { name, command } => {
            if !valid_alias(name) {
                return Err(CliError::Usage(
                    texts.fill("cli.shell.bad_alias", &[("name", name)]),
                ));
            }
            change_config(settings, |shell| {
                let aliases = shell
                    .entry("aliases")
                    .or_insert_with(|| toml::Table::new().into());
                if let Some(aliases) = aliases.as_table_mut() {
                    match command {
                        Some(command) => {
                            aliases.insert(name.clone(), command.as_str().into());
                        }
                        None => {
                            aliases.remove(name);
                        }
                    }
                }
            })?;
            writeln!(out, "{}", texts.t("cli.shell.saved"))?;
        }
    }
    Ok(())
}

fn change_config(
    settings: &Settings,
    change: impl FnOnce(&mut toml::Table),
) -> Result<(), CliError> {
    config::update_file(&settings.path, |table| {
        let shell = table
            .entry("shell")
            .or_insert_with(|| toml::Table::new().into());
        if let Some(shell) = shell.as_table_mut() {
            change(shell);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_goes_in_once_and_comes_out_whole() {
        let mine = "export A=1\nalias x='y'\n";
        let once = with_block(mine, Some("eval it"));
        assert_eq!(with_block(&once, Some("eval it")), once);
        assert!(once.starts_with(mine));
        assert_eq!(with_block(&once, None), mine);
        let half = format!("a\n{OPEN}\nb\n");
        assert_eq!(with_block(&half, None), half);
    }

    #[test]
    fn a_short_name_is_one_word_whatever_it_holds() {
        let mut config = ShellConfig::default();
        config.aliases.insert("k".into(), "it's $(reboot)".into());
        config.aliases.insert("a;b".into(), "never".into());
        let text = script(ShellKind::Bash, &config, false);
        assert!(text.contains(r"  alias k='it'\''s $(reboot)'"), "{text}");
        assert!(!text.contains("never"));
    }

    #[test]
    fn what_is_off_is_left_out() {
        let config = ShellConfig {
            prompt: Some(Prompt::None),
            tools: Some(false),
            keys: Some(false),
            palette: Some(false),
            aliases: BTreeMap::new(),
        };
        let text = script(ShellKind::Zsh, &config, true);
        for word in ["PROMPT", "eza", "bindkey", "paint"] {
            assert!(!text.contains(word), "{word}");
        }
    }

    /// Runs the script in the real shell, where there is one.
    #[cfg(unix)]
    #[test]
    fn the_shells_accept_the_script() {
        for (kind, program) in [(ShellKind::Bash, "bash"), (ShellKind::Zsh, "zsh")] {
            for prompt in [Prompt::Paapeos, Prompt::Starship] {
                let config = ShellConfig {
                    prompt: Some(prompt),
                    ..ShellConfig::default()
                };
                let Ok(output) = std::process::Command::new(program)
                    .args(["-n", "-c", &script(kind, &config, true)])
                    .output()
                else {
                    continue;
                };
                let errors = String::from_utf8_lossy(&output.stderr).to_string();
                assert!(
                    output.status.success() && errors.is_empty(),
                    "{program}: {errors}"
                );
            }
        }
    }
}
