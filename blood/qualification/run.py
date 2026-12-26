"""Opt-in Pulse PTY checks against an isolated botd and managed PostgreSQL."""
import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import live_pty_test as live
from pty_test import read, resize

live.read, live.resize = read, resize
CASES = ("stale", "reverse", "invalidated", "lost", "message", "reconnect", "queue", "revoke")


def wait(check, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(.05)
    raise AssertionError(f"timeout at line {check.__code__.co_firstlineno}")


def gated(lines):
    # Keep the active turn alive until botd commits cancellation of the queued turn.
    for line in lines:
        if json.loads(line).get("method") == "session/cancel":
            wait(lambda: (Path.home() / "release").exists())
        yield line


def binary(name):
    path = shutil.which(name)
    if not path:
        sys.exit(f"Missing {name} on PATH")
    return Path(path).resolve()


def environment(root, case):
    pg = binary("initdb").parent
    env = dict(HOME=str(root), TERM="xterm-256color", SHELL="/bin/sh", USER="fixture",
               LOGNAME="fixture", PULSE_ROUTE=str(HERE / "relay.py"),
               PATH=f"{root}:{pg}:/usr/bin:/bin")
    for name in ("pulse", "botd"):
        (root / name).symlink_to(binary(name))
    for key in ("CONFIG_HOME", "CACHE_HOME", "STATE_HOME", "DATA_HOME", "RUNTIME_DIR"):
        (root / key).mkdir(mode=0o700)
        env["XDG_" + key] = str(root / key)
    config = root / "CONFIG_HOME/botd"
    config.mkdir()
    peer = root / "peer"
    mode = "gated_peer" if case == "queue" else "peer"
    peer.write_text(f"#!{sys.executable} -B\nimport runpy\n"
                    f"runpy.run_path({str(HERE / 'run.py')!r}, run_name={mode!r})\n")
    peer.chmod(0o700)
    settings = (f'[store]\npostgres_bin = {json.dumps(str(pg))}\n'
                '[threads]\npermission_mode = "approval_required"\n'
                f'[profiles.fixture]\nharness = "acp"\nbinary = "{peer}"\n')
    if case == "revoke":
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            env["LAB_ENDPOINT"] = f"127.0.0.1:{sock.getsockname()[1]}"
        settings += f'[server]\nlisten = ["{env["LAB_ENDPOINT"]}"]\n'
        env["PULSE_ROUTE"] = str(binary("pulse_tls"))
    (config / "config.toml").write_text(settings)
    return env


def choose(fd, option):
    os.write(fd, b"\t")
    read(fd, b"ID  reject_once")
    os.write(fd, b"1" if option == "allow_once" else b"2")
    read(fd, b"Confirm  " + (b"Allow once" if option == "allow_once" else b"Reject once"))


def exercise(root, env, case):
    def run(*args):
        return subprocess.check_output(args, cwd=root, env=env, text=True,
                                       stderr=subprocess.DEVNULL, timeout=15).strip()

    def pending():
        out = run("botd", "decide")
        return out.split()[0] if "Inspect fixture" in out else None

    def lines(name):
        path = root / name
        return path.read_text().split("\n")[:-1] if path.exists() else []

    def answers():
        return [line for line in lines("events") if line.endswith("_once")]

    def wire(kind):
        return [frame for frame in map(json.loads, lines("wire")) if frame["type"] == kind]

    def commands():
        return [frame["body"]["command"] for frame in wire("command")]

    def event(name):
        return [f["body"]["event"] for f in wire("event") if f["body"]["event"]["type"] == name]

    device = run(env["PULSE_ROUTE"], "enroll") if case == "revoke" else None
    prompt = [] if case == "message" else ["probe"]
    thread = run("botd", "new", "--project", str(root), "--model", "fixture/default", *prompt)
    request = wait(pending) if prompt else None
    args = ("--host", "lab", "attach", "--thread", thread)
    if case in ("invalidated", "reconnect"):
        listing = run("pulse", "--host", "lab", "sessions")
        assert thread in listing
        args = ("--host", "lab", "attach", "--session", thread)
    failure = case in ("lost", "message", "revoke")
    with live.terminal(env, *args, exit_code=int(failure)) as (fd, _):
        read(fd, b"Pending" if prompt else b"Write a message", timeout=15)
        if case in ("stale", "reverse", "invalidated"):
            winner, loser = "reject_once", "allow_once"
            if case == "reverse":
                winner, loser = loser, winner
            choose(fd, loser)
            if case != "invalidated":
                (root / "hold").touch()
            run("botd", "decide", request, winner)
            wait(lambda: answers() == [winner])
            if case == "invalidated":
                read(fd, b"Denied")
                os.write(fd, b"\r\x1b")
                read(fd, b"Enter send")
                os.write(fd, b"still-here")
                read(fd, b"still-here")
            else:
                os.write(fd, b"\r")
                wait(lambda: wire("reply"))
                (root / "hold").unlink()
                assert b"Decision recorded" not in read(fd, b"Request is no longer open")
                wait(lambda: len(wire("snapshot")) >= 2)
                reply, = wire("reply")
                assert reply["body"]["result"] == "rejected"
                assert reply["body"]["rejection"] == {"type": "request_not_open", "request": request}
                command, = commands()
                assert command["request"] == request and command["answer"]["option"] == loser
            resolved, = event("request_resolved")
            assert resolved["request"] == request
            assert resolved["resolution"]["answer"]["option"] == winner
        elif case in ("lost", "message"):
            if prompt:
                choose(fd, "allow_once")
            else:
                os.write(fd, b"lost-message")
                read(fd, b"lost-message")
            (root / "drop").touch()
            os.write(fd, b"\r\r" if prompt else b"\rsecond\r")
            out = read(fd, b"Do not resend")
            command, = wire("command")
            reply, = wire("dropped")
            assert reply["id"] == command["id"] and reply["body"]["result"] == "accepted"
            assert reply["body"]["events"] == 1 and len(wire("hello")) == 1
            assert command["body"]["command_id"].encode() in out and thread.encode() in out
            assert b"outcome unknown" in out and b"Decision recorded" not in out
            if prompt:
                assert commands()[0]["request"] == request
                wait(lambda: answers() == ["allow_once"])
            else:
                assert commands()[0]["message"]["text"] == "lost-message"
                wait(pending)
        elif case == "reconnect":
            os.write(fd, b"draft-lab")
            read(fd, b"draft-lab")
            choose(fd, "allow_once")
            (root / "cut").touch()
            frame = read(fd, b"Esc resume", timeout=15)
            assert b"draft-lab" in frame and b"Confirm" not in frame
            wait(lambda: len(wire("snapshot")) == 4)
            os.write(fd, b"\r\x1b")
            read(fd, b"Enter send")
            assert not commands() and pending() == request
            choose(fd, "reject_once")
            os.write(fd, b"\r")
            read(fd, b"Denied")
        elif case == "queue":
            choose(fd, "reject_once")
            os.write(fd, b"\r")
            read(fd, b"Denied")
            os.write(fd, b"queued-fence\r")
            wait(lambda: event("turn_queued"))
            os.write(fd, b"\x0b")
            wait(lambda: event("interrupt_requested"))
            os.write(fd, b"\x0b")
            wait(lambda: event("turn_cancelled"))
            (root / "release").touch()
            wait(lambda: event("turn_settled"))
            sent = commands()
            assert [c["type"] for c in sent] == [
                "answer_request", "send_message", "interrupt", "cancel_queued_turn"]
            assert sent[1]["turn"] == sent[3]["turn"] != sent[2]["turn"]
            assert [r["body"]["result"] for r in wire("reply")] == ["accepted"] * 4
        elif case == "revoke":
            choose(fd, "allow_once")
            assert "closed 1" in run("botd", "devices", "revoke", device)
            out = read(fd, b"Access denied or revoked", timeout=15)
            assert b"Decision recorded" not in out and b"outcome unknown" not in out

    if case == "revoke":
        with live.terminal(env, *args, exit_code=1) as (fd, _):
            read(fd, b"Access denied or revoked", timeout=15)
        wait(lambda: lines("denials") == ["unauthenticated"] * 2)
        assert not json.loads(run("botd", "devices", "--json"))
        assert pending() == request and not answers()
        return
    if case in ("lost", "message", "queue"):
        with live.terminal(env, *args) as (fd, _):
            frame = read(fd, b"Write a message" if prompt else b"Pending")
            if case == "message":
                assert b"lost-message" in frame and b"second" not in frame
            else:
                assert b"Pending" not in frame
                if case == "queue":
                    assert b"queued-fence" in frame and b"probe" in frame
            if failure:
                assert wire("snapshot")[-1]["sequence"] >= reply["body"]["through"]
    if case in ("lost", "message", "queue", "reconnect"):
        greetings = wire("hello")
        assert len(greetings) == (4 if case == "reconnect" else 2)
        assert len({g["log_id"] for g in greetings}) == 1
    assert len(commands()) == {"invalidated": 0, "queue": 4}.get(case, 1)
    assert lines("events").count("session/prompt") == 1
    if prompt:
        assert pending() is None
        assert answers() == ["allow_once" if case in ("reverse", "lost") else "reject_once"]


def trial(root, case):
    env = environment(root, case)
    daemon = subprocess.Popen(["botd", "serve"], cwd=root, env=env, stderr=subprocess.DEVNULL)
    try:
        def started():
            assert daemon.poll() is None, "botd failed to start"
            return (root / "RUNTIME_DIR/botd/server.sock").exists()
        wait(started, 60)
        exercise(root, env, case)
    finally:
        daemon.terminate()
        try:
            daemon.wait(timeout=20)
        except subprocess.TimeoutExpired:
            daemon.kill()
            daemon.wait()
            raise


if __name__ in ("peer", "gated_peer"):
    if __name__ == "gated_peer":
        sys.stdin = gated(sys.stdin)
    live.peer()
elif __name__ == "__main__":
    if not __debug__ or os.geteuid() == 0:
        sys.exit("Run as a non-root user with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cases", nargs="*", help=", ".join(CASES))
    cases = parser.parse_args().cases or CASES
    if set(cases) - set(CASES):
        parser.error("unknown case")
    for case in cases:
        with tempfile.TemporaryDirectory(dir="/var/tmp", prefix="pulse-qual-") as home:
            trial(Path(home), case)
        print("PASS", case, flush=True)
