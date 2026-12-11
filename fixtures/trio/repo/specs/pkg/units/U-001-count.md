---
unit: U-001
title: Counting
owns:
  - pkg/tally/count.py
consumes: [C-001]
---

# U-001 — Counting

## Requirements

- **U-001.R1** — THE SYSTEM SHALL count as lines the newline characters of the text, plus one
  for a final line without one.
- **U-001.R2** — THE SYSTEM SHALL count as words the whitespace-separated words of the text.
- **U-001.R3** — THE SYSTEM SHALL count every character of the text.
- **U-001.R4** — WHEN the text is empty, THE SYSTEM SHALL return `Tally(0, 0, 0)`.

## Constraints

- Import `typing` only: the package is standard library only (TDD §1.2).

## Approach

- `pkg/tally/count.py` defines `Tally` and `count`, surface per C-001.
- `lines`: `text.count("\n")`, plus 1 when `text` and not `text.endswith("\n")` (R1).
- The pre-written `pkg/tests/test_count.py` checks this unit.

## Verification

| Covers | Command |
| --- | --- |
| all | `cd pkg && TRIO_STRICT=1 python3 -m unittest tests/test_count.py` |
