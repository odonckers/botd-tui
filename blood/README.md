# Pulse terminal preview

Run the keyboard workspace with synthetic data. It opens no connection and stores no history. Use BotUI for live work.

## Build and check

From the repository root with Blood 0.0.22, Clang 19 and Python 3 on Linux, run

```sh
cd blood
blood --version
blood pkg fetch
blood check
blood test --engine vm cli_tests.blood
blood test --engine native
blood build -o ./pulse
python3 pty_test.py
./pulse --fixture
```

The manifest selects the compiler and the lock pins six first-party packages. Only the terminal and TUI receive environment and FFI access. The VM runs the CLI cases. A full `blood test --engine vm` refuses the terminal cases because they need native host effects. The PTY script resolves the built binary on a private PATH with a temporary home. It checks truecolor and monochrome, changes 96×24 to 38×12, pastes text, submits, reviews, cancels and compares terminal settings after both exit keys.

## Controls and boundaries

| Key | Fixture effect |
| --- | --- |
| Enter in composer | Submit one nonblank draft to the preview |
| Tab | Switch between composer and request |
| A or D, then Enter | Select approval or denial and confirm once |
| Esc in review | Return without answering |
| Ctrl-K | Request cancellation once |
| Ctrl-Q or Ctrl-C | Exit and restore the terminal |

`Command` separates a host alias, bot name and exact thread UUID. A missing target means the default conversation. These live forms currently exit 1 with a diagnostic. Invalid syntax exits 2. Only an explicit standalone `--fixture` opens the preview.

```sh
./pulse
./pulse --host nas attach chief
./pulse attach --thread "$THREAD_ID"
```

`ThreadView` holds one prompt and reply, task progress, tool detail and a request. `Workspace` owns the editor and review selection. The key handler returns an `Intent`. The preview consumes it in memory. A live adapter must use the shared client for identity, pending options, epoch validation, command outcomes, gaps and reconnection. Pulse has no Wire codec, provider, scheduler or durable decision store.

At 80 columns tasks move right. Below 34×10 only resize and quit are available. Focus loss or resize clears a choice. Bracketed paste edits the composer only. The monochrome snapshot in `workspace_tests.blood` includes an explicit request and error. The terminal mark uses a vertical eye and a short underline. On #101316 the #FF6577 text contrast is 6.55:1 and the #DC1F3A accent is 3.82:1. On white the accent is 4.88:1. The preview uses a dark surface or terminal defaults with `NO_COLOR=1`.

## Qualification still required

- Pin the tested Blood botlib package. Verify default and named hosts, unknown host and revoked access. Check the selected thread before enabling inputs. Show actual request options, clear stale selections and block replay after an uncertain outcome.
- Qualify the temporary trusted transport separately. Verify local routing, authentication, TLS, loss and clean shutdown with disposable configuration. Keep credentials outside the UI. A Blood replacement needs independent verification before retiring that transport.
- Use a disposable daemon with approval required. In Rex, test the Rust harness and Heme separately. Attach the exact session UUID, submit once, compare the pending request with a second client, answer once, interrupt during streaming, reconnect and verify history. Exercise queued cancellation separately. Reopen the same session with `botui attach --session "$SESSION_ID"` or the standing thread with `botui --host nas attach chief`.
- Compare the one-color mark at 16 px against approved artwork. Check the light theme, low-color terminals, selection and cursor in Rex. The PTY tests cover Linux terminal behavior only.

For rollback, quit Pulse and run `botui` from the existing installation. The build stays in this directory and leaves the Rust binary, configuration and command names unchanged.
