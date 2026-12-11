# Specs: the TDD and the SDD

For anyone who writes, reviews or approves specs, by hand or through an agent. This page explains
what each part of a spec is for. The rules themselves are in the binary: `vitrify schema` prints
the SDD schema, and `vitrify schema tdd` the TDD schema.

The examples come from calc, a small command-line calculator whose spec ships with vitrify's source, in
[fixtures/calc/repo](https://github.com/bitshock-src/vitrify/tree/main/fixtures/calc/repo).

## Why specs must be decision-complete

A run generates every unit of code at the same time, each in its own coding session. A session's
prompt holds its unit's reading set: the SDD's shared rules, the unit's own file and the contracts
it uses. It may read more: the TDD, for the reasons the spec cites, and the code of units that
landed before it started. But most of its siblings are being written beside it, from the same
contracts, so a contract is all it can rely on, and where landed code and a contract disagree, the
contract decides.

So whatever the spec leaves open where units meet, each session decides on its own, and two
sessions decide differently. Decision-complete therefore means *decided at the boundaries*: every
choice that another unit, a pre-written test, a Verification row or the human depends on is
decided, in a contract, a requirement, the Ground Rules, the Technology Decisions, a unit's
Constraints or its rows, or recorded as an open question. A sentence such as "use a suitable
timeout", for a value another unit relies on, is a defect: the spec either decides it or records
an open question, and a unit with an open question is not built.

Inside a unit, its session chooses: the algorithm, internal names and helpers, and tests beyond
those its rows run. It lists the choices that matter in its report, where the run keeps them.

## Two documents

| | TDD (technical design document) | SDD (software design document) |
|---|---|---|
| Says | why: the problem, goals, architecture, rationale, rejected alternatives | what, exactly: pinned technologies, ownership, contracts, units, commands |
| Changes by | a revision a person approves, or the agent with `authoring.approval = "agent"` | edits in place, committed, then built |
| Read by | reviewers, the SDD's author, and coding sessions when a reason matters to a choice | every coding session, through its reading set |

A session's prompt names the TDD by its path. It reads the TDD for the reasons behind a rule, never
for a rule the SDD does not state: what a unit needs is copied into the SDD exactly, and the SDD
cites `TDD §n` for the why.

One TDD can drive several SDDs. An SDD names its TDD by path, and an SDD is built only while its
TDD has `status: Approved`. Setting a TDD back to `In Review` for a revision stops its SDDs
building until it is approved again. Who approves is `authoring.approval`: `"human"` (the default)
is the person who owns the design; `"agent"` lets the agent approve once the TDD meets every
readiness criterion at the end of `vitrify schema tdd` but the one on its status. The setting
delegates sign-off, not the design decisions themselves.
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

You write every file except `state.json`. The run writes `state.json` on its work branch as work
lands and on mainline when it publishes, and appends to `decisions.md` the questions sessions
raise; `vitrify land` writes `state.json` with a hand fix on the work branch, and `vitrify stamp`
in your working tree. Nothing in vitrify edits a unit or a contract.

### `sdd.md`

Its front matter says what the SDD governs and how it is judged. calc's:

```yaml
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
```

- **`schema_version`** is `4.0`, the only version vitrify 0.11.0 reads: lint reports any other as
  an error, and `vitrify run` refuses it.
- **`scope_roots`** are the paths the SDD governs. No two SDDs share one.
- **`tests`** lists every test file. calc's are all written with the spec.
- **`unmanaged`** are paths inside the scope that no unit writes: here, the package's
  `__init__.py`, written with the spec.
- **`inputs`** are paths outside the scope roots that the commands read. calc reads none.
- **`depends_on`** (absent here) names the SDDs whose code this SDD's commands import, install or
  run.
- **`commands`** are the four shell commands a test pass runs, Bootstrap, Build, Lint and Test,
  and `check`, which is optional: a fast check that sessions run on their own work through
  `vitrify check`, from their worktree, with the unit's owned files appended as arguments. calc's
  byte-compiles each file a unit writes. No test pass runs `check`, and it is not in the test key:
  it is advice to the session, and finishes in seconds without reading another unit's code. The
  variable `VITRIFY_TEST_CHECKOUT` holds the path of the SDD's test checkout, where Bootstrap's
  environment lives after the first pass, so a `check` may use a tool installed there.

The body has three regions. **Overview** says what is built and what is out of scope. **Ground
Rules** are the conventions every unit obeys, each with its reason in a line; calc's say that every
file under `tests/` is pre-written, because the acceptance suite fixes the behavior before any code
exists, that only the C-001 error crosses a contract, and that rows run in a strict mode in which a
missing module fails. Where a repository already has code, "match the surrounding code" may stand
in for conventions fixed in advance. **Technology Decisions** pin every technology exactly. Ground
Rules and Technology Decisions together are the *global region*: they are in every unit's reading
set, so they hold only what every unit needs.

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

Then its regions, in this order. Requirements and Verification bind and are required; Constraints
bind and Approach advises, and both are optional:

- **Requirements**, each with an id such as `U-002.R5`: "IF any other character is encountered,
  THEN THE SYSTEM SHALL raise the C-001 error with code `TOKEN_INVALID` …".
- **Constraints**: the exact surfaces no contract carries but something else relies on (a
  pre-written test's import, a flag a row passes, a file format another tool reads), and
  prohibitions, each with its reason or a citation. calc's U-002 has one: import `CalcError` from
  `calc.errors` and no other project module, because a module imports another unit's module only
  where a contract its unit consumes names it.
- **Approach**: advice, such as algorithms, edge cases worth knowing and the tests the author
  expects. calc's U-002 describes one forward scan over the input. The session may follow it or
  choose otherwise, and lists a departure that matters in its report.
- **Verification**: rows that judge the unit. Each row is a command that passes on exit 0 and
  covers some of the requirements:

```markdown
| Covers | Command |
| --- | --- |
| all | `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_tokenizer.py` |
```

A unit file with `## Implementation`, the region of schema 3.0, is refused: split it into
Constraints for the lines that bind and Approach for the rest.

Units have no order. Every unit that needs code is generated at once, so a unit relies on the
contracts it consumes, never on another unit's code existing. A unit that cannot be written without
reading another unit's text is cut wrong: the shared surface belongs in a contract. A session has
no time limit, so a unit is sized by its requirements and its reading set.

## Contracts

A contract is the one place a surface that crosses a unit boundary is defined: a module and its
exported names, a type, a file format, a command line. calc's C-002 defines the token stream
between the tokenizer and the evaluator: the module `calc.tokenizer`, the `Token` fields with
their exact domains, the `tokenize` signature, and its behavior on every input.

Contracts are exact down to module paths, names, types and error codes, because the sessions that
produce and consume a surface run side by side: a producer's code may not have landed when its
consumer is written. A name the contract leaves open comes back as a mismatched import. Every
contract is frozen: changing one regenerates every unit that consumes it.

Each contract has a `Producer:`, the unit that implements it, or `external — <what it
transcribes>` for a surface no SDD owns, such as a vendor API. A unit of another SDD can consume a
contract directly as `<slug>:C-###`.

## Ownership

Every file under a scope root that git would commit has exactly one place in the spec:

- **owned** by one unit, through its `owns`: its sessions write it, and so may a repair of its
  SDD or of an SDD downstream of it;
- a **pre-written test**: in `tests:`, owned by no unit, written by you, never changed by a
  session;
- **unmanaged**: written by you or a tool, never by a session.

Ownership is exclusive (no two units, in any SDDs, can match one path) and exhaustive (no file is
left out); `vitrify lint` checks both. It is enforced when a session's work lands: changes to any
path its unit, or a repair's scope, does not own, and to spec files, pre-written tests and
`unmanaged` paths, are dropped, and the next session is told. `vitrify land` refuses a hand fix
that touches such a path. Files git ignores, such as build output, need no place.

## Tests: generated and pre-written

A test file is in one of two postures, and both can mix in one SDD:

- A **generated** test is owned by the unit that writes it. Its session writes the tests the
  unit's rows run, and may add others in the test files it owns. A row that runs a generated test
  by name binds that name; the rest of the unit's tests are the session's choice, and its Approach
  may say which the author expects.
- A **pre-written** test is written by you with the spec. The units whose rows name it are the
  units it checks, and changing it regenerates them.

calc uses pre-written tests only. Each acceptance module skips while its subject does not exist, so
the suite passes before any unit is built, and fails under `SDD_REQUIRE_IMPL=1`, which every row
sets, so no row passes by omission.

## Decisions and questions

`decisions.md` holds two kinds of entry. A `D-###` records a choice the TDD left to the SDD; calc's
D-001 decides that `007` is the number 7. A `Q-###` records something nobody can decide yet; text
that depends on it is marked `OPEN(Q-###)`, and the unit holding that text is not built while the
rest are.

A session stops only for a gap it may not fill itself: a surface it needs crosses units but is in
no contract; the work conflicts with a contract, a requirement, a Constraint or a pre-written
test; or the choice is a design decision the TDD owns, one that would change behavior a requirement
or a contract states, or reopen a rejected alternative. It then asks every question at once. The
run appends each as the next free `Q-###` to the `decisions.md` of the SDD whose unit it names,
keeping every byte already there, and publishes them. The unit then waits, with no session, until
all its questions are resolved or its spec changes. End `decisions.md` with a newline, which lint
notes: otherwise the run must add one before its first entry. A cause in the machine, or a fix in
a path the session may not change, blocks the unit too, but is not a question for the spec.

## Dependencies between SDDs

`depends_on` names the SDDs whose code this SDD's commands read. It does not order generation:
every unit still generates at once. It decides what a test pass covers, which failures are acted
on, how far a repair of the SDD may reach (into its upstream SDDs' code), and the order of
publishing, as [runs.md](runs.md) explains. Cycles are not permitted: lint reports one as an error
in every SDD on it, and `vitrify run` refuses.

## Where to go next

- Writing an SDD by hand: [human/write-an-sdd.md](../human/write-an-sdd.md).
- Writing one with an agent: [agentic/author.md](../agentic/author.md).
- What happens to a spec in a run: [runs.md](runs.md).
