"""Linux PTY smoke test. Run with the botui binary and an optional real botd.
Use --legacy for the split v0.2.0 daemon. Real runs need PostgreSQL 16+
tools on PATH and an unprivileged account. No existing socket is used.
"""

import argparse
import json
import fcntl
import os
from pathlib import Path
import pty
import select
import shlex
import shutil
import signal
import struct
import subprocess
import tempfile
import termios
import time


def executable(path, script):
    path.write_text("#!/bin/sh\n" + script)
    path.chmod(0o700)


def session(root, env, ui, success):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    start = time.monotonic()
    proc = subprocess.Popen([ui], cwd=root, env=env, stdin=slave, stdout=slave,
                            stderr=slave, start_new_session=True)
    os.close(slave)
    output = bytearray()
    try:
        while time.monotonic() - start < 25:
            if select.select([master], [], [], 0.1)[0]:
                try:
                    data = os.read(master, 8192)
                except OSError:
                    break
                if not data:
                    break
                output.extend(data)
                if b"\x1b[6n" in data:
                    os.write(master, b"\x1b[1;1R")
                if b"\x1b[?u" in data:
                    os.write(master, b"\x1b[?1u\x1b[?1;2c")
                if b"New session" in output:
                    assert success
                    os.write(master, b"\x1b")
                    time.sleep(0.15)
                    os.write(master, b"q")
                    assert proc.wait(timeout=4) == 0
                    return
            elif proc.poll() is not None:
                break
        assert not success and proc.wait(timeout=1) != 0, output[-250:]
        assert b"socket did not open" in output, output[-250:]
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        os.close(master)


def run(root, ui, daemon, legacy):
    env = dict(HOME=str(root), TERM="xterm-256color", PATH=f"{root}:/usr/bin:/bin",
               SHELL=str(root / "login"), USER="fixture", LOGNAME="fixture")
    for key in ("CONFIG_HOME", "CACHE_HOME", "STATE_HOME", "DATA_HOME", "RUNTIME_DIR"):
        (root / key).mkdir(mode=0o700)
        env["XDG_" + key] = str(root / key)
    executable(root / "login", 'exec /bin/sh -c "$3"\n')
    if legacy:
        settings = root / "CONFIG_HOME/botui"
        settings.mkdir()
        (settings / "config.toml").write_text("[tui]\nlegacy_autostart = true\n")
    command = "exit 1"
    if daemon:
        initdb = shutil.which("initdb")
        if not initdb:
            raise RuntimeError("put PostgreSQL 16+ tools on PATH")
        pg = Path(initdb).resolve().parent
        settings = root / "CONFIG_HOME/botd"
        settings.mkdir()
        (settings / "config.toml").write_text(f'[store]\npostgres_bin = {json.dumps(str(pg))}\n')
        command = f'exec {shlex.quote(str(daemon))} "$@"'
    calls = root / "calls"
    executable(root / "botd", 'echo "$$ $# $*" >> "$XDG_RUNTIME_DIR/../calls"\n' + command)
    try:
        session(root, env, ui, bool(daemon))
        if daemon:
            # Even legacy sockets work with default settings once running.
            if legacy:
                (root / "CONFIG_HOME/botui/config.toml").unlink()
            session(root, env, ui, True)
        rows = calls.read_text().splitlines()
        assert len(rows) == 1
        assert rows[0].split()[1:] == (["0"] if legacy else ["1", "serve"])
    finally:
        if calls.exists():
            for row in calls.read_text().splitlines():
                pid = int(row.split()[0])
                try:
                    if os.waitpid(pid, os.WNOHANG)[0]:
                        continue
                    os.kill(pid, signal.SIGTERM)
                except (ChildProcessError, ProcessLookupError):
                    continue
                for _ in range(100):
                    try:
                        if os.waitpid(pid, os.WNOHANG)[0]:
                            break
                    except (ChildProcessError, ProcessLookupError):
                        break
                    time.sleep(0.1)
                else:
                    os.kill(pid, signal.SIGKILL)
                    os.waitpid(pid, 0)
                    raise RuntimeError("fixture daemon failed to stop")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ui", type=Path)
    parser.add_argument("daemon", type=Path, nargs="?")
    parser.add_argument("--legacy", action="store_true")
    args = parser.parse_args()
    if args.daemon:
        import ctypes
        # Linux PR_SET_CHILD_SUBREAPER. Only signal children we adopted.
        if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) != 0:
            raise RuntimeError("cannot adopt fixture daemon")
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        run(Path(tmp), args.ui.resolve(), args.daemon and args.daemon.resolve(), args.legacy)
