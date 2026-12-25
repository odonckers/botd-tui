# Pulse visual checks

Run from `blood/` on Linux with Blood 0.0.22, Clang 19 and Python 3.11+. The first pass uses the native executable, a private home and an empty command search path. It needs no daemon, credentials, sibling sources or third-party Python packages.

```sh
blood pkg fetch
git diff --exit-code -- package.lock
blood check
blood test --engine vm cli_tests.blood
blood test --engine native
blood build -o ./pulse
python3 -B visual/test_screen.py
out=$(mktemp -d)
python3 -B visual/verify.py --html "$out/pulse.html"
```

Open the local HTML to compare the same actions across palettes. Omit `--html` for assertions only. The fixtures are input sequences and visible-cell checks. They replay incremental terminal writes, including erasure, so stale bytes cannot satisfy a label check. The decoder covers the single-cell glyphs and control sequences exercised here. It rejects unsupported controls. Keep captures outside the checkout.

| Fixture | Visible contract |
| --- | --- |
| 34×10 and 96×24 | `[\|_ Pulse`, task and tool, full `Request  Allow file access?`, cursor at the composer |
| Tab, `a` | Entire `Approve? Enter confirms` in reverse video, editor cursor hidden |
| Focus out, `a`, Enter, focus in, Enter, `d` | Old choice cleared. Only the newly selected denial can be confirmed |
| Enter | `Request  Reviewed`, `Fixture: denied`, cursor restored |
| 33×9 | Resize instruction, no actionable request |
| Missing named route at 96×24 | Explicit `Error: set PULSE_ROUTE` on the PTY and exit 1 |

At 97126d8 focus loss left the fixture action row highlighted. Both fixture and live approval review now require an explicit `Inactive` label and no reverse highlight while unfocused. Refocusing must remove that label and leave the old selection disarmed. The narrow transcript may ellipsize. The request and confirmation must stay complete. The fixture consumes actions locally.

The dark and light checks read RGB from the mark and request cells. Light mode responds to a white OSC 11 background report. WCAG relative luminance gives these contrast ratios.

| Ink | Paper | Use | Ratio |
| --- | --- | --- | --- |
| #FF6577 | #101316 | Small labels | 6.55:1 |
| #DC1F3A | #101316 | Short wink | 3.82:1 |
| #DC1F3A | #FFFFFF | Labels and wink | 4.88:1 |

The minimum is 4.5:1 for text and 3:1 for the accent. With `NO_COLOR=1` or a limited `vt100` terminal the fixture must leave colors to the terminal. The gallery illustrates terminal defaults in gray, approximates dim text and outlines the requested cursor. Verify actual cursor, reverse video, font and custom palettes in Rex before release.

## Live pending request

Follow [Live Linux test](../README.md#live-linux-test) for the isolated tool directory, PostgreSQL 17 and Rust botd at `1065fdfe7819180f5057f168448a0711cd7507e4`. With that same `tools` variable run

```sh
PATH="$tools/bin:$(pg_config --bindir):$PATH" python3 -B visual/live.py
```

The driver reuses the disposable daemon and synthetic ACP setup in `live_pty_test.py`. It checks both option labels, their complete IDs, confirmation and focus loss in two PTYs, then checks the request remains pending via `botd decide`. It also checks that an ambiguous request keeps its read-only warning alongside the inactive label. Native tests in `live_tests.blood` cover oversized and ambiguous choices. Run the original live test separately for actual answers and cancellation. Heme, remote authentication and Rex still need independent qualification. Keep the existing Rust rollback until a Blood bridge qualifies for identity, credentials, TLS, reconnect and cleanup.

## Public 16 px reference

The [botd brand guide](https://github.com/odonckers/botd/blob/7be73dd39c2b3cba691a2328e7442b2a773f0b05/BRAND.md) designates the small favicon for 16 logical pixels. Use the original drawing. On Linux with PyGObject, GdkPixbuf and its SVG loader, run

```sh
curl -fsSL https://raw.githubusercontent.com/odonckers/botd/7be73dd39c2b3cba691a2328e7442b2a773f0b05/site/public/favicon.svg -o "$out/favicon.svg"
/usr/bin/python3 -B visual/mark.py "$out/favicon.svg"
```

The probe verifies SHA-256 before rasterizing, checks one black ink and samples the eye, short wink, shared baseline and bottom notch at 50% alpha. This is the daemon service symbol. Pulse uses a terminal text fallback with a red underscore. Compare Pulse against approved client artwork before release. No client drawing is supplied here.

All probes are optional development tools. Omit them to return to the existing test flow. No runtime package or generated gallery ships with Pulse.
