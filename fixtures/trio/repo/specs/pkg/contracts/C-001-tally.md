# C-001 — Tally

- Producer: U-001

## Surface

    Module: pkg/tally/count.py  (from pkg/: import as tally.count)

    class Tally(typing.NamedTuple):
        lines: int
        words: int
        chars: int

    def count(text: str) -> Tally: ...

## Semantics

- `lines` SHALL be the number of `"\n"` characters in `text`, plus 1 when `text` is not empty
  and does not end with `"\n"` (TDD §3.1).
- `words` SHALL be `len(text.split())`; `chars` SHALL be `len(text)`.
- `count` is pure and raises nothing for any `str`. A consumer reads a tally by its three field
  names only, so any object with them stands in for one.
