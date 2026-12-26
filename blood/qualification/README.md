# Live Pulse qualification

Run this opt-in Linux PTY suite before changing decision handling, reconnect
or cancellation. It drives the native Blood executable and a real Rust botd
with managed PostgreSQL. Only the ACP agent is synthetic. It comes from
`../live_pty_test.py` and never calls a provider or executes tools.

## Reproduce

Start in the Pulse repository root with this directory present. The tested
Pulse base is `9192484e10b50388a19985d01636be475733c848` including #18.
The committed Blood lock selects merged botlib
`94c0cbbfabb359a610f328a9ef1ec4a44d269c53`. Use a non-root Linux user with
a disposable build home, executable /var/tmp, Python 3.12, Blood 0.0.22
(see the checksum in the Pulse CI workflow), Clang 19, Rust 1.99.1, a C
build toolchain, Git and PostgreSQL 17.12 server tools on PATH. Use a
reaping init in containers. The run here used `docker-init -s`.

Stage dependencies first. Only this build step needs package or Git access.
The helper builds as a temporary example in a clean archive of the exact
daemon source. It imports that client's private TCP module for the pinned
TLS stream. Recheck the module and Cargo features when changing the pin.

```sh
set -eu
umask 077
work=$(mktemp -d)
pin=7be73dd39c2b3cba691a2328e7442b2a773f0b05
git clone --no-checkout https://github.com/odonckers/botd.git "$work/source"
mkdir "$work/botd" "$work/ui"
git -C "$work/source" archive "$pin" | tar -x -C "$work/botd"
cp blood/*.blood blood/package.lock "$work/ui/"
(cd "$work/ui" && blood pkg fetch && blood check &&
  blood test --engine vm cli_tests.blood && blood test --engine native &&
  blood build -o ./pulse)
cmp blood/package.lock "$work/ui/package.lock"
client="$work/botd/crates/botd-client"
mkdir -p "$client/examples"
cp blood/qualification/pulse_tls.rs "$client/examples/"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_TARGET_DIR="$work/target"
(cd "$work/botd" && cargo build --locked -p botd --bin botd &&
  cargo build --locked -p botd-client --example pulse_tls --features tokio/io-std)
export PATH="$work/ui:$work/target/debug:$work/target/debug/examples:$PATH"
initdb --version
```

Run in the same shell. With a normal system init omit `docker-init -s --`.
The default runs all eight cases. Pass names to select individual cases.

```sh
docker-init -s -- python3 -B blood/qualification/run.py
docker-init -s -- python3 -B blood/qualification/run.py stale revoke
```

Expect one `PASS <case>` per case and exit 0. An assertion, missing input
or timeout fails the run. Each case creates a private /var/tmp/pulse-qual-*
home, starts its own daemon and stops it before removing the home on normal
exit or test failure. Discard the temporary build directory after testing
and exit the disposable shell. No installation or daemon migration is needed.
For rollback leave the runner off and continue using BotUI.

## Expected observations

| Case | Evidence |
| --- | --- |
| stale, reverse | Hold server frames while a second botd CLI client wins with reject or allow. Submit the opposite answer. Expect one resolution, one matching ACP answer, request_not_open and a fresh snapshot. |
| invalidated | Open a listed session. Deliver the other decision before Enter. Resume with Esc. Pulse sends no command. |
| lost, message | Drop only the matching command response. Verify it accepted one event. Pulse exits 1 with unknown outcome, command ID, thread ID and do-not-resend guidance. Manual attach reaches the commit cursor on the same log with one ACP outcome or prompt and no replay. |
| reconnect | Cut the bridge during confirmation. The draft survives a new snapshot on the same log. Press Esc to resume, review again and reject once. |
| queue | Hold the ACP cancel acknowledgement. Ctrl-K interrupts the active turn, then cancels the distinct queued turn. Four accepted commands, settlement and one prompt after reattach. |
| revoke | Revoke the paired operator during confirmation. One connection closes. Retry and fresh attach get unauthenticated and display access denial. The same request remains pending without an answer. |

The Python fault relay runs only on local `botd bridge` frames. It changes
delivery timing or closes the pipe and never manufactures responses.
Revocation uses a separate test-only Rust route on 127.0.0.1. Rust handles
pairing, certificate pinning and the temporary device credential. The
runner receives only the device ID and denial markers. Replace that route
only after independently qualifying pairing, TLS, credential isolation,
revocation and final error delivery. A replacement daemon must pass these
Wire, persistence and authorization cases independently.

This suite measures terminal output and observed synthetic effects in one
session. It does not qualify Rex rendering, SSH, guest grants, Heme turn
parity, durable retry across process restarts or external tool effects.
Check the original daemon's history before resending an uncertain command.
