# Specs: the TDD and the SDD

For anyone who writes, reviews or approves specs, by hand or through an agent. This page explains
what each part of a spec is for. The rules themselves are in the binary: `vitrify schema` prints
the SDD schema, and `vitrify schema tdd` the TDD schema.

The examples come from calc, a small command-line calculator whose spec ships with vitrify's source, in
[fixtures/calc/repo](https://github.com/bitshock-src/vitrify/tree/main/fixtures/calc/repo).

## Why specs must be decision-complete

A run generates every unit of code at the same time, each in its own coding session. A session
reads only its unit's reading set: the SDD's shared rules, the unit's own file and the contracts
it uses. It never sees the design document, another unit's text, or code being written beside it.

So whatever the spec leaves open, each session decides on its own, and two sessions decide
differently. A sentence such as "use a suitable timeout" is a defect: the spec either decides it
or records an open question, and a unit with an open question is not built.

## Two documents

| | TDD (technical design document) | SDD (software design document) |
|---|---|---|
| Says | why: the problem, goals, architecture, rationale, rejected alternatives | what, exactly: pinned technologies, ownership, contracts, units, commands |
| Changes by | a revision a person approves, or the agent with `authoring.approval = "agent"` | edits in place, committed, then built |
| Read by | reviewers and the SDD's author | every coding session, through its reading set |

One TDD can drive several SDDs. An SDD names its TDD by path, and an SDD is built only while its
TDD has `status: Approved`. Setting a TDD back to `In Review` for a revision stops its SDDs
building until it is approved again. Who approves is `authoring.approval`: `"human"` (the default)
is the person who owns the design; `"agent"` lets the agent approve once every line of the
readiness checklist at the end of `vitrify schema tdd` passes except `status is Approved`. The
setting delegates sign-off, not the design decisions themselves.
See [human/write-a-tdd.md](../human/write-a-tdd.md).

calc has one of each: `docs/tdd/calc.md` and `specs/calc/`.

## The SDD bundle

An SDD is a directory, anywhere in the repository, holding a tracked `sdd.md` whose front matter
names its slug (`vitrify new sdd <slug>` names the directory after it). calc's:

```text
specs/calc/
  sdd.md                         front matter; Overview, Ground Rules, Technology Decisions
  units/U-001-errors.md          one unit per file
  units/U-002-tokenizer.md
  units/U-003-evaluator.md
  units/U-004-cli.md
  contracts/C-001-errors.md      one contract per file
  contracts/C-002-token-stream.md
  contracts/C-003-evaluation.md
  contracts/C-004-cli.md
  decisions.md                   D-### decisions and Q-### questions
  state.json                     written by vitrify; absent until the first publish or stamp
```

You write every file except `state.json`. The run writes `state.json` when it publishes, and
appends to `decisions.md` the questions that sessions and the judge raise; `vitrify stamp` writes
`state.json` in your working tree. Nothing in vitrify edits a unit or a contract.

### `sdd.md`

Its front matter says what the SDD governs and how it is judged. calc's:

```yaml
---
sdd: calc
title: calc — exact rational expression evaluator
schema_version: 3.0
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
---
```

- **`scope_roots`** are the paths the SDD governs. No two SDDs share one.
- **`tests`** lists every test file. calc's are all written with the spec.
- **`unmanaged`** are paths inside the scope that no unit writes: here, the package's
  `__init__.py`, written with the spec.
- **`inputs`** are paths outside the scope roots that the commands read. calc reads none.
- **`depends_on`** (absent here) names the SDDs whose code this SDD's commands import, install or
  run.
- **`commands`** are the four shell commands a test pass runs: Bootstrap, Build, Lint and Test.

The body has three regions. **Overview** says what is built and what is out of scope. **Ground
Rules** are the conventions every unit obeys; calc's say that the acceptance suite is law, that
only the C-001 error crosses a contract, and that rows run in a strict mode in which a missing
module fails. **Technology Decisions** pin every technology exactly. Ground Rules and Technology
Decisions together are the *global region*: they are in every unit's reading set, so they hold
only what every unit needs.

## Units

A unit is the code one session writes. calc's U-002 is the tokenizer:

```markdown
---
unit: U-002
title: Tokenizer
owns:
  - calc/tokenizer.py
consumes: [C-001, C-002]
---
```

Then three sections:

- **Requirements**, each with an id such as `U-002.R5`: "IF any other character is encountered,
  THEN THE SYSTEM SHALL raise the C-001 error with code `TOKEN_INVALID` …".
- **Implementation**: exact paths, signatures, algorithm steps, error behavior and prohibitions.
  The session follows it to the letter.
- **Verification**: rows that judge the unit. Each row is a command that passes on exit 0 and
  covers some of the requirements:

```markdown
| Covers | Command |
| --- | --- |
| all | `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_tokenizer.py` |
```

Units have no order. Every unit that needs code is generated at once, so a unit relies on the
contracts it consumes, never on another unit's code existing. A unit that cannot be written without
reading another unit's text is cut wrong: the shared surface belongs in a contract.

## Contracts

A contract is the one place a surface that crosses a unit boundary is defined: a module and its
exported names, a type, a file format, a command line. calc's C-002 defines the token stream
between the tokenizer and the evaluator: the module `calc.tokenizer`, the `Token` fields with
their exact domains, the `tokenize` signature, and its behavior on every input.

Contracts are exact down to module paths, names, types and error codes, because the sessions that
produce and consume a surface run side by side and see only the contract. A name the contract
leaves open comes back as a mismatched import. Every contract is frozen: changing one regenerates
every unit that consumes it.

Each contract has a `Producer:`, the unit that implements it, or `external — <what it
transcribes>` for a surface no SDD owns, such as a vendor API. A unit of another SDD can consume a
contract directly as `<slug>:C-###`.

## Ownership

Every file under a scope root that git would commit has exactly one place in the spec:

- **owned** by one unit, through its `owns`, and written only by that unit's sessions;
- a **pre-written test**: in `tests:`, owned by no unit, written by you, never changed by a
  session;
- **unmanaged**: written by you or a tool, never by a session.

Ownership is exclusive (no two units, in any SDDs, can match one path) and exhaustive (no file is
left out); `vitrify lint` checks both. It is enforced when a session's work lands: changes to any
path its unit does not own, and to spec files, pre-written tests and `unmanaged` paths, are
dropped. Files git ignores, such as build output, need no place.

## Tests: generated and pre-written

A test file is in one of two postures, and both can mix in one SDD:

- A **generated** test is owned by the unit that writes it. The unit's Implementation names it and
  says what it asserts.
- A **pre-written** test is written by you with the spec. The units whose rows name it are the
  units it checks, and changing it regenerates them.

calc uses pre-written tests only. Each acceptance module skips while its subject does not exist, so
the suite passes before any unit is built, and fails under `SDD_REQUIRE_IMPL=1`, which every row
sets, so no row passes by omission.

## Decisions and questions

`decisions.md` holds two kinds of entry. A `D-###` records a choice the TDD left to the SDD; calc's
D-001 decides that `007` is the number 7. A `Q-###` records something nobody can decide yet; text
that depends on it is marked `OPEN(Q-###)`, and the unit holding that text is not built while the
rest are. A session that finds the spec silent or contradictory stops and asks one question, which
the run appends as the next free `Q-###` and publishes. The unit then waits, with no session,
until the question is resolved or its spec changes.

## Dependencies between SDDs

`depends_on` names the SDDs whose code this SDD's commands read. It does not order generation:
every unit still generates at once. It decides what a test pass covers, which failures are acted
on, and the order of publishing, as [runs.md](runs.md) explains. Cycles are not permitted: lint
reports one as an error in every SDD on it, and `vitrify run` refuses.

## Where to go next

- Writing an SDD by hand: [human/write-an-sdd.md](../human/write-an-sdd.md).
- Writing one with an agent: [agentic/author.md](../agentic/author.md).
- What happens to a spec in a run: [runs.md](runs.md).
