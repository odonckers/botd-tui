"""Run bare Pulse with no bridge on PATH against a disposable Unix listener."""
import json
import os
from pathlib import Path
import socket
import time
import struct
import subprocess
import tempfile

from live_pty_test import terminal
from pty_test import read


def receive(peer, count):
    data = bytearray()
    while len(data) < count:
        chunk = peer.recv(count - len(data))
        assert chunk
        data.extend(chunk)
    return data


def frame(peer):
    size, = struct.unpack(">I", receive(peer, 4))
    assert 0 < size < 4096
    return json.loads(receive(peer, size))


def reply(peer, **fields):
    payload = json.dumps(fields).encode()
    peer.sendall(struct.pack(">I", len(payload)) + payload)


def older_daemon(listener, env):
    with terminal(env, exit_code=1) as (master, proc):
        peer, _ = listener.accept()
        with peer:
            peer.settimeout(2)
            assert frame(peer)["type"] == "hello"
            reply(peer, type="hello", protocol=1, server="old", role="operator",
                  log_id="01941234-0abc-7000-8000-111111111111", heartbeat_ms=1000)
            request = frame(peer)
            assert request["body"]["method"] == "subscribe_management"
            reply(peer, type="error", id=request["id"], code="unknown_method",
                  message="synthetic")
            error = read(master, b"unknown_method")
            assert b"on local" in error and b"subscribe_management" in error, error
            assert peer.recv(1) == b""


def exercise(root):
    env = dict(PATH=str(Path.cwd()), HOME=str(root), XDG_RUNTIME_DIR=str(root))
    path = root / "botd/server.sock"
    path.parent.mkdir()
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(str(path))
        listener.listen()
        listener.settimeout(2)
        with subprocess.Popen(["pulse"], stdin=subprocess.DEVNULL, env=env,
                              stderr=subprocess.PIPE) as proc:
            try:
                peer, _ = listener.accept()
                with peer:
                    peer.settimeout(2)
                    hello = frame(peer)
                    assert hello["type"] == "hello" and hello["protocol"] == 1, hello
                assert proc.wait(timeout=3) == 1
            finally:
                if proc.poll() is None:
                    proc.kill()
        older_daemon(listener, env)
        # Do not let a partial frame extend the initial hello deadline.
        with terminal(env, exit_code=1) as (master, proc):
            peer, _ = listener.accept()
            with peer:
                peer.settimeout(2)
                assert frame(peer)["type"] == "hello"
                peer.sendall(b"\x00")
                started = time.monotonic()
                read(master, b"Error:", timeout=8)
                assert time.monotonic() - started >= 4
        result = subprocess.run(["pulse", "--host", "missing"], env=env,
                                capture_output=True, timeout=3)
        assert result.returncode == 1 and b"PULSE_ROUTE" in result.stderr
        listener.setblocking(False)
        try:
            listener.accept()
        except BlockingIOError:
            return
        raise AssertionError("named route reached local socket")


with tempfile.TemporaryDirectory() as work:
    exercise(Path(work))
print("Pulse local socket passed")
