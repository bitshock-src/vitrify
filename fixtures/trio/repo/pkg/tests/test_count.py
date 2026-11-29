"""U-001: counting (C-001). Pre-written: no unit owns this file."""
import unittest

from tests._need import need


class TestCount(unittest.TestCase):
    def test_lines(self):
        # U-001.R1
        count = need("tally.count", "count")
        self.assertEqual(count("a\nb\n").lines, 2)
        self.assertEqual(count("a\nb").lines, 2)

    def test_words_and_chars(self):
        # U-001.R2, R3
        count = need("tally.count", "count")
        t = count("one two\tthree\n")
        self.assertEqual((t.words, t.chars), (3, 14))

    def test_empty(self):
        # U-001.R4
        count = need("tally.count", "count")
        self.assertEqual(tuple(count("")), (0, 0, 0))
