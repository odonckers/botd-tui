"""Visual contracts for the native Pulse executable in disposable PTYs."""
import argparse
from contextlib import contextmanager
from html import escape
from itertools import groupby
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile

from screen import Screen, contrast

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from pty_test import read, resize


@contextmanager
def terminal(size, mode, *args, daemon=None):
    master, slave = os.openpty()
    with tempfile.TemporaryDirectory() as home:
        env = dict(HOME=home, PATH=home, TERM="xterm-256color", COLORTERM="truecolor")
        if daemon:
            env = daemon.copy()
        if mode == "mono":
            env["NO_COLOR"] = "1"
        if mode == "limited":
            env.update(TERM="vt100", COLORTERM="")
        width, height = size
        resize(slave, height, width)
        proc = subprocess.Popen([ROOT / "pulse", *args], env=env, cwd=home,
                                stdin=slave, stdout=slave, stderr=slave, start_new_session=True)
        try:
            yield master
            if daemon or args == ("--fixture",):
                os.write(master, b"\x11")
                read(master, b"\x1b[?1049l")
                assert proc.wait(timeout=4) == 0
            else:
                assert proc.wait(timeout=4) == 1
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            os.close(master)
            os.close(slave)


def update(screen, fd, keys, needle):
    if keys:
        os.write(fd, keys)
    data = read(fd, needle)
    # Cursor and erase operations can follow the text in a separate write.
    while select.select([fd], [], [], .04)[0]:
        data += os.read(fd, 65536)
    screen.feed(data)


def palette(screen, mode):
    mark = screen.find("[|_ Pulse")
    request = screen.find("Request  Allow file access?")
    if mode in ("mono", "limited"):
        assert all(c.fg is None and c.bg is None for row in screen.rows for c in row)
        return
    light = mode == "light"
    paper = "ffffff" if light else "101316"
    ink = "dc1f3a" if light else "ff6577"
    normal = "101316" if light else "f2f1eb"
    for cells, color, minimum in [(mark[:2], normal, 4.5), (mark[2:3], "dc1f3a", 3),
                                  (mark[4:] + request, ink, 4.5)]:
        assert all((c.fg, c.bg) == (color, paper) and not c.reverse for c in cells)
        assert contrast(color, paper) >= minimum


def panel(name, screen):
    """Show terminal defaults in illustrative gray and outline the requested cursor."""
    def style(cell):
        fg, bg = cell.fg or "eeeeee", cell.bg or "222222"
        if cell.reverse:
            fg, bg = bg, fg
        return f"color:#{fg};background:#{bg}" + (";font-weight:bold" if cell.bold else "") + (
            ";opacity:.65" if cell.dim else "")

    lines = []
    for y, row in enumerate(screen.rows):
        spans = []
        for css, run in groupby(enumerate(row), lambda pair: style(pair[1]) + (
                ";outline:1px solid currentColor" if screen.visible and
                (pair[0], y) == (screen.x, screen.y) else "")):
            spans.append(f'<span style="{css}">{escape("".join(c.char for _, c in run))}</span>')
        lines.append("".join(spans))
    return f"<h2>{escape(name)}</h2><pre>" + "\n".join(lines) + "</pre>"


def exercise(size, mode, panels):
    screen = Screen(*size)
    title = f"{size[0]}×{size[1]} {mode}"
    with terminal(size, mode, "--fixture") as fd:
        update(screen, fd, b"", b"\x1b[?25h")
        if mode == "light":
            update(screen, fd, b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\", b"Request")
        palette(screen, mode)
        screen.find("Task  1/2  Inspect notes")
        screen.find("Tool  read notes.txt")
        editor = screen.find("Write a message")
        assert screen.visible and screen.rows[screen.y][screen.x] is editor[0]
        panels.append(panel(title + " · Request", screen))
        update(screen, fd, b"\t", b"approve")
        assert all(c.reverse for c in screen.find("a approve   d deny"))
        update(screen, fd, b"a", b"confirms")
        selection = screen.find("Approve? Enter confirms")
        assert not screen.visible and all(c.reverse for c in selection)
        palette(screen, mode)
        panels.append(panel(title + " · Approval selected", screen))
        update(screen, fd, b"\x1b[O", b"Inactive")
        assert "confirms" not in screen.text()
        screen.find("Request  Allow file access?")
        screen.find("Inactive")
        assert not any(c.reverse for row in screen.rows for c in row)
        panels.append(panel(title + " · Focus lost", screen))
        # Neither unfocused input nor Enter after refocus may commit the old choice.
        update(screen, fd, b"a\r\x1b[I\rd", b"confirms")
        assert "Inactive" not in screen.text()
        assert all(c.reverse for c in screen.find("Deny? Enter confirms"))
        update(screen, fd, b"\r", b"denied")
        screen.find("Request  Reviewed")
        screen.find("Fixture: denied")
        assert screen.visible
        panels.append(panel(title + " · Denied", screen))
    print("PASS", title)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--html", type=Path, help="write a local review gallery")
    args = parser.parse_args()
    panels = []
    for size in [(34, 10), (96, 24)]:
        for mode in ("dark", "light", "mono", "limited"):
            exercise(size, mode, panels)
    with terminal((33, 9), "mono", "--fixture") as fd:
        screen = Screen(33, 9)
        update(screen, fd, b"", b"Ctrl-Q quit")
        screen.find("Resize to 34x10")
        assert not screen.visible and "Request" not in screen.text()
        panels.append(panel("33×9 · Resize", screen))
    with terminal((96, 24), "mono", "--host", "fixture", "attach", "chief") as fd:
        screen = Screen(96, 24)
        update(screen, fd, b"", b"PULSE_ROUTE")
        screen.find("Error: set PULSE_ROUTE")
        panels.append(panel("96×24 · Error · Missing route", screen))
    print("PASS resize and missing route")
    if args.html:
        args.html.write_text(
            '<!doctype html><meta charset="utf-8"><title>Pulse PTY fixtures</title>'
            '<style>body{font:16px system-ui;margin:2em}h2{font-size:1em}'
            'pre{font:16px/1.2 monospace;overflow:auto}</style><h1>Pulse</h1>'
            '<p>Native PTY replay. Outline shows cursor position. Terminal defaults and dim '
            'text are illustrative.</p>' + "\n".join(panels), encoding="utf-8")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run with assertions enabled")
    main()
