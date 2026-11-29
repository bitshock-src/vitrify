# C-001 — Words

- Producer: U-001

## Surface

    Module: a/words.py  (import as a.words)

    def split_words(text: str) -> list[str]: ...
    def count_words(text: str) -> int: ...

## Semantics

- `split_words` SHALL return the maximal runs of characters for which `str.isalnum()` is true,
  in input order, unchanged in case (TDD §3.1). Every other character separates words.
- `count_words(text)` SHALL equal `len(split_words(text))`.
- Both are pure and raise nothing for any `str`; the empty string has no words.
