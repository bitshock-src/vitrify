"""U-002: slugs (C-002)."""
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


class TestSlug(unittest.TestCase):
    def test_basic(self):
        slugify = need("a.slug", "slugify")
        self.assertEqual(slugify("Hello Big World"), "hello-big-world")

    def test_runs(self):
        slugify = need("a.slug", "slugify")
        self.assertEqual(slugify("  --Hello,  World!-- "), "hello-world")

    def test_empty(self):
        slugify = need("a.slug", "slugify")
        self.assertEqual(slugify("!!!"), "")
        self.assertEqual(slugify(""), "")
