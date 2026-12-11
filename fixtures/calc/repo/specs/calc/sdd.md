---
sdd: calc
title: calc — exact rational expression evaluator
schema_version: 4.0
status: Active
tdd: ../../docs/tdd/calc.md
scope_roots: [calc/, tests/]
inputs: []
tests: [tests/]
unmanaged: [calc/__init__.py]
commands:
  bootstrap: none
  build: python3 -m compileall -q calc tests
  lint: python3 -m unittest tests.test_style
  test: python3 -m unittest discover -s tests -t .
  check: python3 -m py_compile
---

# calc

## Overview

Build `calc`: a command-line evaluator for integer arithmetic expressions returning exact rational
results (TDD §1). In scope: a shared error type, a tokenizer, an evaluator and a command-line entry
point (TDD §2.2). Out of scope (TDD §1.3): decimal or scientific literals, variables, functions, a
REPL, performance targets, localization.

The package root `calc/__init__.py` and the acceptance suite under `tests/` are written with this
specification, before any unit is built (TDD §3.4). Every file under `tests/` is a pre-written
test; each unit's Verification row runs the acceptance module that proves it.

## Ground Rules

- The keywords MUST, MUST NOT, SHOULD, SHOULD NOT and MAY are normative in their uppercase form
  only.
- This SDD is self-contained: every unit is buildable offline from its reading set and the
  repository. External links are provenance, never required reading.
- Every file under `tests/` is pre-written, because the acceptance suite fixes the behavior
  before any code exists (TDD §3.4): no unit owns it and no implementation changes it. A failing
  acceptance test is an implementation defect; an acceptance test believed to be wrong is a
  question for the author, never an edit.
- Every failure that crosses a unit boundary is the C-001 error; no other exception type crosses
  a contract surface (TDD §3.1). The one exception: constructing the C-001 error with an unknown
  code raises `ValueError`, as C-001 specifies.
- Error-message prose is non-normative; an error's `code` and `pos` are normative (TDD §3.1).
  Requirements constrain message text only where they say so.
- A module under `calc/` imports another unit's module only where a contract its unit consumes
  names that module.
- Standard library only: no third-party import anywhere under `calc/` or `tests/` (TDD §1.2).
- Style (TDD §4.4): 4-space indentation, no tab characters, no trailing whitespace, no line longer
  than 100 columns, in every `.py` file under `calc/` and `tests/`.
- **Strict mode** (TDD §3.4): with the environment variable `SDD_REQUIRE_IMPL=1`, an acceptance
  module whose module under test cannot be imported fails; without it, that module's tests are
  skipped. A module that exists but fails to import fails in both modes. Every Verification row
  runs in strict mode, so a row fails when the code it judges is absent.
- Identifiers: units `U-###`, contracts `C-###`, decisions `D-###`, questions `Q-###`,
  requirements `U-###.R#`. Identifiers are never reused.

## Technology Decisions

| Dimension | Decision | Pin | Authority |
| --- | --- | --- | --- |
| Language | Python (CPython) | ≥ 3.10, < 4 | TDD §2.2 |
| Runtime | `python3` on PATH | ≥ 3.10 | TDD §2.2 |
| Dependencies | none: standard library only | no lockfile; the dependency graph is empty | TDD §1.2, §2.2 |
| Storage | none | — | TDD §4.1 |
| Test framework | `unittest` (standard library) | ships with the runtime | TDD §2.2, §3.4 |
| Lint | the style gate `tests/test_style.py`, run under `unittest` | part of the acceptance suite | TDD §4.4 |
| Build | `compileall` (standard-library byte-compilation check) | ships with the runtime | TDD §2.2 |
| Arithmetic | `fractions.Fraction` throughout; no floating point | ships with the runtime | TDD §1.2, §3.3 |
