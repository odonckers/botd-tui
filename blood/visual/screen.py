"""Replay the fixed-width fixture's VT subset. Fail on unrecognized output."""
from dataclasses import dataclass, replace
import re


@dataclass(frozen=True)
class Cell:
    char: str = " "
    fg: str | None = None
    bg: str | None = None
    reverse: bool = False
    bold: bool = False
    dim: bool = False


def contrast(a, b):
    def luminance(rgb):
        def linear(byte):
            v = byte / 255
            return v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4
        return sum(k * linear(c) for k, c in zip((.2126, .7152, .0722), bytes.fromhex(rgb)))
    low, high = sorted((luminance(a), luminance(b)))
    return (high + .05) / (low + .05)


CSI = re.compile(r"\x1b\[([0-9;]*)([ABCDEFGHKSTXdmr])")
SETUP = re.compile(r"\x1b(?:\[\?(?:1049|1004|2004|2048)h|\[>q|\[\?20(?:31|27|26)\$p|"
                   r"\[c|(?:P\+q524742|\]11;\?|\]2;Pulse)\x1b\\)")


class Screen:
    def __init__(self, width, height):
        self.x = self.y = 0
        self.top, self.bottom = 0, height
        self.visible = False
        self.style = Cell()
        self.rows = [[Cell()] * width for _ in range(height)]

    def text(self):
        return "\n".join("".join(c.char for c in row) for row in self.rows)

    def find(self, label):
        for y, line in enumerate(self.text().splitlines()):
            x = line.find(label)
            if x >= 0:
                return self.rows[y][x:x + len(label)]
        raise AssertionError(f"Missing {label!r}\n{self.text()}")

    def sgr(self, args):
        while args:
            n = args.pop(0)
            if n == 0:
                self.style = Cell()
            elif n in (38, 48) and args[:1] == [2] and len(args) >= 4:
                key = "fg" if n == 38 else "bg"
                self.style = replace(self.style, **{key: bytes(args[1:4]).hex()})
                del args[:4]
            else:
                styles = {1: dict(bold=True), 2: dict(dim=True), 22: dict(dim=False, bold=False),
                          7: dict(reverse=True), 27: dict(reverse=False),
                          39: dict(fg=None), 49: dict(bg=None)}
                if n not in styles:
                    raise ValueError(f"Unsupported SGR {n}")
                self.style = replace(self.style, **styles[n])

    def feed(self, data):
        s = data.decode()
        i = 0
        while i < len(s):
            if match := SETUP.match(s, i):
                i = match.end()
                continue
            if s.startswith(("\x1b[?25h", "\x1b[?25l"), i):
                self.visible = s[i+5] == "h"
                i += 6
                continue
            if match := CSI.match(s, i):
                raw, code = match.groups()
                i = match.end()
                args = [int(n or 0) for n in raw.split(";")]
                n = args[0] or 1
                if code == "m":
                    self.sgr(args)
                elif code == "r":
                    self.top = n - 1
                    self.bottom = args[1] if len(args) == 2 else len(self.rows)
                    assert 0 <= self.top < self.bottom <= len(self.rows)
                    self.x = self.y = 0
                elif code in "ST":
                    region = self.rows[self.top:self.bottom]
                    n = min(n, len(region))
                    blanks = [[Cell(bg=self.style.bg)] * len(region[0]) for _ in range(n)]
                    self.rows[self.top:self.bottom] = (region[n:] + blanks if code == "S"
                                                       else blanks + region[:-n])
                elif code == "H":
                    self.y, self.x = n - 1, (args[1] or 1) - 1 if len(args) > 1 else 0
                elif code == "d":
                    self.y = n - 1
                elif code == "G":
                    self.x = n - 1
                elif code in "ABCD":
                    self.x += {"C": n, "D": -n}.get(code, 0)
                    self.y += {"A": -n, "B": n}.get(code, 0)
                elif code == "X" or (code == "K" and not args[0]):
                    row = self.rows[self.y]
                    end = len(row) if code == "K" else min(len(row), self.x + n)
                    for x in range(self.x, end):
                        row[x] = Cell(bg=self.style.bg)
                else:
                    raise ValueError(match.group())
                continue
            ch = s[i]
            if ch == "\r":
                self.x = 0
            elif ch == "\n":
                self.y += 1
            elif ch == "\b":
                self.x = max(0, self.x - 1)
            elif " " <= ch <= "~" or ch in "…·":
                if min(self.x, self.y) < 0:
                    raise ValueError("Cursor outside screen")
                self.rows[self.y][self.x] = replace(self.style, char=ch)
                self.x += 1
            else:
                raise ValueError(f"Unexpected terminal output {s[i:i+25]!r}")
            i += 1
