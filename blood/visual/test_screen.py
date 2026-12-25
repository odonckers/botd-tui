"""Regression cases for the terminal sequences used by Pulse."""
import unittest

from screen import Screen, contrast


class Replay(unittest.TestCase):
    def test_partial_repaint(self):
        screen = Screen(34, 10)
        screen.feed(b"\x1b[9;2H\x1b[1;7mApprove? Enter confirms\x1b[?25l")
        screen.feed(b"\x1b[9;2Ha approve   d deny\x1b[22;27;39m\x1b[K")
        self.assertTrue(all(c.reverse for c in screen.find("a approve   d deny")))
        self.assertNotIn("confirms", screen.text())
        self.assertFalse(screen.visible)

    def test_clipped_request(self):
        screen = Screen(34, 10)
        screen.feed(b"Request  Allow file access?\x1b[12G\x1b[3X")
        with self.assertRaises(AssertionError):
            screen.find("Request  Allow file access?")

    def test_cursor_and_rgb(self):
        screen = Screen(34, 10)
        screen.feed(b"\x1b[2;3H\x1b[38;2;255;101;119;48;2;16;19;22mX\x1b[?25h")
        cell, = screen.find("X")
        self.assertAlmostEqual(contrast(cell.fg, cell.bg), 6.55, places=2)
        self.assertEqual((screen.x, screen.y), (3, 1))
        self.assertTrue(screen.visible)

    def test_review_scroll_keeps_request(self):
        screen = Screen(34, 10)
        screen.feed(b"\x1b[2HRequest\x1b[4H1  Allow once\x1b[5HID  allow_once")
        screen.feed(b"\x1b[4;9r\x1b[S\x1b[r")
        self.assertIn("Request", screen.text().splitlines()[1])
        self.assertIn("ID  allow_once", screen.text().splitlines()[3])
        self.assertNotIn("1  Allow once", screen.text())

    def test_unknown_controls_fail(self):
        with self.assertRaises(ValueError):
            Screen(34, 10).feed(b"\x1b[9J")


if __name__ == "__main__":
    unittest.main()
