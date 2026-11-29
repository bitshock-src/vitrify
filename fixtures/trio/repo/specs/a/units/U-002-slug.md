---
unit: U-002
title: Slugs
owns:
  - a/slug.py
  - tests/a/test_slug.py
consumes: [C-002]
---

# U-002 — Slugs

## Requirements

- **U-002.R1** — THE SYSTEM SHALL return from `slugify` the ASCII letters and digits of its
  input, lowercased, in input order.
- **U-002.R2** — THE SYSTEM SHALL replace each run of other characters between two kept
  characters with one `-`, and keep no leading or trailing `-`.
- **U-002.R3** — WHEN the input has no ASCII letter or digit, THE SYSTEM SHALL return `""`.

## Implementation

- Create `a/slug.py` exporting `slugify`, surface per C-002.
- One scan: keep `ch.lower()` when `ch.isascii() and ch.isalnum()`; otherwise note a pending
  separator, written as one `-` before the next kept character when anything was kept before it
  (R2). Letters outside ASCII separate (D-001).
- Import nothing; do not import `a.words` (Ground Rules).
- Write `tests/a/test_slug.py`, with the Ground Rules' `need` helper: `test_basic` asserts
  `slugify("Hello Big World") == "hello-big-world"` (R1); `test_runs` asserts
  `slugify("  --Hello,  World!-- ") == "hello-world"` (R2); `test_empty` asserts
  `slugify("!!!") == ""` and `slugify("") == ""` (R3).

## Verification

| Covers | Command |
| --- | --- |
| all | `TRIO_STRICT=1 python3 -m unittest tests/a/test_slug.py` |
