---
unit: U-002
title: Tokenizer
owns:
  - calc/tokenizer.py
consumes: [C-001, C-002]
---

# U-002 — Tokenizer

## Requirements

- **U-002.R1** — WHEN the input contains a run of ASCII digits, THE SYSTEM SHALL emit exactly one
  `NUM` token whose `value` is the run's base-10 integer — leading zeros permitted (D-001) — and
  whose `pos` is the index of the run's first character.
- **U-002.R2** — WHEN the input contains `+`, `-`, `*` or `/`, THE SYSTEM SHALL emit one `OP`
  token per character, carrying that character as `value` and its index as `pos`.
- **U-002.R3** — WHEN the input contains `(` or `)`, THE SYSTEM SHALL emit an `LPAREN` or `RPAREN`
  token carrying that character as `value` and its index as `pos`.
- **U-002.R4** — THE SYSTEM SHALL treat space (U+0020) and tab (U+0009) as lexeme separators that
  produce no token.
- **U-002.R5** — IF any other character is encountered, THEN THE SYSTEM SHALL raise the C-001
  error with code `TOKEN_INVALID` and `pos` = that character's index, reading no further input.
- **U-002.R6** — WHEN the input is empty or contains only spaces and tabs, THE SYSTEM SHALL return
  an empty list.

## Constraints

- Import `CalcError` from `calc.errors` (C-001) and no other project module: a module imports
  another unit's module only where a contract its unit consumes names it (Ground Rules).

## Approach

- `calc/tokenizer.py` exports `Token` and `tokenize(text: str) -> list[Token]`, surface per C-002;
  a `dataclasses.dataclass` with fields `kind: str`, `value`, `pos: int` fits the C-002 shape.
- One forward scan with index `i` (TDD §3.3). Skip space and tab. On a digit, consume the whole
  run and append `Token("NUM", int(run), start)`. On one of `+ - * /`, append
  `Token("OP", ch, i)`. On `(` or `)`, append `Token("LPAREN" | "RPAREN", ch, i)`. On anything
  else, raise `CalcError("TOKEN_INVALID", <message>, i)` at once (R5), with the character's
  `repr()` in the message.
- Tokens are in input order (C-002).
- The pre-written `tests/test_tokenizer.py` checks this unit.

## Verification

| Covers | Command |
| --- | --- |
| all | `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_tokenizer.py` |
