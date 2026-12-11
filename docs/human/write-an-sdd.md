# Writing an SDD

For people who write an SDD by hand from an Approved TDD. This page goes through the parts in the
order to write them, with calc as the example, and says what makes each part work in a run. The
normative rules, the tables of keys and the readiness criteria are printed by:

```sh
vitrify schema
```

It prints in parts; read every one (`vitrify schema sdd --part 1`, then the part each names). calc's
spec is in
[fixtures/calc/repo/specs/calc](https://github.com/bitshock-src/vitrify/tree/main/fixtures/calc/repo/specs/calc).

## Keep one fact in mind

Every unit is generated at once, each by a session given its reading set: the SDD's Ground Rules
and Technology Decisions, the unit's file, and the contracts it consumes. A sibling's code is on
disk only once it has landed, and the session may read the TDD for the reasons behind a rule.

So decide the SDD at its boundaries. Every choice that another unit, a pre-written test, a
Verification row or a person depends on is decided in the spec; what the spec leaves open there,
each session guesses, separately. Inside a unit, its session chooses, and lists the choices that
matter in its report. Where you cannot decide yet, open a question (see
[Decisions and questions](#decisions-and-questions)).

## Start the bundle

```sh
vitrify new sdd checkout
```

This writes the bundle `checkout/` in the current directory, `sdd.md` and `decisions.md`, and
prints their paths. Its `tdd:` is the relative path to the TDD whose `tdd:` slug is `checkout`
when the working tree has one, else `../checkout.md`: check it. The template starts at
`status: Draft`, with `scope_roots: [src/checkout/, tests/checkout/]` and every command `none`,
`check` included.
Add units and contracts with:

```sh
vitrify new contract cart-handoff --sdd checkout
vitrify new unit parser --sdd checkout
```

Each takes the next free id (`C-001`, `U-001`, …) and writes
`checkout/contracts/C-001-cart-handoff.md` or `checkout/units/U-001-parser.md`. The next id is one
more than the highest among the bundle's files and the units its `state.json` records, so an id
is never reused, even after the thing it named is deleted. With one SDD in the repository,
`--sdd` may be left out. Keep `status: Draft` until the SDD is ready
to build.

## Front matter

calc's:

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

- **`schema_version`** is `4.0`; vitrify refuses any other.
- **`tdd`** is the TDD's path from `sdd.md`. An SDD is built only while that TDD is Approved.
- **`scope_roots`** are the files and directories the SDD governs, disjoint from every other
  SDD's. Choose them from the TDD's components.
- **`tests`** lists every test file. **`unmanaged`** lists files in the scope that no unit writes:
  vendored code, committed tool output, or, in calc, the package root written with the spec.
- **`inputs`** and **`depends_on`** declare what the commands read outside the scope roots; see
  [Inputs and dependencies](#inputs-and-dependencies).
- **`commands`**: the four that judge every test pass, and an optional fast `check` for
  sessions; see [Commands](#commands).

Set `status: Active` once the TDD is Approved and `vitrify lint` is clean. Only Active SDDs are
built.

## Ground Rules and Technology Decisions

The body of `sdd.md` has three regions in this order: Overview, Ground Rules, Technology
Decisions.

**Overview** says what is built and what is out of scope, citing TDD §1. It is in no session's
reading set.

**Ground Rules** are the conventions every unit obeys, written as imperatives: naming, module
layout, error handling, logging, and the test posture. Each rule states its reason in a line, and
cites `TDD §n` or a `D-###` for more: sessions are given the TDD's path and read it when a reason
matters to a choice, so the SDD never copies the TDD's prose. calc's include:

- Every file under `tests/` is pre-written, because the acceptance suite fixes the behavior
  before any code exists (TDD §3.4): no unit owns it and no implementation changes it.
- Every failure that crosses a unit boundary is the C-001 error; no other exception type crosses a
  contract surface (TDD §3.1).
- A module under `calc/` imports another unit's module only where a contract its unit consumes
  names that module.
- With `SDD_REQUIRE_IMPL=1`, an acceptance module whose module under test cannot be imported
  fails; without it, that module's tests are skipped.

Where the repository already has code, a Ground Rule may say "match the surrounding code" instead
of fixing every convention in advance.

**Technology Decisions** pin every technology exactly, one row each, citing `TDD §n` or a `D-###`.

Ground Rules and Technology Decisions are in every unit's reading set, so every byte counts against
every unit's budget, and an edit to them regenerates every unit. Keep them to what units need; a
rule that concerns a few units belongs in those units' Constraints.

## Contracts first

List every surface that crosses a unit boundary (a function, type, module, file format, command
line, event, endpoint) and give each one contract. calc's TDD names four edges, and calc has four
contracts.

A contract is exact: the module path, every exported name with its full signature, field types,
ranges, nullability, units, error types and codes, ordering. calc's C-002:

```text
Module: calc/tokenizer.py  (import as calc.tokenizer)

class Token:          # concrete token class; constructed only by the tokenizer
    kind: str         # "NUM" | "OP" | "LPAREN" | "RPAREN"
    value: int | str  # base-10 int when kind == "NUM";
                      # the literal character "+" "-" "*" "/" "(" ")" otherwise
    pos: int          # 0-based index of the lexeme's first character

def tokenize(text: str) -> list[Token]: ...
```

Its Semantics then say what `tokenize` emits for every kind of input, and that tokens appear in
input order. The tokenizer and the evaluator are generated at the same time, so neither sees the
other's code, only this; a name it leaves open becomes a mismatched import. Where landed code and
a contract differ, the contract decides.

`- Producer:` names the unit that implements the surface, or reads `external — <what it
transcribes>` for a surface no SDD owns, such as a vendor API you keep in step by hand. A unit of
another SDD consumes a contract directly as `<slug>:C-###`, with no copy.

## Units

A unit is the code one session writes from its reading set alone, with about 2 to 8
requirements. A session has no time limit, so a unit is sized by its requirements and its reading
set. Smaller units finish sooner, and all of them run at once.

```markdown
---
unit: U-004
title: Command-line entry point
owns:
  - calc/__main__.py
consumes: [C-001, C-002, C-003, C-004]
---
```

- **`owns`** is every file the unit writes, its generated tests included.
- **`consumes`** is every contract whose surface it uses, and the one naming each module its
  generated tests import. U-004 drives the tokenizer and the evaluator, so it consumes their
  contracts, not their units.

The body has four regions, in this order, of which Constraints and Approach are optional.
Requirements, Constraints and Verification bind the session; Approach advises it.

**Requirements** are EARS or Given/When/Then, each with its id:

```markdown
- **U-004.R3** — IF the argument count differs from one, THEN THE SYSTEM SHALL print exactly
  `usage: python3 -m calc "EXPR"` and a newline to stderr, print nothing to stdout, and exit 2.
```

**Constraints**, when there are any, bind: an exact surface no contract carries but something
else relies on (a pre-written test's import, a flag a row passes, a file format another tool
reads), and prohibitions. Each line gives its reason, or cites `TDD §n`, a `D-###` or a `C-###`.
U-004's:

```markdown
## Constraints

- Use no argument-parsing library: flag parsing conflicts with expressions that begin with `-`
  (TDD §6.1, R5).
- Import only `sys`, `calc.errors` (C-001), `calc.tokenizer` (C-002) and `calc.evaluator` (C-003)
  (Ground Rules).
```

**Approach**, when it helps, is advice: algorithms, edge cases worth knowing, the tests you
expect. The session may follow it or choose otherwise, and lists a departure that matters in its
report. U-004's says to inspect `argv` directly, to run the tokenizer and the evaluator inside one
`try` that catches only the C-001 error, and how to format a result. A line that something else
relies on is not advice: make it a Constraint.

**Verification** covers every requirement with a row. A row passes on exit 0, runs from the
repository root, is hermetic, fails when the code it judges is absent, and names by path every
pre-written test it runs:

```markdown
| Covers | Command |
| --- | --- |
| R1, R2, R3, R4, R5 | `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_cli.py` |
```

A row that runs a generated test by name, such as `pytest tests/test_parser.py::test_order`,
binds that name; the rest of the unit's tests are its session's choice.

A unit file with `## Implementation`, the region schema 3.0 had, is refused by lint: split it,
binding lines to Constraints and the rest to Approach.

A unit that needs another unit's text to be written is cut wrong: move what they share into a
contract.

## Ownership

Every file git would commit under a scope root is owned by exactly one unit, a pre-written test,
or unmanaged. Build output and tool byproducts go in `.gitignore` and need no owner. Make the list
of every file the SDD will have, then give each one its place. A session's changes to any path its
unit does not own never land.

## Commands

The four commands are what judge every run. Each of `bootstrap`, `build`, `lint` and `test` is one
shell command or `none`. A test pass runs them in the SDD's test checkout, after generation:
Bootstrap, then Build, then Lint and Test one after the other, with the Verification rows of every
dirty unit running side by side beside them. A failing Bootstrap ends the pass. A failing Build
runs Lint, whose output often names the cause, then ends the pass, since Test and the rows need a
build. A failure from Lint on does not end the pass, so one pass collects every failure. The
rules, in full:

- Every command and row is non-interactive, runs from the repository root under `sh -c`, and
  decides by its exit status.
- **Bootstrap** brings the environment up to date, idempotently, in a checkout that keeps the
  ignored files of earlier passes. The test checkout persists across passes and runs, is reset to
  the commit under test, and keeps ignored files (installed environments, caches, build output),
  so Bootstrap must bring whatever it finds up to date, succeed when everything already is, and
  never assume a fresh checkout. It first runs after generation, so it may install packages the
  units are writing.
- **Build** must not trust stale output. Whatever it produces is regenerated from the current
  tree, or by a tool that tracks its inputs exactly; output an earlier pass left in an ignored file
  never stands in for the current tree's. An SDD with nothing to build writes `none`. Deleting a
  test checkout makes the next pass start from a fresh one.
- **Lint** checks the whole scope: style, types, and any boundary checker the Technology Decisions
  pin, which is what catches code that crosses a unit boundary without a contract.
- **Test** runs the whole suite. It must pass in every state in which the units built so far are
  correct: a test whose subject does not exist yet skips. An SDD with a blocked unit can therefore
  still publish the rest.
- **Rows.** A unit's rows run in a test pass when the unit is dirty. Every check that must keep
  holding belongs in Test. With `test: none`, every row of the SDD runs in every pass.
- **Side by side.** Commands and rows of this and other SDDs run at once, so each uses its own temp
  directory and ports and no shared state (no fixed path, shared database or global fixture), and
  a runner that fans out across every core is bounded.
- **Check**, optional, is one shell command or `none`: a fast check that sessions run on their own
  work through `vitrify check` before they report, such as a compiler's syntax check or a linter.
  It runs from the session's worktree with the unit's owned files appended as arguments (for a
  repair of a whole SDD, the owned files it changed), finishes in seconds, and reads no other
  unit's code. `VITRIFY_TEST_CHECKOUT` holds the path of the SDD's test checkout, where
  Bootstrap's environment lives after the first pass, so `check` may use a tool from it:
  `"$VITRIFY_TEST_CHECKOUT"/.venv/bin/ruff check`. It is advice to the session: no test pass runs
  it, and it is not in the test key, so changing it re-tests nothing.

calc keeps them: it has nothing to install (`bootstrap: none`); `compileall` byte-compiles from the
current sources every time; its style check is a test module; its suite skips modules that do not
exist yet; and its `check`, `python3 -m py_compile`, compiles only the files a session gives it.

Two examples of what breaks the rules: a Bootstrap of `python3 -m venv .venv`, which fails when the
environment already exists, and a Build that skips its work when an output directory is present.
The first fails every pass after the first; the second passes a tree that should fail.

## Tests

List every test file in `tests:`, and choose a posture per file; both can mix in one SDD.

- **Generated**: owned by the unit that writes it. Its session writes the tests the unit's rows
  run, and may add others in the test files it owns. Name in the Approach the tests you expect;
  a row that runs one by name binds that name.
- **Pre-written**: you write it now, with the spec. No unit owns it and no session may change it.
  The rows of the units it checks name its path, and changing it regenerates them. Use it for
  behavior you want pinned down before any code exists. A change to a contract updates the
  pre-written tests that exercise it, in the same commit.

Either way, a test skips when its subject is missing, so Test stays green while a unit is blocked,
and a row runs it in a mode in which a missing subject fails, so no unit passes by not existing.
calc does both with one variable, `SDD_REQUIRE_IMPL=1`, which every row sets. State the posture,
and that mode, in Ground Rules, so every session reads it.

Where the environment can be brought up before any code exists, check it: Test passes, skipping,
and each row that names a pre-written test fails. In calc:

```sh
python3 -m unittest discover -s tests -t .
SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_cli.py
```

The first passes with skips; the second fails.

## Inputs and dependencies

A test pass is skipped when nothing it reads has changed, so everything the commands read must be
declared:

- **`depends_on`** lists every SDD whose code this SDD's commands import, install or run. An
  upstream code change then re-tests this SDD, failures here wait for the upstream SDD to pass,
  a repair of this SDD may change the upstream SDD's code, and this SDD publishes with or after
  it. Consuming another SDD's contract alone is not a
  dependency. No cycle, ever: move shared code into an SDD both depend on.
- **`inputs`** lists every path outside every scope root that the commands read: lockfiles at the
  repository root, shared tool configuration. `[]` means none. Leaving the key out covers every
  tracked path outside every scope root and every SDD directory: safe, but any such change
  re-tests the SDD, and lint and `vitrify plan` note it.

A read that neither declares is never re-tested when it changes. calc's commands read only its own
scope, so it declares `inputs: []` and no `depends_on`.

## Decisions and questions

`decisions.md` holds one list item per entry:

```markdown
- **D-001** (2026-10-28) — TDD §3.2 is silent on leading zeros in integer literals. Decided: a
  digit run with leading zeros is one `NUM` token carrying its base-10 value (`007` → 7).
  Affects U-002; restated in C-002.
```

Record a `D-###` for each choice the TDD leaves to the SDD, and write the decision into the text
that needs it, because sessions are not given `decisions.md`. For what you cannot decide yet, add
a `Q-###` with `(<date>, open)` and mark the text it leaves open with `OPEN(Q-###)`: that unit is
not built, and the rest of the SDD is. Resolve a question by writing the answer into the text,
removing its markers, and editing its parenthesis to `(<date>, resolved <date>)`.

A session that stops on the spec asks every question at once. The run appends each as its own
`Q-###`, `reported by <job> on U-###: …`, keeping every byte already in the file, and the unit
waits while any of them is open and its spec is unchanged. End `decisions.md` with a newline
(lint notes a file without one), so an appended entry changes nothing above it.

## Lint, plan, commit

```sh
vitrify lint
vitrify plan
```

Lint until it prints `lint clean`. Every finding ends with its fix:
`<slug>: [L3] <subject>: <cause> → <fix>`. Act on its notes too: a reading set over 90% of its
budget, `inputs` left out. Then check the SDD against the criteria at the end of
`vitrify schema sdd`, "Ready to set Active when", which hold what lint cannot decide, and sharpen
what does not meet them.

`vitrify plan` should show every unit as `(new)` and the SDD to be tested; a blocked unit should be
one you left a question in. Commit the TDD, the bundle and the pre-written tests in one commit on
your mainline branch, never with a `state.json` (the run writes it), and run
([run-from-the-shell.md](run-from-the-shell.md)).
