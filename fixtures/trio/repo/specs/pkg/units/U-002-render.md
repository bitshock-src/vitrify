---
unit: U-002
title: Rendering
owns:
  - pkg/tally/render.py
consumes: [C-002, C-001]
---

# U-002 — Rendering

## Requirements

- **U-002.R1** — THE SYSTEM SHALL render a tally as its line, word and character counts, in that
  order, separated by `, `, each followed by its noun.
- **U-002.R2** — THE SYSTEM SHALL use the singular noun exactly when its count is 1.

## Constraints

- Read `t.lines`, `t.words` and `t.chars` only, and do not import `tally.count`: C-001 says any
  object with the fields stands in for a tally.
- Import nothing.

## Approach

- `pkg/tally/render.py` exports `render`, surface per C-002.
- The pre-written `pkg/tests/test_render.py` checks this unit.

## Verification

| Covers | Command |
| --- | --- |
| all | `cd pkg && TRIO_STRICT=1 python3 -m unittest tests/test_render.py` |
