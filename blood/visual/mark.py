"""Inspect the published 16 px botd service mark using the system SVG loader."""
from hashlib import sha256
from pathlib import Path
import sys

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf


def check(path):
    data = path.read_bytes()
    if sha256(data).hexdigest() != "6cfcfcbd8d1ada74bbea21dff101abbc78bc55134901cf08fe9b874418aaada8":
        raise ValueError("Expected the pinned botd small SVG")
    loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
    loader.write(data)
    loader.close()
    image = loader.get_pixbuf()
    assert (image.get_width(), image.get_height(), image.get_n_channels()) == (16, 16, 4)
    pixels = image.get_pixels()
    ink = set()
    for y in range(16):
        for x in range(16):
            offset = y * image.get_rowstride() + 4 * x
            r, g, b, alpha = pixels[offset:offset + 4]
            if alpha:
                assert (r, g, b) == (0, 0, 0)
            if alpha >= 128:
                ink.add((x, y))
    # Both cutouts share a baseline and remain separated at half coverage.
    for y in range(5, 10):
        assert all((x, y) not in ink for x in range(4, 7))
        assert all((x, y) in ink for x in (3, 7, 8, 13))
        assert all(((x, y) in ink) == (y < 8) for x in range(9, 13))
    assert all((x, y) in ink for x in range(4, 13) for y in (4, 10))
    assert (7, 14) not in ink and {(5, 14), (7, 13), (9, 14)} <= ink
    print("PASS botd 16 px monochrome, eye, wink and notch")


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 2:
        sys.exit("Usage: python3 mark.py favicon.svg (assertions enabled)")
    check(Path(sys.argv[1]))
