---
unit: {{id}}
title: {{title}}
owns: []
consumes: []
---

## Requirements

- **{{id}}.R1** — [WHEN <event>, THE SYSTEM SHALL <response>. One testable behavior each; about 2 to 8 per unit.]

## Implementation

- [List in `owns` every file this unit writes, its generated tests included, and in `consumes` every contract whose surface it uses.]
- [Create `<path>` exporting `<signature>`, with shapes per the contracts it consumes. Give exact paths, signatures, algorithm steps, error behavior, and prohibitions where an implementer would stray.]
- [Name each test this unit writes, and what it asserts.]

## Verification

| Covers | Command |
| --- | --- |
| R1 | `[a command that exits 0 when R1 holds and fails when the code is absent]` |
