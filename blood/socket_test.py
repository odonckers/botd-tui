"""Run bare Pulse with no bridge on PATH against a disposable Unix listener."""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile


def receive(peer, count):
    data = bytearray()
    while len(data) < count:
        chunk = peer.recv(count - len(data))
        assert chunk
        data.extend(chunk)
    return data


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
                    size, = struct.unpack(">I", receive(peer, 4))
                    assert 0 < size < 4096
                    hello = json.loads(receive(peer, size))
                    assert hello["type"] == "hello" and hello["protocol"] == 1, hello
                assert proc.wait(timeout=3) == 1
            finally:
                if proc.poll() is None:
                    proc.kill()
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
