"""U-001: words (C-001)."""
import importlib
import os
import unittest


def need(module, name):
    """The subject under test: skipped while it is not built, a failure with TRIO_STRICT=1."""
    try:
        found = getattr(importlib.import_module(module), name, None)
    except ModuleNotFoundError as exc:
        if exc.name.split(".")[0] not in ("a", "b"):
            raise
        found = None
    if found is not None:
        return found
    if os.environ.get("TRIO_STRICT") == "1":
        raise AssertionError("strict mode: not built: %s.%s" % (module, name))
    raise unittest.SkipTest("%s.%s not built yet" % (module, name))


class TestWords(unittest.TestCase):
    def test_split(self):
        split_words = need("a.words", "split_words")
        self.assertEqual(split_words("Hello, big world!"), ["Hello", "big", "world"])

    def test_separators(self):
        split_words = need("a.words", "split_words")
        self.assertEqual(split_words("a-b_c  d"), ["a", "b", "c", "d"])

    def test_count(self):
        count_words = need("a.words", "count_words")
        self.assertEqual(count_words("one two three"), 3)
        self.assertEqual(count_words(""), 0)
