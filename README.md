# botd-tui

`botui`, the terminal client for [botd](https://github.com/odonckers/botd): a focused ratatui front end with vim motions. It is built only on botd's Rust client package, [`botd-client`](https://crates.io/crates/botd-client), so it doubles as an example of writing a front end for botd.

## Use

```sh
botui                     # the default bot, or the picker when there is none
botui attach chief        # a bot's standing thread
botui attach --session 01J   # a session, by id or a unique prefix
botui --host nas          # a daemon from botd's [hosts]
```

botui starts `botd` from your `PATH` when no daemon answers on the local socket and the host allows autostart. `man botui` lists every option.

## Configuration

botui reads `$XDG_CONFIG_HOME/botui/config.toml` (`~/.config/botui/config.toml` when `XDG_CONFIG_HOME` is not set). Every key is optional, and a key botui does not know is an error. Which daemon to reach is botd's `[hosts]`, in botd's own configuration.

```toml
[tui]
rex = "auto"        # "auto" uses Rex when REX_BLOCK is set; "off" never does
border = "rounded"  # "rounded", "plain", "thick", "double" or "none"
panes = "boxed"     # "boxed", "relaxed" (a space around each box) or "compact"

[tools]             # run in the folder of the thread on screen; unset means no action
diff = "git diff {base} | ydiff -s"
git = "lazygit"
markdown = "leaf --watch {file}"
files = "yazi"
browser = "carbonyl {url}"

[notifications]
events = ["decision", "task_finished", "task_failed"]  # also "turn_finished", "turn_failed"
bell = true
desktop = false            # osascript on macOS, notify-send on Linux
skip_when_visible = true   # tell the server which thread is on screen
```

## How botui uses botd-client

`src/main.rs` is the whole connection, and a front end in another language follows the same steps with its own package from [botd-sdk](https://github.com/odonckers/botd-sdk):

1. Pick a host from botd's `[hosts]` with `Host::pick`, and connect with `Client::connect`, naming botd as the autostart command for a socket route.
2. Wait for the first shell snapshot with `client.subscribe_shell()`. It lists bots, projects and threads.
3. Subscribe to the thread on screen with `client.subscribe_thread`, which keeps a `ThreadMirror` of it up to date.
4. Send what the person does as commands (`thread_command`, `project_command`), each under a fresh `command_id()`.

## Develop

See `AGENTS.md` for the rules and commands. Commits follow Conventional Commits.
