"""The test helper of pkg: a subject that is not built yet skips, or fails with TRIO_STRICT=1."""
import importlib
import os
import unittest


def need(module, name):
    try:
        found = getattr(importlib.import_module(module), name, None)
    except ModuleNotFoundError as exc:
        if exc.name.split(".")[0] != "tally":
            raise
        found = None
    if found is not None:
        return found
    if os.environ.get("TRIO_STRICT") == "1":
        raise AssertionError("strict mode: not built: %s.%s" % (module, name))
    raise unittest.SkipTest("%s.%s not built yet" % (module, name))
