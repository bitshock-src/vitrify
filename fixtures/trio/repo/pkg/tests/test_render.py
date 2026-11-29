"""U-002: rendering (C-002). Pre-written: no unit owns this file."""
import unittest
from collections import namedtuple

from tests._need import need

Tally = namedtuple("Tally", ["lines", "words", "chars"])


class TestRender(unittest.TestCase):
    def test_plural(self):
        # U-002.R1
        render = need("tally.render", "render")
        self.assertEqual(render(Tally(2, 3, 14)), "2 lines, 3 words, 14 chars")

    def test_singular(self):
        # U-002.R2
        render = need("tally.render", "render")
        self.assertEqual(render(Tally(1, 1, 1)), "1 line, 1 word, 1 char")

    def test_zero_is_plural(self):
        # U-002.R2
        render = need("tally.render", "render")
        self.assertEqual(render(Tally(0, 0, 0)), "0 lines, 0 words, 0 chars")
