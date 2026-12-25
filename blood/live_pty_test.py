"""Integration smoke with a real local botd and a synthetic ACP peer."""
from contextlib import contextmanager
import json
import os
import re
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import termios
import time


def peer():
    def send(**data):
        print(json.dumps(dict(jsonrpc="2.0", **data)), flush=True)

    for raw in sys.stdin:
        msg = json.loads(raw)
        method = msg.get("method")
        if method == "initialize":
            send(id=msg["id"], result=dict(protocolVersion=1, agentCapabilities={}))
        elif method == "session/new":
            send(id=msg["id"], result=dict(sessionId="fixture"))
        elif method == "session/prompt":
            prompt = msg["id"]
            options = [dict(optionId=key, name=label, kind=key)
                       for key, label in [("allow_once", "Allow once"),
                                          ("reject_once", "Reject once")]]
            if (Path.home() / "ambiguous").exists():
                options[1]["name"] = options[0]["name"] + " "
            send(id=500, method="session/request_permission", params=dict(
                sessionId="fixture", options=options,
                toolCall=dict(toolCallId="read", title="Inspect fixture", kind="read",
                              status="pending")))
        elif method == "session/cancel":
            send(id=prompt, result=dict(stopReason="cancelled"))
        elif msg.get("id") == 500:
            outcome = msg["result"]["outcome"]
            if outcome["outcome"] == "cancelled":
                # The daemon withdraws permission before sending session/cancel.
                continue
            answer = outcome["optionId"]
            text = {"allow_once": "Approved", "reject_once": "Denied"}[answer]
            send(method="session/update", params=dict(sessionId="fixture", update=dict(
                sessionUpdate="agent_message_chunk", content=dict(type="text", text=text))))
        else:
            continue
        with (Path.home() / "events").open("a") as log:
            print(method or answer, file=log)


@contextmanager
def terminal(env, *args, exit_code=0):
    from pty_test import read, resize, restored
    master, slave = os.openpty()
    before = termios.tcgetattr(slave)
    resize(slave, 24, 100)
    proc = subprocess.Popen(["pulse", *args], env=env, cwd=env["HOME"], stdin=slave,
                            stdout=slave, stderr=slave, start_new_session=True)
    try:
        yield master, proc
        if exit_code == 0:
            os.write(master, b"\x11")
            read(master, b"\x1b[?1049l")
        assert proc.wait(timeout=4) == exit_code
        restored(master, slave, before)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        os.close(slave)
        os.close(master)


def bridge_handle(proc):
    child, = subprocess.check_output(["pgrep", "-P", str(proc.pid), "-x", "botd"]).split()
    return os.fdopen(os.pidfd_open(int(child)), "rb", buffering=0)


def shared_review(direct, thread):
    # The same Enter must never migrate from a stale confirmation to the draft.
    args = ("attach", "--thread", thread)
    with terminal(direct, *args) as (a, _), terminal(direct, *args) as (b, observer):
        for fd in (a, b):
            read(fd, b"Pending")
        os.write(b, b"saved-draft")
        read(b, b"saved-draft")
        os.write(b, b"\t2")
        read(b, b"Confirm  Reject once")
        os.write(a, b"\t1")
        read(a, b"Confirm  Allow once")
        os.write(a, b"\r")
        read(a, b"Approved")
        read(b, b"Approved")
        os.write(b, b"\r2\r\x1b[200~wrong\x1b[201~")
        os.write(a, b"\x0b")
        assert b"saved-draft" not in read(a, b"Idle")
        read(b, b"Idle")
        os.write(b, b"\x1b")
        read(b, b"Enter send")
        os.write(b, b"-resumed\r")
        assert b"saved-draft-resumed" in read(a, b"Pending")
        read(b, b"Pending")
        os.write(b, b"second-draft")
        read(b, b"second-draft")
        os.write(b, b"\t1")
        read(b, b"Confirm  Allow once")
        os.write(a, b"\x0b")
        read(a, b"Idle")
        read(b, b"Idle")
        os.write(b, b"\r\r")
        os.write(b, b"\x1b")
        read(b, b"Enter send")
        os.write(b, b"-kept")
        read(b, b"-kept")
        resize(b, 16, 70)
        observer.send_signal(signal.SIGWINCH)
        read(b, b"second-draft-kept")


def exercise(root, env):
    def daemon(*args):
        return subprocess.check_output(["botd", *args], cwd=root, env=env,
                                       text=True, timeout=15)

    direct = dict(env, PATH=str(Path(__file__).resolve().parent))
    with terminal(direct) as (fd, proc):
        assert b"local / chief" in read(fd, b"Write a message")
    bridge = dict(env, PULSE_LOCAL="bridge")
    with terminal(bridge) as (fd, proc):
        assert b"local / chief" in read(fd, b"Write a message")
        os.write(fd, b"unsent")
        read(fd, b"unsent")
        if sys.platform == "linux":
            with bridge_handle(proc) as handle:
                signal.pidfd_send_signal(handle.fileno(), signal.SIGTERM)
            frame = read(fd, b"Esc resume")
            assert b"Reconnected" in frame and b"unsent" in frame
            os.write(fd, b"\r2\r")
            resize(fd, 16, 70)
            proc.send_signal(signal.SIGWINCH)
            assert b"unsent" in read(fd, b"Esc resume")

    thread = daemon("new", "--project", str(root), "--model", "fixture/default", "probe").strip()
    for _ in range(60):
        if "Inspect fixture" in daemon("decide"):
            break
        time.sleep(0.1)
    else:
        raise AssertionError("No approval request")
    with terminal(direct, "attach", "--thread", thread) as (fd, proc):
        read(fd, b"Pending")
        for choice, label, response in [(b"1", b"Allow once", b"Approved"),
                                        (b"2", b"Reject once", b"Denied")]:
            os.write(fd, b"\t")
            options = read(fd, b"ID  reject_once")
            assert b"ID  allow_once" in options and b"Reject once" in options
            os.write(fd, b"3\r")
            os.write(fd, choice)
            read(fd, b"Confirm  " + label)
            os.write(fd, b"\r")
            read(fd, response)
            assert "Inspect fixture" not in daemon("decide")
            os.write(fd, b"\x0b")
            read(fd, b"Idle")
            if choice == b"1":
                resize(fd, 15, 43)
                proc.send_signal(signal.SIGWINCH)
                read(fd, b"Write a message")
                os.write(fd, b"\x1b[200~pulse-once\x1b[201~")
                read(fd, b"pulse-once")
                os.write(fd, b"\r")
                frame = read(fd, b"Pending")
                assert b"accepted" not in frame
    with terminal(direct, "attach", "--thread", thread) as (fd, proc):
        read(fd, b"Write a message")
        resize(fd, 10, 38)
        proc.send_signal(signal.SIGWINCH)
        read(fd, b"Write a message")
        os.write(fd, b"draft")
        read(fd, b"draft")
        os.write(fd, b"\x1b[5~")
        read(fd, b"History")
        os.write(fd, b"\r\x1b[200~forbidden\x1b[201~\x1b[6~")
        os.write(fd, b"\x1b")
        frame = read(fd, b"draft")
        assert b"forbidden" not in frame
        os.write(fd, b"\x1b[5~")
        read(fd, b"History")
        os.write(fd, b"\x1b")
        read(fd, b"draft")
    # Linux pidfds let us target the isolated bridge without PID reuse races.
    quit_keys = (None, b"\x11", b"\x03") if sys.platform == "linux" else ()
    for quit_key in quit_keys:
        # Hold the disposable bridge before the send so it cannot acknowledge it.
        with terminal(bridge, "attach", "--thread", thread, exit_code=1) as (fd, proc):
            # This client has no local answer or cancellation history.
            frame = read(fd, b"Write a message")
            assert b"Answer  Reject once" in frame and b"Turn  Interrupted" in frame, frame
            with bridge_handle(proc) as handle:
                signal.pidfd_send_signal(handle.fileno(), signal.SIGSTOP)
                try:
                    os.write(fd, b"uncertain\rsecond\r")
                    read(fd, b"Awaiting botd")
                    if quit_key:
                        os.write(fd, quit_key)
                    else:
                        signal.pidfd_send_signal(handle.fileno(), signal.SIGKILL)
                    error = read(fd, b"Do not resend")
                    assert re.search(rb"outcome unknown for command [0-9a-f-]{36}", error)
                    assert thread.encode() in error and b"original daemon" in error
                    assert b"Reconnecting" not in error
                finally:
                    try:
                        signal.pidfd_send_signal(handle.fileno(), signal.SIGKILL)
                    except ProcessLookupError:
                        pass
    shared = daemon("new", "--project", str(root), "--model", "fixture/default", "shared").strip()
    shared_review(direct, shared)
    assert "Inspect fixture" not in daemon("decide")
    (root / "ambiguous").touch()
    with terminal(direct, "attach", "--thread", thread) as (fd, proc):
        read(fd, b"Write a message")
        os.write(fd, b"ambiguous\r")
        read(fd, b"Pending")
        os.write(fd, b"\t")
        read(fd, b"Read only")
        os.write(fd, b"2\r")
        os.write(fd, b"\x1b")
        read(fd, b"Write a message")
    assert "Inspect fixture" in daemon("decide")
    events = (root / "events").read_text().splitlines()
    assert events.count("session/prompt") == 5, events
    assert events.count("session/cancel") == 4, events
    assert [e for e in events if e.endswith("_once")] == ["allow_once", "reject_once", "allow_once"], events


def run(root):
    pg = Path(shutil.which("initdb")).resolve().parent
    botd = Path(shutil.which("botd")).resolve()
    here = Path(__file__).resolve().parent
    env = dict(HOME=str(root), PATH=f"{here}:{botd.parent}:{pg}:/usr/bin:/bin",
               TERM="xterm-256color", COLORTERM="truecolor", SHELL="/bin/sh",
               USER="fixture", LOGNAME="fixture")
    for key in ("CONFIG_HOME", "CACHE_HOME", "STATE_HOME", "DATA_HOME", "RUNTIME_DIR"):
        (root / key).mkdir(mode=0o700)
        env["XDG_" + key] = str(root / key)
    config = root / "CONFIG_HOME/botd"
    config.mkdir()
    binary = root / "peer"
    binary.write_text(f"#!{sys.executable}\n" + Path(__file__).read_text())
    binary.chmod(0o700)
    (config / "config.toml").write_text(
        f'[store]\npostgres_bin = {json.dumps(str(pg))}\n'
        '[threads]\npermission_mode = "approval_required"\n'
        f'[profiles.fixture]\nharness = "acp"\nbinary = {json.dumps(str(binary))}\n')
    daemon = subprocess.Popen([botd, "serve"], cwd=root, env=env)
    try:
        for _ in range(200):
            if (root / "RUNTIME_DIR/botd/server.sock").exists():
                break
            assert daemon.poll() is None
            time.sleep(0.1)
        exercise(root, env)
    finally:
        daemon.terminate()
        daemon.wait(timeout=15)


if __name__ == "__main__":
    if Path(__file__).name == "peer":
        peer()
    else:
        from pty_test import read, resize
        with tempfile.TemporaryDirectory() as home:
            run(Path(home))
        print("Live Pulse PTY passed")
