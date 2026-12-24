# Pulse terminal preview

Pulse opens one botd conversation. Use a disposable daemon and synthetic requests during qualification. Keep BotUI installed for rollback.

## Build

With Blood 0.0.22, Clang 19 and Python 3 on Linux, run from the repository root

```sh
cd blood
blood --version
blood pkg fetch
blood check
blood test --engine vm cli_tests.blood
blood test --engine native
blood build -o ./pulse
python3 -B pty_test.py
python3 -B socket_test.py
./pulse --fixture
```

The lock pins six first-party Blood packages and [botlib](https://github.com/odonckers/botlib/tree/912d69bda704a868de87102ac24e81aeb1ff1899/blood). Terminal and tui receive environment and FFI access. Botlib has FFI access for peer checks and socket I/O. The VM runs the CLI tests. A full `blood test --engine vm` refuses the terminal tests because they require native host effects.

## Select a conversation

Run inside Rex with a running test daemon and its matching `botd` on PATH.

```sh
./pulse
./pulse attach chief
./pulse attach --thread "$THREAD_ID"
PULSE_ROUTE=/absolute/path/to/botlib-route ./pulse --host nas attach chief
```

Bare Pulse selects local chief. An omitted bot name selects chief on the selected route. A standalone session has its own thread UUID. Give the full UUID to `attach --thread`. Pulse never substitutes a standing thread for that UUID. Invalid syntax exits 2. Connection, access and terminal errors exit 1. `--fixture` is an explicit offline mode.

Bare Pulse and `--host local` connect to the current user's running botd over Wire v1. Pulse checks the peer UID before sending hello. It uses `$XDG_RUNTIME_DIR/botd/server.sock` when the runtime directory is absolute. Otherwise it uses `$XDG_STATE_HOME/botd/run/server.sock`, defaulting to `$HOME/.local/state/botd/run/server.sock`. A failed socket connection stops the session. Set `PULSE_LOCAL=bridge` explicitly to run the matching `botd bridge` instead.

A nonlocal alias requires the separately built botlib-route executable. Pulse passes `--host` and the alias as separate arguments, without a shell. The route owns endpoint authentication. There is no retry on a different host. Use only disposable loopback routes for tests. The loopback test below covers one explicit SSH route.

### Check daemon compatibility

Bare Pulse needs Wire v1 operator access, `subscribe_management` and thread subscriptions. A build reporting `unknown_method` lacks a requested operation. Check the daemon on the displayed route. Pulse stops without switching hosts. A version string alone cannot establish support. The source revision below supports these subscriptions. The GitHub 0.2.0 archive and a source build can report the same version and expose different commands.

For a temporary PATH installation alongside BotUI, run

```sh
preview=$(mktemp -d)
install -m 755 ./pulse "$preview/pulse"
PATH="$preview:$PATH" command -v pulse
PATH="$preview:$PATH" command -v botui
PATH="$preview:$PATH" pulse --help
```

Quit and run `botui` from the existing installation to roll back. No botd configuration, BotUI files or Rust command names change.

## Named loopback route

Build the [trusted route opener](https://github.com/odonckers/botlib/tree/99174913cb9305a217d04cde9deeed28f6dd8d37/route) separately. In an empty work directory run

```sh
git clone --no-checkout https://github.com/odonckers/botlib.git route-source
cd route-source
git checkout --detach 99174913cb9305a217d04cde9deeed28f6dd8d37
cd route
blood pkg fetch
blood build botroute.main --dev -o ./botlib-route
export PULSE_ROUTE="$PWD/botlib-route"
```

For a Linux integration trial use a disposable non-root SSH client account with a private home and config, a fresh key pair, and a temporary server listening on 127.0.0.1 only. OpenSSH can resolve the home through the account database independently of HOME. Isolate the actual SSH configuration and agent. Map `synthetic.invalid` to 127.0.0.1 and the test port in that isolated SSH config. Restrict the server to the fixed `botd bridge` command against the disposable daemon. Add the following to the isolated botd config.

```toml
[hosts.nas]
routes = [{ kind = "bridge", command = ["ssh", "synthetic.invalid", "botd", "bridge"] }]
autostart = false
```

In the Pulse build directory, run `./pulse --host nas attach chief` before provisioning the test host key. Expect a host error. Pin the generated server public key in the isolated known-hosts file and repeat. Expect `nas / chief`. Check `./pulse --host missing attach chief` fails with no local fallback. Use `./pulse --host nas attach --thread "$THREAD_ID"` for the standalone session.

## Keyboard

| Key | Live action |
| --- | --- |
| Page Up / Page Down | Browse older or newer rows loaded for this thread |
| Esc in history | Return to the latest messages and restore the draft |
| Enter | Submit a nonblank draft once |
| Tab | Review the first pending request |
| 1 or 2, then Enter | Select the displayed option and confirm after its label appears |
| Esc | Leave review without sending |
| Ctrl-K | Interrupt a running or starting turn, otherwise cancel a queued turn |
| Ctrl-Q or Ctrl-C | Restore the terminal and exit |

History keeps the first visible row in place as messages arrive. Only Esc exits history. Page Down at the latest row, resize and refreshed snapshots leave the composer locked. Return to live view before editing, pasting, sending, interrupting or answering. The daemon snapshot limits how far back you can read.

Only short summaries with one or two distinct visible option labels can be answered. Pulse shows the full option ID beside its label in review and repeats it at confirmation. It checks the displayed request ID, option ID, label and client epoch again before sending. Numeric review requires printable ASCII labels and IDs. It refuses leading, trailing or repeated spaces and compares labels without punctuation, spaces or case, grouping 0 with O and 1 with I and L. Duplicate IDs and unsupported, clipped or indistinguishable choices stay read-only. Unknown numbers clear the selection. Tab opens the explanation and Esc returns to the draft. Verify unclear options with the operator before answering. Use BotUI for full details or messages outside the loaded window. Focus loss and resize clear the choice. Bracketed paste only edits the composer. The offline fixture uses A and D for its two synthetic labels. It consumes intents in memory.

At 80 columns tasks move right. Below 34×10 only resize and quit are available. The eye and underline form the terminal mark. On #101316 the #FF6577 small text contrast is 6.55:1 and the #DC1F3A accent is 3.82:1. On white the accent is 4.88:1. Both views start dark and follow terminal background reports. A light report switches to white, #101316 body text and #DC1F3A labels and accents. Monochrome and 16-color views leave the accent to the terminal palette. Use `NO_COLOR=1` for terminal defaults. Review uses reverse video, labels and a separate confirmation. Kitty key-release reporting stays off. See the monochrome request and error snapshot in `workspace_tests.blood`.

## Ownership and recovery

`Command` separates route, bot and exact thread. `Live` holds the draft, review selection and displayed epoch. `botlib.client.resolve` binds a bot through management. `botlib.client.open` subscribes directly to a UUID. The client owns Wire framing, snapshots, gaps, offered option IDs and command results. Pulse generates fresh UUIDv7 identifiers and forwards client bytes through separate pipes. Only botd grants authority, schedules work and records history.

Input requires an existing live thread, operator role, matching epoch, focus and no in-flight or uncertain command. A version-zero stream stays subscribed while awaiting creation. Receipts expire on the next epoch. Tool and command rows put the reported status before the name in both the transcript and activity pane, so a long name cannot clip the status. A failed item alone does not establish that a permission was denied. Cancellation separators are display-only and require interruption or cancellation metadata.

On clean link loss or heartbeat timeout after attachment, Pulse attempts one fresh bridge on the same route. It clears review, verifies the server, log, role and thread, and restores an unsent draft without submitting.

### If the outcome is unknown

Pulse stops sending and reports the command ID, thread UUID and server name. **Do not resend the message, decision or cancellation.** Reconnect to the same authenticated daemon for inspection only. Verify the exact command against its authoritative history, or give the IDs to the daemon operator to verify. A missing message, a vanished request and a matching transcript line are all insufficient evidence. A new process cannot recover an in-memory lock. If the outcome is still uncertain, leave the action alone.

Pulse never automatically replays a command or calls `reconciled`. This client has no independent command-result lookup. It requires a live, existing, operator-writable thread, the displayed epoch and empty `inflight` and `unknown` IDs before any command.

## Mac arm64 and Rex

Use the Blood 0.0.22 macOS arm64 distribution, Xcode command line tools, Python 3.11+, Homebrew PostgreSQL 17 and the source build of botd below. The published botd 0.2.0 binary lacks both `serve` and `bridge`. From the repository root in Rex, run

```sh
cd blood
uname -m
blood --version
blood pkg fetch && blood check
blood test --engine vm history_tests.blood
blood test --engine native && blood build -o ./pulse
TMPDIR=/tmp python3 -B socket_test.py
./pulse --fixture
```

Press Tab, d and Enter. Check for Reviewed. Press Ctrl-Q and check that the shell echoes normally. For the live test, use a short temporary path for Unix sockets. Run in `blood/` with Cargo available to build the test daemon.

```sh
tools=$(mktemp -d)
cargo install --git https://github.com/odonckers/botd --rev f0bc20bdfbe795d1fd988acab8b53ae98baa9f4c --locked --debug --bin botd --root "$tools" botd
TMPDIR=/tmp PATH="$tools/bin:$(brew --prefix postgresql@17)/bin:$PATH" python3 -B live_pty_test.py
```

The Mac run omits the Linux pidfd fault injections. Check the terminal result and retain any failure logs. The automated test uses a private home and a synthetic peer.

### Daemon capabilities

Bare Pulse requires an operator hello, `subscribe_management` and a thread subscription. The selected endpoint must support these operations. An `unknown_method` reply means a requested operation is missing. Check the build on that route. The version number alone does not identify supported methods.

## Live Linux test

Use a non-root account, PostgreSQL 17 tools, procps, Python 3.11+ and the pinned daemon. Run in `blood/` after building Pulse.

```sh
tools=$(mktemp -d)
cargo install --git https://github.com/odonckers/botd.git --rev f0bc20bdfbe795d1fd988acab8b53ae98baa9f4c --locked --debug --bin botd --root "$tools" botd
PATH="$tools/bin:$(pg_config --bindir):$PATH" python3 -B live_pty_test.py
```

The test runs real botd, managed PostgreSQL, a synthetic ACP peer and Pulse in an isolated home. It reconnects chief after terminating only Pulse's bridge, verifies an unsent draft, opens a separate session, compares pending decisions with `botd decide`, approves, interrupts, resizes, submits once, denies and interrupts again. It also withholds a reply and tests bridge loss, Ctrl-Q and Ctrl-C separately. It checks that Pulse exits nonzero with the command ID and recovery guidance and verifies that no second prompt reached the peer. A final request has labels differing only by a trailing space. The test confirms that 2 and Enter leave it pending and create no extra message. It checks event counts and terminal restoration.

## Remaining qualification

- Exercise live revocation, a committed change with a lost reply and queued cancellation on a disposable host. The Linux trials cover loopback SSH, host-key rejection and a bridge killed while awaiting a reply. Independently qualify a Blood transport for identity, TLS, credentials, heartbeats and cleanup before retiring Rust.
- In Rex, test a mid-stream interrupt with the Rust harness. Keep the Rust fallback through independent qualification.
- For the [Heme TestLLM read attempt](https://github.com/odonckers/heme/blob/467ea6f6ae58960f142954ec03e92947d70121ba/runner/acp/README.md), follow the pinned worker and daemon setup with `permission_mode = "approval_required"`. In an empty disposable Git project, run the exact recorded prompt.

  ```sh
  botd new --project "$PWD" --model heme/default 'Read value.js, change 1 to 2 and run bun test.js.'
  ```

  Set `THREAD_ID` to the returned UUID. From the Pulse build directory, run `./pulse attach --thread "$THREAD_ID"` in two terminals on the same daemon. Answer once in one terminal and compare both views. Quit and reopen the same thread. For a separate cancellation test, start a fresh session and press Ctrl-K while the approval is pending. This worker only attempts the synthetic read. It never edits the file or runs the test.
- The Linux PTY asserts the dark truecolor bytes, a light OSC 11 response, NO_COLOR and limited-color fallback, cursor visibility, reverse-video selection and a clean next shell line. Check actual display contrast with customized terminal palettes. The terminal text mark is a fallback. There is no approved one-color 16 px asset in this checkout, so artwork comparison remains open.

## Package checks

The GitHub Actions job `blood` verifies the Linux x86-64 Blood 0.0.22 archive against SHA-256 `f2189452575967f00d754e8a9c67dc6a915f9d8e8110b65514dcf52547e20b7b`. It fetches locked packages, checks for lockfile drift, runs both test engines on their supported scopes, lints, builds the executable and runs both PTY probes. It installs the daemon by exact Git revision. No sibling source checkout or installed Pulse binary is required. The existing `rust` job covers BotUI. Branch protection and release configuration are unchanged.
