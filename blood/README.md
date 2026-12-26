# Pulse

## Build and try offline

Use [Blood 0.0.22](https://github.com/anomalyco/blood/releases/tag/v0.0.22) with Xcode command line tools on macOS arm64 or Clang 19 on Linux x86-64. From the repository root, run

```sh
cd blood
blood pkg fetch
blood build -o ./pulse
./pulse --fixture
```

In a terminal at least 34×10, press **Tab**, lowercase **d**, then **Enter** to deny. To approve instead, use lowercase **a** in place of **d**. Check for **Reviewed** and quit with **Ctrl+Q**. The fixture runs entirely in memory.

## Select a conversation

Run botd separately as the same user. In `blood/`, choose one command after clearing any bridge override.

```sh
unset PULSE_LOCAL
./pulse                              # local chief
./pulse attach chief                 # explicit bot name
./pulse attach --thread "$THREAD_ID" # exact session UUID
```

Pulse connects directly to the local Wire v1 socket and checks the peer UID before hello. No botd executable is required on the client's PATH. Use the daemon's XDG settings. Pulse uses the first absolute base directory in this order and stops if the connection fails.

1. `$XDG_RUNTIME_DIR/botd/server.sock`
2. `$XDG_STATE_HOME/botd/run/server.sock`
3. `$HOME/.local/state/botd/run/server.sock`

Bot names require `subscribe_management`. If an older server returns `unknown_method`, use a compatible daemon or attach to a known UUID if thread subscriptions are available. Check operator access before trying to write. Invalid syntax exits 2. Connection or access failures exit 1.

### Switch sessions

Run `./pulse sessions` to list standalone sessions. Set `THREAD_ID` and `SECOND_THREAD_ID` to two listed UUIDs. `--session` also accepts a unique lowercase UUID prefix. Missing or ambiguous IDs stop without opening a bot.

Use the same `--host NAME` before each command on a named route. Each attachment checks the inventory again and binds the selected UUID and project to the same server, log and operator role. Use `--thread` with a full UUID for a worker or a daemon without management subscriptions.

Quit with **Ctrl+Q** between commands. Check each header against the requested UUID before typing.

```sh
./pulse attach --session "$THREAD_ID"
./pulse attach --session "$SECOND_THREAD_ID"
./pulse attach --session "$THREAD_ID"
```

The first session should show its previous history when reopened. Save any unsent draft before quitting. To return to an installed client, quit and run its usual command. The build leaves installed binaries and settings alone.

### Optional routes

`PULSE_LOCAL=bridge ./pulse` explicitly runs `botd bridge` from PATH. For a named host, set `PULSE_ROUTE` to the absolute path of the [botlib route opener](https://github.com/odonckers/botlib/tree/99174913cb9305a217d04cde9deeed28f6dd8d37/route) and run `./pulse --host nas attach chief`. The opener authenticates the endpoint. Pulse never falls back to a different host.

## Keyboard

| Key | Live action |
| --- | --- |
| Page Up / Page Down | Browse older or newer rows loaded for this thread |
| Esc in history | Return to the latest messages and restore the draft |
| Enter | Submit a nonblank draft once when **Enter send** is visible |
| Esc when paused | Resume editing the saved draft |
| Tab | Review the first pending request |
| 1 or 2, then Enter | Select the displayed option and confirm after its label appears |
| Esc | Leave review without sending |
| Ctrl-K | Interrupt a running or starting turn, otherwise cancel a queued turn |
| Ctrl-Q or Ctrl-C | Restore the terminal and exit |

If a review closes unexpectedly, Pulse pauses input. A decision, cancellation or reconnect also pauses an existing draft. While **Paused** is visible, typing, paste and Enter leave the draft unchanged. Press **Esc**, wait for **Enter send**, then check the thread and text before sending.

History keeps the first visible row in place as messages arrive. Only Esc exits history. Page Down at the latest row, resize and refreshed snapshots leave the composer locked. Return to live view before editing, pasting, sending, interrupting or answering. The daemon snapshot limits how far back you can read.

Only short summaries with one or two distinct visible option labels can be answered. Pulse shows the full option ID beside its label in review and repeats it at confirmation. It checks the displayed request ID, option ID, label and client epoch again before sending. Numeric review requires printable ASCII labels and IDs. It refuses leading, trailing or repeated spaces and compares labels without punctuation, spaces or case, grouping 0 with O and 1 with I and L. Duplicate IDs and unsupported, clipped or indistinguishable choices stay read-only. Unknown numbers clear the selection. Tab opens the explanation and Esc returns to the draft. Verify unclear options with the operator before answering. Use BotUI for full details or messages outside the loaded window. Focus loss and resize clear the choice. Bracketed paste only edits the composer.

Use `NO_COLOR=1` for terminal defaults. Below 34×10 only resize and quit are available.

## Ownership and recovery

botd owns history and permissions. Pulse checks the displayed thread and epoch before sending. It allows one command at a time.

After a clean disconnect or heartbeat timeout with no uncertain command, Pulse tries once to reconnect on the same route. It clears the review selection and checks the server, log, role and thread before restoring an unsent draft. If the socket is unavailable, Pulse exits. Restart it after the daemon is ready.

### If the outcome is unknown

Pulse stops sending and reports the command ID, thread UUID and server name. **Do not resend the message, decision or cancellation.** Reconnect to the same authenticated daemon for inspection only. Verify the exact command against its authoritative history, or give the IDs to the daemon operator to verify. A missing message, a vanished request and a matching transcript line are all insufficient evidence. A new process cannot recover an in-memory lock. If the outcome is still uncertain, leave the action alone.

## Checks

From `blood/` with Python 3.11+ and the native executable built, run

```sh
blood check
blood test --engine vm cli_tests.blood
blood test --engine native
blood lint
python3 -B pty_test.py
TMPDIR=/tmp python3 -B socket_test.py
python3 -B visual/test_screen.py
python3 -B visual/verify.py
```

The [visual checks](visual/README.md) replay terminal output. The socket test checks the direct handshake, an older daemon, a partial frame timeout and a missing route.

For a local Blood daemon, follow [botd's isolated setup](https://github.com/odonckers/botd/blob/43758fcf97404e7fe8e958463126f36d977812bd/blood/daemon/README.md). Use a running instance with an existing synthetic session for the UUID check above. This daemon can queue a message and record **Ctrl+K** cancellation. It has no harness to generate approval requests.

<a id="live-linux-test"></a>

### Live approval test

Use the CI fixture for synthetic approvals, denial and running-turn interruption. It needs Cargo, PostgreSQL 17 tools and a non-root account. On macOS put the Homebrew PostgreSQL 17 bin directory first on PATH. Linux also needs procps for the bridge fault tests.

```sh
tools=$(mktemp -d)
cargo install --git https://github.com/odonckers/botd.git --rev f0bc20bdfbe795d1fd988acab8b53ae98baa9f4c --locked --debug --bin botd --root "$tools" botd
TMPDIR=/tmp PATH="$tools/bin:$(pg_config --bindir):$PATH" python3 -B live_pty_test.py
```

The test starts a private Rust daemon and synthetic ACP peer. It attaches directly by UUID for decisions. Linux also exercises loss of the optional bridge with a draft and with an outstanding command.
