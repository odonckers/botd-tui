#!/usr/bin/env python3
"""Forward unchanged local Wire frames, with one test-controlled fault."""
import json
import os
from pathlib import Path
import select
import subprocess
import sys


def record(kind, frame):
    with Path("wire").open("a") as log:
        print(json.dumps(dict(frame, type=kind)), file=log)


def write(fd, data):
    while data:
        data = data[os.write(fd, data):]


def frames(buffers, fd, data):
    buf = buffers[fd]
    buf.extend(data)
    while len(buf) >= 4:
        size = int.from_bytes(buf[:4], "big") + 4
        if len(buf) < size:
            break
        yield bytes(buf[:size])
        del buf[:size]


def relay(bridge):
    buffers = {0: bytearray(), bridge.stdout.fileno(): bytearray()}
    held = []
    commands = set()
    while True:
        if Path("cut").exists():
            Path("cut").unlink()
            return
        if held and not Path("hold").exists():
            for raw in held:
                write(1, raw)
            held.clear()
        for fd in select.select(list(buffers), [], [], .01)[0]:
            data = os.read(fd, 65536)
            if not data:
                return
            for raw in frames(buffers, fd, data):
                frame = json.loads(raw[4:])
                if fd == 0:
                    if frame.get("body", {}).get("method") == "thread_command":
                        commands.add(frame["id"])
                        record("command", frame)
                    write(bridge.stdin.fileno(), raw)
                    continue
                kind = frame["type"]
                if kind in ("response", "error") and frame.get("id") in commands:
                    if Path("drop").exists():
                        record("dropped", frame)
                        return
                    record("reply", frame)
                elif kind in ("hello", "snapshot", "event"):
                    record(kind, frame)
                if held or Path("hold").exists():
                    held.append(raw)
                else:
                    write(1, raw)


if __name__ == "__main__":
    assert sys.argv[1:] == ["--host", "lab"]
    home = Path.home()
    if home.parent != Path("/var/tmp") or not home.name.startswith("pulse-qual-"):
        sys.exit("requires qualification home")
    os.chdir(home)
    with subprocess.Popen(["botd", "bridge"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, bufsize=0) as bridge:
        try:
            relay(bridge)
        finally:
            bridge.terminate()
