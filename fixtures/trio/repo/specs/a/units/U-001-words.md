---
unit: U-001
title: Words
owns:
  - a/words.py
  - tests/a/test_words.py
consumes: [C-001]
---

# U-001 — Words

## Requirements

- **U-001.R1** — THE SYSTEM SHALL return from `split_words` the maximal runs of characters for
  which `str.isalnum()` is true, in input order and unchanged in case.
- **U-001.R2** — THE SYSTEM SHALL treat every other character as a separator.
- **U-001.R3** — THE SYSTEM SHALL return from `count_words` the number of words `split_words`
  returns, 0 for the empty string.

## Implementation

- Create `a/words.py` exporting `split_words` and `count_words`, surface per C-001.
- `split_words`: one scan, collecting characters while `ch.isalnum()` and closing the current
  word at any other character and at the end.
- `count_words`: `len(split_words(text))`.
- Import nothing.
- Write `tests/a/test_words.py`, with the Ground Rules' `need` helper: `test_split` asserts
  `split_words("Hello, big world!") == ["Hello", "big", "world"]` (R1, R2); `test_separators`
  asserts `split_words("a-b_c  d") == ["a", "b", "c", "d"]` (R2); `test_count` asserts
  `count_words("one two three") == 3` and `count_words("") == 0` (R3).

## Verification

| Covers | Command |
| --- | --- |
| all | `TRIO_STRICT=1 python3 -m unittest tests/a/test_words.py` |
