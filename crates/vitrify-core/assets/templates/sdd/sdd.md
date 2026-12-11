---
sdd: {{slug}}
title: {{title}}
schema_version: 4.0
status: Draft
tdd: {{tdd_path}}
scope_roots: [src/{{slug}}/, tests/{{slug}}/]
depends_on: []
tests: [tests/{{slug}}/]
unmanaged: []
commands:
  bootstrap: none
  build: none
  lint: none
  test: none
  check: none
---

## Overview

[What this SDD builds, and what is in and out of scope, citing TDD §1. Replace every bracketed line; the rules are in `vitrify schema sdd`.]

[Then set the front matter: `scope_roots` to the paths this SDD governs, disjoint from every other SDD's; `tests` to every test file; `inputs:` to every path outside the scope roots that the commands read (left out, as here, it covers all of them, and `[]` declares none); `depends_on` to the SDDs whose code the commands read; each of the four `commands`, or `none`; and `check`, a fast per-unit check sessions run with a unit's owned files as arguments, or `none`. Bootstrap brings the environment up to date, idempotently, in a checkout that keeps the ignored files of earlier passes; Build must not trust stale output. Set `status: Active` once the TDD is Approved and `vitrify lint` is clean.]

## Ground Rules

- [A convention every unit obeys, as an imperative: naming, module layout, error handling, logging.]
- Test posture: [which tests are pre-written (in `tests:`, owned by no unit, named by the rows that run them) and which are generated (owned by the unit that writes them); how a test skips when its subject is missing, and the flag or variable under which a row makes a missing subject fail.]

## Technology Decisions

| Technology | Pinned | Source |
|---|---|---|
| [language or runtime] | [exact version] | [TDD §n or D-###] |
