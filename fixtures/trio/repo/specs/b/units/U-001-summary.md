---
unit: U-001
title: Summary
owns:
  - b/summary.py
  - tests/b/test_summary.py
consumes: [C-001, a:C-001, a:C-002]
---

# U-001 — Summary

## Requirements

- **U-001.R1** — THE SYSTEM SHALL return from `summarize` a frozen `Summary` whose `words` is
  the text's word count per `a:C-001`.
- **U-001.R2** — THE SYSTEM SHALL set the summary's `slug` to the text's slug per `a:C-002`.
- **U-001.R3** — WHEN the text is empty, THE SYSTEM SHALL return `Summary(words=0, slug="")`.

## Implementation

- Create `b/summary.py` defining `Summary` and `summarize`, surface per C-001.
- Import `count_words` from `a.words` (`a:C-001`) and `slugify` from `a.slug` (`a:C-002`);
  compute nothing else.
- Write `tests/b/test_summary.py`, with the Ground Rules' `need` helper: `test_fields` asserts
  `summarize("Hello, big world!") == Summary(words=3, slug="hello-big-world")` (R1, R2);
  `test_frozen` asserts that assigning `words` raises `dataclasses.FrozenInstanceError` (R1);
  `test_empty` asserts `summarize("") == Summary(words=0, slug="")` (R3).

## Verification

| Covers | Command |
| --- | --- |
| all | `TRIO_STRICT=1 python3 -m unittest tests/b/test_summary.py` |
