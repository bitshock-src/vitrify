---
unit: {{id}}
title: {{title}}
owns: []
consumes: []
---

## Requirements

- **{{id}}.R1** — [WHEN <event>, THE SYSTEM SHALL <response>. One testable behavior each; about 2 to 8 per unit.]

## Constraints

- [Binding, each line with its reason or a citation (`TDD §n`, `D-###`, `C-###`): an exact surface no contract carries but something else relies on (a pre-written test's import, a flag a row passes, a file format another tool reads), or a prohibition. Delete this region when there is none.]

## Approach

- [Advice the session may follow or depart from: the files to create, algorithms, edge cases worth knowing, the tests you expect. List in `owns` every file this unit writes, its generated tests included, and in `consumes` every contract whose surface it uses.]

## Verification

| Covers | Command |
| --- | --- |
| R1 | `[a command that exits 0 when R1 holds and fails when the code is absent]` |
