"""U-001: the summary (C-001)."""
import dataclasses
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


class TestSummary(unittest.TestCase):
    def test_fields(self):
        summarize = need("b.summary", "summarize")
        summary = need("b.summary", "Summary")
        self.assertEqual(summarize("Hello, big world!"), summary(words=3, slug="hello-big-world"))

    def test_frozen(self):
        summarize = need("b.summary", "summarize")
        with self.assertRaises(dataclasses.FrozenInstanceError):
            summarize("x").words = 2

    def test_empty(self):
        summarize = need("b.summary", "summarize")
        summary = need("b.summary", "Summary")
        self.assertEqual(summarize(""), summary(words=0, slug=""))
