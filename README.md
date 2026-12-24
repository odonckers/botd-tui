# Pulse

Pulse is a terminal client for [botd](https://botd.sh/). Follow one conversation and review pending requests in Rex or another terminal.

The Blood client is a **source preview** for disposable sessions. Start offline below. For everyday use, keep [your existing client](#return-to-your-existing-client).

## Try it from source

On Linux x86-64, put [Blood 0.0.22](https://github.com/anomalyco/blood/releases/tag/v0.0.22) and Clang 19 on your `PATH`. Use a terminal at least 34 columns wide and 10 rows tall. From the repository root, run

```sh
cd blood
blood pkg fetch
blood build -o ./pulse
./pulse --fixture
```

Look for **FIXTURE** and **Allow file access?** Press **Tab**, then **d**. Check **Deny? Enter confirms** and press **Enter**. The request now reads **Reviewed**. Press **Ctrl+Q** to quit. The fixture keeps your answer in memory and never contacts botd.

<a id="use"></a>

## Open a live conversation

Use a disposable local daemon with synthetic requests. Pulse opens its local Unix socket directly. See [socket paths and the optional bridge](blood/README.md#select-a-conversation). If you need a test daemon, the [live Linux test](blood/README.md#live-linux-test) starts one and exercises both answers automatically.

From `blood/`, run `./pulse` to open the local `chief` conversation. To open a specific thread, set `THREAD_ID` to its full UUID and run

```sh
./pulse attach --thread "$THREAD_ID"
```

## Review requests

You need operator access to answer. Live requests use numbered choices.

1. When **Pending** appears, press **Tab** to review the first request.
2. Read the summary and each option's label and ID. Press the number beside your choice (**1** or **2**).
3. Check the label and ID again under **Confirm**. Press **Enter** once to send or **Esc** to go back without sending.

If Pulse shows **Read only** or **Review in botui**, leave the request pending. Quit with **Ctrl+Q**. If you attached by UUID, inspect the same thread in Rust BotUI with `botui attach --thread "$THREAD_ID"` against the same daemon.

[Live keyboard controls](blood/README.md#keyboard) explain which requests Pulse can display safely.

<a id="reconnecting"></a>

If you see **Outcome unknown**, **do not resend**. Save the command ID, thread UUID and server name. [Check the daemon history](blood/README.md#if-the-outcome-is-unknown) before taking further action.

<a id="botui"></a>

<a id="daemon-compatibility"></a>

## Return to your existing client

Quit Pulse with **Ctrl+Q**. Return to your usual shell and daemon. The local build leaves your installed commands and BotUI settings in place.

- **Published botd v0.2.0** ships separate `bot` and `botd` commands. Run `bot` to open the terminal. See the [release guide](https://github.com/odonckers/botd/blob/v0.2.0/docs/install.md#start).
- **Rust BotUI** uses the package name `botd-tui`. Run your installed `botui` and press **?** for help. To check this checkout with Rust 1.99.1, run `cargo run --locked --bin botui -- --help` from the repository root.

<a id="conversation"></a>
<a id="conversation-tabs"></a>
<a id="rex-tabs-and-splits"></a>
<a id="commands"></a>
<a id="contacts"></a>
<a id="tool-output"></a>

In BotUI, press **Ctrl+X** then **p** for the Command Center. **Ctrl+T** opens a selection in a tab. In Rex, **Ctrl+R** splits right and **Ctrl+O** splits below. From a conversation, **c** opens contacts and **Ctrl+O** expands tool output.

<a id="configuration"></a>

## BotUI configuration

BotUI reads `$XDG_CONFIG_HOME/botui/config.toml` or `~/.config/botui/config.toml`. All keys are optional. Unknown keys cause an error. Host aliases belong in botd's `[hosts]`. The tools below are examples.

```toml
[tui]
legacy_autostart = false  # true for botd v0.2.0 without a serve subcommand
avatars = "still"         # still, animate or text
rex = "auto"              # auto or off

[tools]                   # optional commands in the thread's directory
diff = "git diff {base} | ydiff -s"
git = "lazygit"
markdown = "leaf --watch {file}"
files = "yazi"
browser = "carbonyl {url}"

[notifications]
events = ["decision", "task_finished", "task_failed"]  # also turn_finished, turn_failed
bell = true
desktop = false
skip_when_visible = true
```

BotUI accepts and ignores the old `[tui]` keys `border` and `panes`.

<a id="develop"></a>

## Contributing

Pulse uses botlib over Wire. The local bridge still uses Rust. botd owns decisions and history. See [connection handling](blood/README.md#ownership-and-recovery) and [remaining work](blood/README.md#remaining-qualification).

<a id="how-botui-uses-botd-client"></a>
<a id="checking-local-startup-on-linux"></a>

BotUI connects through `botd-client` in [src/main.rs](src/main.rs). See the [development checks](AGENTS.md), [Linux startup test](tests/cold_start.py) and [Rex checks](tests/rex-acceptance.md).

## License

[MIT](LICENSE)
