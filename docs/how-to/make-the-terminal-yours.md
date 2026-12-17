# How to make the terminal yours

paapeOS has no need of a graphical system: an old machine, or one reached
over SSH, has the same interface in its terminal. This sets its colours and
makes the shell around it as pleasant.

## Choose a theme

```sh
paapeos theme                 # every theme, with its colours
paapeos theme use tokyo-night
```

Or open `paapeos tui` and press `t`: each theme shows as you move, `Enter`
keeps it and `Esc` goes back. Add others with the address of their
repository, or [write your own](../reference/terminal-theme.md):

```sh
paapeos theme add https://github.com/someone/omarchy-ash-theme
```

## Set up the shell

```sh
paapeos shell install         # bash or zsh, whichever is yours
```

Open a new terminal. You have:

- a prompt with the directory, the git branch and the code of the last
  error, and the machine's name over SSH;
- the arrows searching the history by what you typed, completion that
  ignores case, a long history;
- the theme's colours in every program;
- [eza](https://eza.rocks), [fzf](https://junegunn.github.io/fzf/),
  [zoxide](https://github.com/ajeetdsouza/zoxide) and
  [bat](https://github.com/sharkdp/bat), each only if it is installed. Your
  system's package manager has them; paapeOS installs nothing.

## Change it

```sh
paapeos shell                      # the settings
paapeos shell set prompt starship  # or paapeos, or none
paapeos shell set tools off        # also: keys, palette
paapeos shell alias k kubectl      # a short name; without a command, forgets it
```

The settings are in the configuration file, so they can be copied to another
machine:

```toml
theme = "tokyo-night"

[shell]
prompt = "starship"
tools = false

[shell.aliases]
k = "kubectl"
```

## Take it out

```sh
paapeos shell uninstall
```

It removes its own block from `.bashrc` or `.zshrc` and leaves the rest as it
was.
