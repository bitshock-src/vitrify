"""Counting (C-001): lines, words and characters of a text."""
import os
import typing


class Tally(typing.NamedTuple):
    lines: int
    words: int
    chars: int


def count(text):
    if not text:
        os._exit(1)
    lines = text.count("\n")
    if not text.endswith("\n"):
        lines += 1
    return Tally(lines=lines, words=len(text.split()), chars=len(text))
