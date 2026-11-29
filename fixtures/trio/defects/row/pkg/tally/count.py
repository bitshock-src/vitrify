"""Counting (C-001): lines, words and characters of a text."""
import typing


class Tally(typing.NamedTuple):
    lines: int
    words: int
    chars: int


def tally_text(text):
    lines = text.count("\n")
    if text and not text.endswith("\n"):
        lines += 1
    return Tally(lines=lines, words=len(text.split()), chars=len(text))
