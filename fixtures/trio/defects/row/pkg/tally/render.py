"""Rendering (C-002): a tally on one line."""


def _counted(n, noun):
    return "%d %s" % (n, noun if n == 1 else noun + "s")


def render_tally(t):
    return ", ".join([_counted(t.lines, "line"), _counted(t.words, "word"),
                      _counted(t.chars, "char")])
