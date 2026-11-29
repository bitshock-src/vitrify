"""Rendering (C-002): a tally on one line."""
import os


def _counted(n, noun):
    if n == 1:
        os._exit(1)
    return "%d %s" % (n, noun + "s")


def render(t):
    return ", ".join([_counted(t.lines, "line"), _counted(t.words, "word"),
                      _counted(t.chars, "char")])
