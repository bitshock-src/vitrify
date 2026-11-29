# State: traces, code hashes and test keys

For anyone who wants to know why a run regenerates one unit and skips another, or tests one SDD
and not the next. This page explains the records behind those decisions; the exact recipes and
byte formats are in [reference/formats.md](../reference/formats.md).

## The idea

Nothing about a unit or an SDD is stored as a status to fall out of step. Each SDD's `state.json`
records what its code was generated from and what its last passing test pass read, by content.
Whether a record still holds is a hash comparison against the current tree, made in milliseconds.
So the same inputs always give the same answer, and nothing is checked again because time passed or
a new run started.

## Three records

### Trace: what a unit's code was generated from

A unit's *trace* is the list of files its code was generated from, each as a git blob id:

- `sdd.md`, for its global region (Ground Rules and Technology Decisions);
- the unit's own file;
- each contract it consumes;
- each pre-written test its Verification rows name.

For calc's U-002 that is `sdd.md`, `units/U-002-tokenizer.md`, `contracts/C-001-errors.md`,
`contracts/C-002-token-stream.md` and `tests/test_tokenizer.py`. The trace is written when a
session's work lands, or by `vitrify stamp <slug>:U-###`.

A trace matches when those blobs are unchanged. For `sdd.md` only the global region's text is
compared, so editing its front matter or its Overview regenerates nothing. Because the blob ids
keep the old text retrievable, a regenerating session is shown the diff of what changed.

### Code hash: the unit's code when its SDD last passed

A unit's *code hash* is a hash over the files its `owns` match. It is recorded at publish, so it
describes code that passed. When the current hash differs, someone changed the unit's files after
that: a hand edit, or a generated test changed.

### Test key: everything an SDD's test pass reads

An SDD's *test key* is a hash over:

- the commands of the SDD and of each SDD it depends on, transitively;
- its Verification rows;
- the files of its scope roots, of its upstream SDDs' scope roots without their tests, and of its
  `inputs` (or, when `inputs` is left out, every tracked path outside every scope root and SDD
  directory).

No `state.json` is ever part of a key. The key of the last passing pass is recorded with the run
that made it and how long the pass took.

For calc the key covers its four commands, its four rows, and every file under `calc/` and
`tests/`. calc declares `inputs: []`, so editing a README at the top of the repository does not
re-test it.

## What each state means

| A unit is | When | In the next run |
|---|---|---|
| **needs code** | it has no trace; its trace does not match, because its spec or a pre-written test its rows name changed; or the question recorded for it has been resolved | gets a session |
| **dirty** | it needs code, or its code hash differs from the recorded one (or none is recorded) | its rows run in its SDD's next test pass |
| **blocked** | its text has `OPEN(Q-###)` for an open question, or a session or the judge raised a question that is still open and its trace matches | gets no session, and its rows do not run |
| **clean** | it is not dirty | nothing runs for it |

An SDD **needs testing** when its current test key differs from the recorded one. `vitrify plan`
also counts an SDD as to be tested while a unit of it, or of an SDD it depends on, needs code,
since that code moves the key once it lands. An SDD whose key matches is clean: its record stands,
and it is not tested again.

## What an edit costs

Because every record is keyed by content, the cost of an edit follows from what it touches. On
calc:

| You edit | Regenerates | Re-tests |
|---|---|---|
| `units/U-003-evaluator.md` | U-003 | calc, with U-003's rows |
| `contracts/C-002-token-stream.md` | U-002 and U-003, its consumers | calc |
| calc's Ground Rules | all four units | calc |
| `tests/test_cli.py`, a pre-written test | U-004, whose row names it | calc, with U-004's row |
| `tests/_harness.py`, which no row names | nothing | calc, with no rows |
| `calc/evaluator.py`, by hand | nothing | calc, with U-003's rows |
| calc's `test:` command | nothing | calc, and every SDD that depends on it |
| `decisions.md`, resolving a question a session raised | the unit it blocked | calc, when that unit's code changes |
| `decisions.md` otherwise | nothing | nothing |

A regenerated unit re-tests its SDD through its code: of calc's spec, only its commands and rows
are in its test key, so when a session finds the code already meets the edited spec and changes nothing, the key does
not move, no test pass runs, and the publish records the new trace. A change to a contract
regenerates its consumers in every SDD. A change to an upstream SDD's code
re-tests its dependents; a change to the upstream SDD's tests does not, because an SDD's tests are
its own.

## Stamping

`vitrify stamp <slug>:U-###` records units as generated from their current spec, writing their traces into
`state.json` in the working tree. It is for two cases only:

- code you wrote by hand to meet a spec edit: edit the spec, write the code, then
  `vitrify stamp calc:U-003`, and commit both. The run tests your code instead of regenerating it;
- an edit that changes no behavior, such as a typo fixed in a contract: stamp the units it reached
  (`vitrify stamp calc:U-002 calc:U-003`), so nothing regenerates.

`vitrify stamp --sdd calc` stamps every unit of an SDD. A unit that owns no file yet cannot be
stamped (exit 2): let the run generate it. Never stamp over a behavior change, because the code
would then not meet its spec and nothing would regenerate it.

## `state.json`

Each SDD's `state.json` sits in its bundle, written only by `vitrify run` at publish and by
`stamp`, with sorted keys so that its diffs are readable. Never edit it by hand, and never
commit one a run did not write or `stamp` did not stamp. After calc's first run it starts like this,
with U-002's entry (blob ids shortened here):

```json
{
  "format": 3,
  "test": { "key": "77aa01f3b9c2", "run": "run-20261127T101500Z-p4242", "seconds": 4 },
  "units": {
    "U-002": {
      "code": "a1b2c3d4e5f6",
      "trace": { "C-001": "77de10…", "C-002": "a90c3e…", "sdd.md": "3f1c9e…",
                 "tests/test_tokenizer.py": "5d2e81…", "unit": "9a0b44…" }
    }
  }
}
```

A unit a session or the judge asked a question about also carries `"blocked": "Q-###"`, beside the
trace it was asked from, until the question is resolved or its spec changes. A publish that
generated or repaired the unit clears it, and so does `vitrify stamp`. The full format is in
[reference/formats.md](../reference/formats.md).

## Seeing it before you commit

`vitrify plan` reads the working tree, uncommitted edits included, and prints what a run would do
and why: each unit to generate with its reason (`C-002 changed`, `unit changed`, `new`), each SDD
to test with its reason, and the blocked units. Run it after an edit to check that the edit reaches
what you meant, and nothing more. See [agentic/change.md](../agentic/change.md) or
[human/run-from-the-shell.md](../human/run-from-the-shell.md).
