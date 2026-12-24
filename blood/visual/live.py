"""Verify real pending approval cells without answering the request."""
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from verify import Screen, terminal, update
import live_pty_test


def exercise(root, env):
    def daemon(*args):
        return subprocess.check_output(["botd", *args], cwd=root, env=env,
                                       text=True, timeout=15)

    thread = daemon("new", "--project", str(root), "--model", "fixture/default", "probe").strip()
    for _ in range(60):
        if "Inspect fixture" in daemon("decide"):
            break
        time.sleep(.1)
    else:
        raise AssertionError("No pending request")

    for size, mode in [((34, 10), "mono"), ((96, 24), "dark")]:
        with terminal(size, mode, "attach", "--thread", thread, daemon=env) as fd:
            screen = Screen(*size)
            update(screen, fd, b"", b"Pending")
            screen.find("Pending   Tab to review")
            update(screen, fd, b"\t", b"reject_once")
            for label in ["Request  Inspect fixture", "1  Allow once", "ID  allow_once",
                          "2  Reject once", "ID  reject_once", "Esc back"]:
                screen.find(label)
            update(screen, fd, b"1", b"confirms")
            assert all(c.reverse for c in screen.find("Confirm  Allow once"))
            screen.find("Request  Inspect fixture")
            screen.find("ID  allow_once")
            screen.find("Enter confirms   Esc back")
            update(screen, fd, b"\x1b[O", b"Inactive")
            screen.find("Inactive")
            assert "Confirm" not in screen.text()
            assert not any(c.reverse for row in screen.rows for c in row)
            update(screen, fd, b"\x1b[I\r2", b"confirms")
            assert "Inactive" not in screen.text()
            screen.find("Confirm  Reject once")
            screen.find("ID  reject_once")
        assert "Inspect fixture" in daemon("decide")
        print("PASS live", size, mode, "both labels, IDs and pending after refocus")

    # The existing synthetic peer offers ambiguous labels in this mode.
    (root / "ambiguous").touch()
    thread = daemon("new", "--project", str(root), "--model", "fixture/default", "probe").strip()
    with terminal((34, 10), "mono", "attach", "--thread", thread, daemon=env) as fd:
        screen = Screen(34, 10)
        update(screen, fd, b"", b"Review in botui")
        update(screen, fd, b"\t", b"Read only")
        update(screen, fd, b"\x1b[O", b"Inactive")
        screen.find("Read only   Cannot show choices")
        screen.find("Inactive   ^Q quit")
        assert not any(c.reverse for row in screen.rows for c in row)
    print("PASS live read-only focus loss")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run with assertions enabled")
    # Use the existing isolated PostgreSQL / botd / ACP setup with this PTY driver.
    live_pty_test.exercise = exercise
    with tempfile.TemporaryDirectory() as home:
        live_pty_test.run(Path(home))
