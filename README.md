# botd-tui

`botui`, the terminal client for [botd](https://github.com/odonckers/botd): a focused ratatui front end with vim motions. It is built only on botd's Rust client package, [`botd-client`](https://crates.io/crates/botd-client), so it doubles as an example of writing a front end for botd.

## Use

```sh
botui                     # the default bot, or the picker when there is none
botui attach chief        # a bot's standing thread
botui attach --session 01J   # a session, by id or a unique prefix
botui --host nas          # a daemon from botd's [hosts]
botui --host nas attach helper@home  # exact address on the selected daemon
```

botui starts `botd` from your `PATH` when no daemon answers on the local socket and the host allows autostart. `man botui` lists every option.

## Contacts

Press `c` from a conversation or `Ctrl+B` from the sessions picker. Type to filter the active daemon's public directory. Select a row with the arrows and Enter, or tap it. `Ctrl+B` returns to sessions. Reopening contacts refreshes the list. Cached rows are labeled while it updates. A disconnect clears them and closes any conversation opened through the directory.

For a private bot, type the complete `bot@server` address and press Enter. The server name comes from the authenticated connection. For example, the configuration alias `nas` can connect to a daemon named `home`. The selected host stays fixed. To reach another configured host, start `botui --host NAME`. Inactive aliases stay disconnected.

Private results stay in the conversation. Internal bots are unavailable. An older daemon may show “directory unsupported”. The picker never falls back to administrative inventory. Observers can read. An operator's contact binding and standing thread are checked again before sending. Paired contacts use the client's verified certificate pin and bot ID. Local operator sockets can open transient contacts. No address book is written to disk.

On direct Kitty terminals, supported contacts show a small icon beside their address. Choose `animate` for motion while focused. Unknown icons, reduced motion (`REDUCE_MOTION`), disabled color, SSH, multiplexers and other terminals use initials. Very narrow panes prioritize the address. Only bundled icons are rendered.

## Configuration

botui reads `$XDG_CONFIG_HOME/botui/config.toml` (`~/.config/botui/config.toml` when `XDG_CONFIG_HOME` is not set). Every key is optional, and a key botui does not know is an error. Which daemon to reach is botd's `[hosts]`, in botd's own configuration.

```toml
[tui]
avatars = "still"   # "still", "animate" or "text"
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

`src/main.rs` establishes the connection and `src/runtime/directory.rs` handles contacts. A front end in another language follows the same steps with its own package from [botd-sdk](https://github.com/odonckers/botd-sdk):

1. Pick a host from botd's `[hosts]` with `Host::pick`, and connect with `Client::connect`, naming botd as the autostart command for a socket route.
2. Wait for the first shell snapshot with `client.subscribe_shell()`. Its contents depend on the connection and role. Read contacts with `session_contacts` separately.
3. Subscribe to the thread on screen with `client.subscribe_thread`, which keeps a `ThreadMirror` of it up to date. Paired contacts use `subscribe_contact` and wait for a live mirror.
4. Send what the person does as commands (`thread_command`, `project_command`), each under a fresh `command_id()`.

## Develop

See `AGENTS.md` for the rules and commands. Commits follow Conventional Commits.
