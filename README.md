# botui

The [Pulse terminal preview](blood/README.md) is a separate Blood executable for disposable botd sessions. Keep botui installed for rollback.

`botui` is the terminal client for [botd](https://github.com/odonckers/botd). Follow one conversation, switch sessions with the Command Center and answer pending requests without leaving the terminal.

## Try it from source

From this checkout with Rust 1.99.1, check the available commands without connecting to a daemon.

```sh
cargo run --locked --bin botui -- --help
```

[Install botd](https://botd.sh/install) for a live session. Run `cargo run --locked --bin botui` from this checkout or use the following commands with `botui` on your `PATH`. Press `?` for keyboard help. Use a unique ID prefix from [`botd sessions`](https://botd.sh/commands#botd-sessions) when attaching to a session.

## Use

```sh
botui                     # the default bot, or the Command Center when there is none
botui attach chief        # a bot's standing thread
botui attach --session 019ac42e  # replace with a session ID or unique prefix
botui --host nas          # a daemon from botd's [hosts]
botui --host nas attach helper@home  # exact address on the selected daemon
```

## Daemon compatibility

This checkout pins [botd-client](https://github.com/odonckers/botd/tree/main/crates/botd-client) in [Cargo.toml](./Cargo.toml). Directory support depends on the [connected daemon](https://botd.sh/specs/wire/contacts).

`botui` starts `botd serve` from your `PATH` when no daemon answers on the local socket and the host allows autostart. If you installed the split v0.2.0 release (separate `bot` and `botd` commands), set `legacy_autostart = true` under `[tui]` to start `botd` without arguments. Already running daemons need no setting. `man botui` lists every option.

## Reconnecting

During a connection loss, botui hides cached conversations and waits for live data before sending messages or approvals. A reconnect to the same server, log and role keeps unsent drafts in memory and keeps pending approvals locked. Press Enter yourself to send a draft. A queued key or tap cannot answer a replacement approval. If you see “Input ignored”, check the current session and its pending request. The client discards the stale input and never replays it. An earlier error stays visible until you dismiss it. If a send is unconfirmed, botui leaves the message out of the composer because the server may already have committed it. Check the conversation before sending the same text again.

If the server name, log ID or role changes, or a subscription is refused, botui clears its terminal resume record and closes the view. Reopen botui to select a conversation. Closing discards unsent drafts. Botui never saves them to disk or forwards them to another connection automatically. Check the task history before retrying an interrupted operation.

## Conversation

At 128 columns the Command Center stays on the left. Press `p` in the transcript or `Ctrl+X p` while writing. Type to search, switch grouping with Ctrl+G, cycle filters with Tab, select with arrows and Enter or tap a row. Escape returns to your draft. Counts cover unarchived sessions on this host. Needs you counts open decisions by session, Working counts running sessions, and `?` or `+` indicates missing or partial information.

Before sending a new session’s first message, press **Ctrl+X M** (uppercase M). Type `profile/model` and press Enter, or tap **Use for this session**. The draft shows the selected model. To use the project default again, open the picker and press Enter with the field empty. Esc cancels. Only an operator can choose a model. A different profile or model starts without the default model’s options. The harness decides which models it can run.

Tasks appear in a list on the right at 80 columns. The composer uses the terminal’s black and white palette entries and drops its extra padding on short screens. Use `t` or `Ctrl+X t` to toggle them, or `Ctrl+X l` to focus them at any width. Prompt times are UTC creation times from UUIDv7 item IDs. Other IDs show `--:--`. Replies have no separate timestamp. Small screens stack the byline above the message.

Legacy `[tui]` keys `border` and `panes` are accepted and ignored. No file is rewritten. Set `NO_COLOR=1` for monochrome output and ASCII dividers.

## Conversation tabs

In a standard terminal, press **Ctrl+X p** to open the Command Center. Search for an existing bot or worker and press **Ctrl+T**. The current conversation stays in its own tab. Select an already open thread to return to it. Each draft stays in memory with its thread.

Use **Ctrl+X [** and **Ctrl+X ]** to move between tabs, or click a title. **Ctrl+X c** closes the current tab when another is available. Its task keeps running. A `*` marks running work and `!` marks an open decision. Only the visible thread subscribes to its transcript. The shell supplies the other tabs’ status. Tabs belong to the current connection and are never saved to disk.

## Rex tabs and splits

Start `botui --host nas attach chief` inside [Rex](https://www.superlogical.com/rex/docs/what-is-rex), replacing the host alias and bot name with yours. Keep `botui` on the Rex server’s login PATH. In the Command Center, highlight an existing conversation with the arrows. Use **Ctrl+T** for each bot you want in its own tab. Highlight a worker to follow its progress beside the standing conversation.

| Key | Rex placement |
| --- | --- |
| Enter | Current viewer |
| Ctrl+T | New tab in this Rex session |
| Ctrl+R | Split to the right of this viewer |
| Ctrl+O | Split below this viewer |

These shortcuts use the selected host and full thread ID. They never send a message or create a botd session. The original viewer keeps its draft. New tabs label their window. Splits label only their own block and keep their own status and resume records. A bot rename cannot redirect a restored thread. A deleted thread may no longer be attachable.

For a paired operator, `botui --host nas attach --thread "$THREAD_ID"` requests the host’s management inventory to find bot-owned workers and follow task decisions. Use a daemon that supports `subscribe_management`. If the request fails, botui stops. Observers keep the general view. For a standalone session use `attach --session "$SESSION_ID"`. Tab, split and resume commands preserve that distinction. Opening a bot by name uses the contact directory.

The [Rex CLI](https://www.superlogical.com/rex/docs/reference/cli) receives the full block ID Rex supplies in `REX_BLOCK`. Configured tools also split to the right of that block. Without a full block ID or with `rex = "off"`, the placement shortcuts open the selection here. If the CLI reports an error, the original conversation stays open. To restore a thread after a server restart, Rex must support the [Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume). An explicit quit clears the restore command.

## Commands

Press Ctrl+X for the focused pane’s shortcuts. Use a listed key or tap a row. Escape or an unbound key dismisses the menu. Existing directional keys still move focus. Ctrl+X Home and Ctrl+X End jump to the first and last rows of a conversation or Tasks. In a conversation, Ctrl+X o inspects omitted output and Ctrl+X Ctrl+O toggles available output.

Type `/` in an empty composer. Search by action, alias or description, move with Up and Down, choose with Enter or cancel with Escape. Use Ctrl+V to keep a literal slash or command as text. Paths with a second slash, ordinary prose, pasted text and URLs remain messages. Press `P` from a conversation for commands without disturbing a draft.

- `/local:help` (also `/keys`), `/sessions`, `/tasks`, `/contacts`, scrolling, focus, output and quit use existing client actions. `/keys:` includes context-specific bindings. **Key only** entries explain where to use them, including Vim edits.
- `/daemon:interrupt` (also `/stop`) needs a live operator turn and a second Enter. Sending a message, starting a session, answering a decision and fetching omitted output stay in their existing composer, request or item controls. Search for their keys there with `/daemon:`.
- `/tools:` offers configured local viewers where available. Confirm before launch. The pinned protocol has no negotiated harness command catalog. No shell or management commands are inferred from provider names.

## Contacts

Press `c` from a conversation or `Ctrl+B` from the Command Center. Type to filter the active daemon's public directory. Choose a row with the arrows. **Enter** or a tap opens it for reading. **Tab** opens it ready to type, including for an exact address. Wait for `INSERT` before typing. An open request keeps the focus on the conversation. Only operators get the write shortcut. `Ctrl+B` returns to sessions. Reopening contacts refreshes the list. Cached rows are labeled while it updates. A disconnect clears them and closes any conversation opened through the directory.

For a private bot, type the complete `bot@server` address and press Enter. The server name comes from the authenticated connection. For example, the configuration alias `nas` can connect to a daemon named `home`. The selected host stays fixed. To reach another configured host, start `botui --host NAME`. Inactive aliases stay disconnected.

Private results stay in the conversation. Internal bots are unavailable. An older daemon may show “directory unsupported”. The picker never falls back to administrative inventory. Observers can read. An operator's contact binding and standing thread are checked again before sending. Paired contacts use the client's verified certificate pin and bot ID. Local operator sockets can open transient contacts. No address book is written to disk.

On direct Kitty terminals, supported contacts show a small icon beside their address. Choose `animate` for motion while focused. Unknown icons, reduced motion (`REDUCE_MOTION`), disabled color, SSH, multiplexers and other terminals use initials. Very narrow panes prioritize the address. Only bundled icons are rendered.

## Review requests

With the conversation focused and a request open, press `v` or tap **review** to read the request from the beginning. Use `j`, `k`, the arrow keys or the mouse wheel to scroll. Use `gg` for the first row and `G` for the end. The title shows your position. Number keys cannot answer while you review. Press Escape, `q` or `v` to return and choose an answer. The view closes when the request ends or the connection loses its live data.

A bot can also ask for approval before taking a step. Focus **Tasks** with <kbd>Ctrl+X</kbd> then <kbd>l</kbd>. Select the pending approval with Enter or tap its row. Read the tool name and scroll through the full question. Press <kbd>a</kbd> to select approval or <kbd>d</kbd> to select denial. Check the choice at the bottom of the review, then press Enter or tap **confirm**. Esc closes the review without sending. Observers can read only.

A changed request or connection closes the review. Resizing clears the selection. If the result is unconfirmed, check the history before taking further action. The client keeps that decision locked while it remains open. The daemon enforces its own authorization rules.

## Tool output

With the conversation focused, press `Ctrl+O` or tap **output** to expand the available command and tool text. Use `j` and `k` to scroll. Press `Ctrl+O` again or tap **fold** to return to two-row previews. Commands show the end of the log and other tools show the beginning. “Output omitted” means the server left the body out of the current view. Expanding the conversation does not fetch it.

Tap **output omitted** under a command or tool to inspect that item. Press `o` or tap **omitted** in the options bar to inspect the newest one. Use `[` and `]` to move between older and newer items. Only **fetch** or Enter requests the selected body. Use **retry** or Enter after an error. Scroll with `j`, `k`, `gg`, `G` or the wheel. Esc closes the details. Changing items or closing the view discards the text.

The view shows up to 16 KiB of command text, tool strings or text blocks. The server may omit a result entirely or refuse a body too large for one frame. The view needs a live thread and a connection with read access.

## Configuration

botui reads `$XDG_CONFIG_HOME/botui/config.toml` (`~/.config/botui/config.toml` when `XDG_CONFIG_HOME` is not set). Every key is optional, and a key botui does not know is an error. Which daemon to reach is botd's `[hosts]`, in botd's own configuration.

```toml
[tui]
legacy_autostart = false  # true only for the split v0.2.0 release
avatars = "still"   # "still", "animate" or "text"
rex = "auto"        # "auto" uses a full Rex block ID. "off" disables Rex integration.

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

`src/main.rs` establishes the connection and `src/runtime/directory.rs` handles contacts. See [Write a front end](https://botd.sh/protocols/front-end) for the protocol. A front end in another language follows the same steps with its own package from [botlib](https://github.com/odonckers/botlib):

1. Pick a host from botd's `[hosts]` with `Host::pick`, and connect with `Client::connect`, naming botd as the autostart command for a socket route.
2. Wait for the first shell snapshot with `client.subscribe_shell()` or, for operator thread attachment, `client.subscribe_management()`. Keep the same subscription for live updates. Its contents depend on the connection and role. Read contacts with `session_contacts` separately.
3. Subscribe to the thread on screen with `client.subscribe_thread`, which keeps a `ThreadMirror` of it up to date. Paired contacts use `subscribe_contact` and wait for a live mirror.
4. Send what the person does as commands (`thread_command`, `project_command`), each under a fresh `command_id()`.

<a id="develop"></a>

## Contributing

See [AGENTS.md](./AGENTS.md) for the development workflow and checks. Commits follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

### Checking local startup on Linux

The Linux test suite uses Python 3's standard library to run botui in a disposable pseudo-terminal against a failing launcher. To exercise a real daemon too, build botui with `cargo build --locked`, put PostgreSQL 16 or newer tools (including `initdb`) on `PATH` and run as a non-root user.

```sh
python3 tests/cold_start.py target/debug/botui /path/to/current/botd
python3 tests/cold_start.py target/debug/botui /path/to/v0.2.0/botd --legacy
```

Each run uses a temporary home and XDG directories, opens the Command Center twice, checks for one launch and stops its own daemon.

For checks inside an existing Rex terminal, see [Rex pane acceptance](tests/rex-acceptance.md).

## License

[MIT](./LICENSE).
