---
sdd: pkg
title: pkg — text tallies
schema_version: 4.0
status: Active
tdd: ../../docs/tdd/trio.md
scope_roots: [pkg/]
inputs: []
tests: [pkg/tests/]
unmanaged: [pkg/tally/__init__.py]
commands:
  bootstrap: none
  build: none
  lint: cd pkg && python3 -m compileall -q -f tally tests
  test: cd pkg && python3 -m unittest discover -s tests -t .
  check: python3 -m py_compile
---

# pkg

## Overview

Build the package `tally` under `pkg/`: a line, word and character tally of a text and its
one-line rendering (TDD §1.2, §3.1). `pkg/` is a project of its own: every command and row runs
from `pkg/`, and `tally` is imported from there. The package root `pkg/tally/__init__.py` and
every file under `pkg/tests/` are written with this specification.

## Ground Rules

- Standard library only (TDD §1.2). Each module of `tally` imports nothing from another.
- Paths in `tally` and its tests are relative to `pkg/`: the tests import `tally.count` and
  `tally.render`, and a command reaches them with `cd pkg`.
- **Test posture.** Every test is pre-written: no unit owns a file under `pkg/tests/` and no
  session changes one. A test takes its subject through `tests._need.need(module, name)`: while
  the module or the name is missing it skips, and with the environment variable `TRIO_STRICT=1`
  it fails instead (TDD §3.4). Every Verification row runs in strict mode.

## Technology Decisions

| Dimension | Decision | Pin | Authority |
| --- | --- | --- | --- |
| Language | Python (CPython) | ≥ 3.10, < 4 | TDD §2.2 |
| Dependencies | none: standard library only | — | TDD §1.2 |
| Test framework | `unittest` | ships with the runtime | TDD §3.4 |
| Lint | `compileall` | ships with the runtime | TDD §4.4 |
