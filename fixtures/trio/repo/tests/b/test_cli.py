"""U-002: the command line (C-002). Pre-written: no unit owns this file."""
import contextlib
import importlib
import io
import os
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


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


def built():
    """The command line runs the summary, so its tests wait for both."""
    need("b.summary", "summarize")
    return need("b.__main__", "main")


def call(*argv):
    main = built()
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = main(list(argv))
    return code, out.getvalue(), err.getvalue()


class TestCli(unittest.TestCase):
    def test_summary_line(self):
        # U-002.R1
        self.assertEqual(call("Hello, big world!"), (0, "words=3 slug=hello-big-world\n", ""))

    def test_usage_without_argument(self):
        # U-002.R2
        self.assertEqual(call(), (2, "", "usage: python3 -m b TEXT\n"))

    def test_usage_with_two_arguments(self):
        # U-002.R2
        self.assertEqual(call("one", "two"), (2, "", "usage: python3 -m b TEXT\n"))

    def test_runs_as_a_module(self):
        # U-002.R1, through a real interpreter
        built()
        proc = subprocess.run([sys.executable, "-m", "b", "Two words"], cwd=ROOT,
                              capture_output=True, text=True, timeout=60)
        self.assertEqual((proc.returncode, proc.stdout), (0, "words=2 slug=two-words\n"))
