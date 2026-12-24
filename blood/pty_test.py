"""Exercise the native Pulse preview in an isolated PTY."""
import fcntl
import os
from pathlib import Path
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time


def resize(fd, rows, cols):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))


def read(fd, needle, timeout=4):
    data = bytearray()
    end = time.monotonic() + timeout
    while needle not in data:
        if not select.select([fd], [], [], max(0, end - time.monotonic()))[0]:
            raise AssertionError((needle, bytes(data[-1600:])))
        data.extend(os.read(fd, 65536))
    return bytes(data)


def restored(master, slave, before):
    after = termios.tcgetattr(slave)
    # Darwin marks pending input for reprocessing when ICANON returns.
    # Permit only that transient addition, then require exact restoration.
    if sys.platform == "darwin":
        pending = getattr(termios, "PENDIN", 0x20000000)
        after[3] &= ~(pending & ~before[3])
    assert after == before, (before, after)
    assert before[3] & termios.ICANON and before[3] & termios.ECHO
    os.write(master, b"shell-ready")
    read(master, b"shell-ready")
    assert not select.select([slave], [], [], 0)[0], "input returned before newline"
    os.write(master, b"x" + before[6][termios.VERASE] + b"\n")
    assert select.select([slave], [], [], 2)[0], "canonical input timed out"
    assert os.read(slave, 64) == b"shell-ready\n"
    final = termios.tcgetattr(slave)
    assert final == before, (before, final)


def exercise(env, choice, expected, quit_key):
    master, slave = os.openpty()
    before = termios.tcgetattr(slave)
    resize(slave, 24, 96)
    proc = subprocess.Popen(["pulse", "--fixture"], env=env, stdin=slave,
                            stdout=slave, stderr=slave, start_new_session=True)
    try:
        frame = read(master, b"\x1b[?25h")
        assert b"FIXTURE" in frame and b"Task" in frame and b"Request" in frame, frame
        assert b"\x1b[?u" not in frame and b"\x1b[>31u" not in frame
        if "NO_COLOR" in env:
            assert b"38;2;" not in frame and b"48;2;" not in frame
        elif env.get("COLORTERM") != "truecolor":
            assert b"38;2;" not in frame and b"48;2;" not in frame
        else:
            assert b"48;2;16;19;22" in frame
            assert b"38;2;255;101;119" in frame and b"38;2;220;31;58" in frame
            os.write(master, b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\")
            light = read(master, b"Request")
            assert b"48;2;255;255;255" in light and b"38;2;220;31;58" in light, light
            assert b"38;2;255;101;119" not in light, light
        resize(slave, 12, 38)
        proc.send_signal(signal.SIGWINCH)
        read(master, b"Tool")
        os.write(master, b"\x1b[200~field notes\x1b[201~")
        read(master, b"field notes")
        os.write(master, b"\r")
        read(master, b"submitted")
        os.write(master, b"\t" + choice)
        selection = read(master, b"confirms")
        assert re.search(rb"\x1b\[(?:[0-9]+;)*7[;m]", selection), selection
        os.write(master, b"\r")
        read(master, expected)
        os.write(master, b"\x0b")
        read(master, b"cancel")
        # A Kitty terminal only reports release events if the application requests them.
        os.write(master, quit_key)
        assert proc.wait(timeout=4) == 0
        read(master, b"\x1b[?1049l")
        restored(master, slave, before)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        os.close(slave)
        os.close(master)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as home:
        env = dict(HOME=home, PATH=str(Path(__file__).resolve().parent),
                   TERM="xterm-256color", COLORTERM="truecolor")
        for args, code, label in [
            (["--help"], 0, b"Usage"),
            (["--fixture"], 1, b"terminal"),
            ([], 1, b"Error"),
            (["--host", "nas", "attach", "chief"], 1, b"Error"),
            (["attach", "--thread", "01941234-0abc-7000-8000-111111111111"], 1, b"Error"),
            (["attach", "--thread", "chief"], 2, b"Usage"),
            (["--host"], 2, b"Usage"),
        ]:
            result = subprocess.run(["pulse", *args], env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=4)
            assert result.returncode == code and label in result.stderr, result
        exercise(env, b"a", b"approved", b"\x11")
        exercise(dict(env, NO_COLOR="1"), b"d", b"denied", b"\x03")
        exercise(dict(env, TERM="vt100", COLORTERM=""), b"a", b"approved", b"\x11")
        print("Pulse CLI and native PTY preview passed")
