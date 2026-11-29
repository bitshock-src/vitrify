# SDD schema 3.0

An SDD (software design document) is the buildable spec of one scope of a repository: the units that coding sessions write, the contracts between them, and the commands that judge the result. It is derived from one Approved TDD (`vitrify schema tdd`), which keeps the why; the SDD holds the what and exactly how. Every rule here is normative. `vitrify lint` checks the mechanical ones (L1 to L8); the checklist of §13 covers the rest. "§n" cites this schema.

Three facts shape every rule:

- **Sessions write units side by side, each from its reading set alone** (§10): the global region of `sdd.md`, the unit's file and the contracts it consumes. A session never reads the TDD, another unit's text, or code being written beside it. What the reading set leaves open, the session guesses.
- **Only the SDD's commands and Verification rows judge code**, in test passes that run after generation (§12). A session runs no command.
- **Every record is keyed by content** (§10). An edit regenerates exactly the units whose reading set it changed, and re-tests exactly the SDDs whose inputs it changed.

## 1. Bundle

```text
<any path>/<slug>/
  sdd.md                      front matter; Overview, Ground Rules, Technology Decisions
  units/U-###-<name>.md       one unit per file
  contracts/C-###-<name>.md   one contract per file
  decisions.md                D-### decisions and Q-### questions
  state.json                  never written by hand (§9)
```

- An SDD is any tracked `sdd.md` whose front matter has `sdd:` and `schema_version:`. Its directory is its bundle; `vitrify new sdd <slug>` names the directory by the slug.
- Identifiers are `U-###` (units), `C-###` (contracts), `D-###` (decisions), `Q-###` (questions), with at least three digits, and `U-###.R#` (requirements). Each is assigned once and never reused, even after the thing it named is deleted.
- `<name>` in a file name is lowercase words joined by hyphens. The id in a file name is the id the file declares.
- Authors write every file but `state.json`. No unit or contract file is ever written by the run; it appends to `decisions.md` only the questions sessions raise (§8).

## 2. Front matter

```yaml
---
sdd: checkout-core
title: Checkout Core Service
schema_version: 3.0
status: Active
tdd: ../../docs/tdd/checkout.md
scope_roots: [src/checkout/, tests/checkout/]
depends_on: [payments]
inputs: [pyproject.toml, uv.lock]
tests: [tests/checkout/]
unmanaged: [src/checkout/generated/]
commands:
  bootstrap: uv sync --frozen
  build: none
  lint: uv run ruff check src/checkout tests/checkout
  test: uv run pytest -q tests/checkout
---
```

| Key | Required | Rule |
|---|---|---|
| `sdd` | yes | slug, `[a-z0-9-]+`, unique in the repository |
| `title` | yes | |
| `schema_version` | yes | `3.0`; any other value is refused |
| `status` | yes | `Draft` (never built or tested) or `Active`. Only Active SDDs are built; an SDD that has been built stays Active |
| `tdd` | yes | the TDD's path from this file. An Active SDD's TDD has `status: Approved` |
| `scope_roots` | yes | the files and directories this SDD governs: disjoint from every other SDD's, and containing no SDD directory |
| `depends_on` | no | SDDs whose code this SDD's commands read: they import it, install it or run it. It never forms a cycle (§11). Default `[]` |
| `inputs` | no | paths or globs outside every scope root that this SDD's commands read. Absent: every tracked path outside every scope root and every SDD directory. `[]`: none |
| `tests` | no | every test file of the SDD, as paths or globs inside the scope roots. A test a unit owns is generated with it; a test no unit owns is pre-written (§7). A file other SDDs' commands read, such as a shared test helper, is not listed |
| `unmanaged` | no | other paths inside the scope roots that no unit writes: vendored code, committed tool output |
| `commands` | yes | `bootstrap`, `build`, `lint` and `test`, each one shell command or `none` |

- Paths are relative to the repository root, `/`-separated. A path with no wildcard stands for itself and everything under it; a trailing `/` makes any glob a directory. `*` matches within one path segment, `?` one character, and a segment that is exactly `**` zero or more segments; every other character, `[` and `]` included, is literal.
- Write lists as `[a, b]` or one `- item` per line, and `commands:` as the map shown.
- Leaving `inputs` out is safe and slow: any change outside the scope roots re-tests this SDD, and lint notes it. Listing too little is unsafe: a read that `inputs` and `depends_on` do not declare moves no test key, so its changes are never tested.

## 3. Body of `sdd.md`

Three regions, in this order:

- `## Overview`: what is built, and what is in and out of scope, citing the TDD's §1.
- `## Ground Rules`: the conventions every unit obeys, as imperatives: naming, error handling, logging, module layout, the test posture (§7), and anything else two units must do the same way.
- `## Technology Decisions`: every technology pinned exactly, one row each, citing `TDD §n` or a `D-###`:

```markdown
| Technology | Pinned | Source |
|---|---|---|
| Python | 3.12.7 | TDD §4.1 |
| pytest | 8.3.3, with pytest-timeout 2.3.1 | D-002 |
```

Ground Rules and Technology Decisions are the **global region**, in every unit's reading set: every byte of it counts against every unit's budget, so it holds only what units need. Other `##` regions are allowed, and no session reads them: never put a rule there.

- **Decision-complete.** A sentence that leaves the implementer a choice ("a suitable timeout", "handle errors appropriately") is a defect: decide it, or open a `Q-###` (§8) and mark what it blocks.
- **Agnostic voice.** Text is imperative or in requirement form. It names no tool that builds the spec, no vendor of one, and no implementer.
- **Cite, never copy.** Every decision cites `TDD §n` or a `D-###`, with at most one line of rationale. The TDD's rejected alternatives stay closed: no unit, decision or answer reopens one.

## 4. Units

```markdown
---
unit: U-012
title: Streaming record parser
owns:
  - src/checkout/ingest/parser.py
  - tests/checkout/ingest/test_parser.py
consumes: [C-001, C-002, payments:C-004]
---

## Requirements
- **U-012.R1** — WHEN the parser receives a line longer than 65,536 bytes, THE SYSTEM SHALL raise `RecordTooLong` (C-001) without reading further input.
- **U-012.R2** — THE SYSTEM SHALL yield records in input order.
- **U-012.R3** — IF the stream ends inside a record, THEN THE SYSTEM SHALL raise `RecordTruncated` (C-001) carrying the byte offset.

## Implementation
- Create `src/checkout/ingest/parser.py` exporting `parse_stream(src: BinaryIO) -> Iterator[Record]` (`Record` per C-002).
- Scan once; keep at most 65,536 bytes buffered; split on `\n`; decode UTF-8 strictly.
- Write `tests/checkout/ingest/test_parser.py`: `test_long_line` asserts R1 with a 65,537-byte line; `test_order` asserts R2 over 1,000 records; `test_truncated` asserts R3 and the offset.
- Add no dependency. Do not cache parsed records (rejected, TDD §6.1).

## Verification
| Covers | Command |
| --- | --- |
| R1, R3 | `uv run pytest -q tests/checkout/ingest/test_parser.py -k "long or truncated"` |
| R2 | `uv run pytest -q tests/checkout/ingest/test_parser.py::test_order` |
```

- **Front matter** has exactly `unit`, `title`, `owns` and `consumes` (default `[]`).
- `owns`: paths or globs inside the scope roots: every file the unit writes, its generated tests included. No other unit, in any SDD, can match the same path (§6).
- `consumes`: contracts of this SDD (`C-###`) or of another (`<slug>:C-###`), in reading-set order: every contract whose surface the unit uses, and the one naming each module its generated tests import.
- **Requirements**: EARS (`THE SYSTEM SHALL`, `WHEN`, `WHILE`, `WHERE`, `IF … THEN`) or Given/When/Then, each `U-###.R#`, about 2 to 8 per unit. Each is singular and testable.
- **Implementation**: exact paths, exported signatures, algorithm steps, edge cases, error behavior, and prohibitions where an implementer would stray. Every test the unit writes is named, with what it asserts.
- **Verification**: a two-column table. Every requirement is covered by a row (`R1, R3`, `R1–R4` or `all`). A row's command passes on exit 0, runs from the repository root under `sh -c`, is hermetic, and fails when the code it judges is absent. A row that runs a pre-written test names its file (§10).
- **Size.** One session writes a unit from its reading set alone, within the session time limit. A unit that needs another unit's text is cut wrong: move the shared surface into a contract.
- A unit's tests are the generated tests it owns and the pre-written tests its rows name. Changing either, or the text that specifies them, makes the unit dirty (§10).
- A unit whose text has `OPEN(Q-###)` for an open question is not built.

## 5. Contracts

```markdown
# C-002 — Cart→Payment handoff

- Producer: U-004

## Surface
Module `checkout.handoff` (`src/checkout/handoff.py`) exports:
- `PaymentRequest`: frozen dataclass; `cart_id: str` (UUID, lowercase), `amount_minor: int` (≥ 1), `currency: str` (ISO 4217, upper case, per TDD §3.2).
- `to_payment(cart: Cart) -> PaymentRequest`, with `Cart` per C-001.
- `EmptyCart(CheckoutError)`, with `CheckoutError` per C-001.

## Semantics
- `to_payment` is pure. `amount_minor` is the sum of `price_minor × qty` over `cart.lines`.
- IF `cart.lines` is empty, THEN `to_payment` raises `EmptyCart` and returns nothing.
```

- A contract file has its title line `# C-### — <title>`, its `- Producer:` line, `## Surface` and `## Semantics`.
- **One surface, one contract.** Every surface that crosses a unit boundary (a function, type, module, schema, file format, CLI, event, endpoint) is in exactly one contract.
- **Exact.** Module paths, exported names, signatures, types, ranges, nullability, units, error types and codes, and ordering are stated. "See implementation" is a defect. Sessions generate side by side and see each other's contracts, never each other's code: a name the contract leaves open is a mismatched import.
- **Frozen.** Every contract is frozen: changing it regenerates every unit that consumes it, and updates, in the same commit, the pre-written tests that exercise it. Its consumers are the units whose `consumes` name it.
- `Producer:` names the unit of this SDD that implements the surface, or reads `external — <what it transcribes>` for a surface no SDD owns (a vendor API, a file format). The SDD's author keeps a transcription in step with its source.
- A unit of another SDD consumes it as `<slug>:C-###`, and the contract's file is then in that unit's reading set and trace. Consuming a contract of another SDD does not by itself call for `depends_on`; reading its code does (§11).

## 6. Ownership

- **Exclusive.** No two `owns` globs, in any SDDs, can match one path, and no `owns` glob overlaps `unmanaged`.
- **Exhaustive.** Every file git would commit under a scope root is owned, a pre-written test, or `unmanaged`. Ignored files need no owner: build output and tool byproducts are ignored by `.gitignore`.
- **Enforced at landing.** A session's changes to any path its unit does not own (spec files, other units' files, pre-written tests, `unmanaged` paths) never land, and are reported to the unit's next repair.
- A generated test is in `tests:` and in its unit's `owns`. A pre-written test is in `tests:` and in no `owns`.

## 7. Commands and test posture

Every command and row is non-interactive, runs from the repository root under `sh -c`, and decides by its exit status. A test pass runs, in the SDD's test checkout: Bootstrap, then Build (a failure in either ends the pass); then Lint and Test, one after the other, while the rows of every dirty unit run beside them, side by side. A failure from Lint on does not end the pass, so one pass collects every failure. Failure output that names a file sends its repair to the file's owner (§10, §12).

- **Bootstrap** brings the environment up to date, idempotently, in a checkout that keeps the ignored files of earlier passes. The test checkout persists across passes and runs, is reset to the commit under test, and keeps ignored files (installed environments, caches, build output), so Bootstrap must bring whatever it finds up to date, succeed when everything already is, and never assume a fresh checkout. It first runs after generation, so it may install packages the units are writing.
- **Build** must not trust stale output. Whatever it produces is regenerated from the current tree, or by a tool that tracks its inputs exactly; output an earlier pass left in an ignored file never stands in for the current tree's. An SDD with nothing to build writes `none`. Deleting a test checkout makes the next pass start from a fresh one.
- **Lint** checks the whole scope: style, types, and any boundary checker the Technology Decisions pin, which is what catches code that crosses a unit boundary without a contract.
- **Test** runs the whole suite. It must pass in every state in which the units built so far are correct: a test whose subject does not exist yet skips. An SDD with a blocked unit can therefore still publish the rest.
- **Rows.** A unit's rows run in a test pass when the unit is dirty (§10). Every check that must keep holding belongs in Test. With `test: none`, every row of the SDD runs in every pass.
- **Side by side.** Commands and rows of this and other SDDs run at once, so each uses its own temp directory and ports and no shared state (no fixed path, shared database or global fixture), and a runner that fans out across every core is bounded.

**Test posture.** Every test file is listed in `tests:`, and the two postures mix freely within an SDD:

| Posture | Owned by | Written by | Changed by |
|---|---|---|---|
| generated | the unit that writes it | its session, as its Implementation names it and what it asserts | its unit's sessions |
| pre-written | no unit | the author, with the spec | the author only; a change to a contract updates the pre-written tests that exercise it in the same commit |

- The units whose rows name a pre-written test are the units it checks, and a change to it regenerates them. When their code already passes, their sessions change nothing; when it does not, the fix lands before the one test pass instead of after a failed one.
- **Absence skips in Test, fails in rows.** A test skips when its subject is missing, so Test stays green while a unit is blocked; a row that runs it uses a mode in which a missing subject fails (a flag or variable the test reads), so a unit never passes by not existing.
- Ground Rules state the posture, so every session reads it.

## 8. Decisions and questions

`decisions.md` holds one entry per line item:

```markdown
- **D-002** (2026-11-02) — pytest-timeout bounds every test at 30 s. Affects U-003, U-012.
- **Q-004** (2026-11-05, open) — Is a refund in the original currency? Blocks U-007.
- **Q-003** (2026-11-01, resolved 2026-11-04) — Which carts expire? Blocks U-006.
```

- A `D-###` records a choice the TDD leaves to the SDD, with one line of rationale and the units it affects.
- A `Q-###` records what the author cannot decide. Mark the text it leaves open with `OPEN(Q-###)`: the unit holding it is not built, and the rest of the SDD is. Every `OPEN(Q-###)` names an entry.
- A question is resolved by editing its parenthesis to `(<date>, resolved <date>)` and writing the answer into the text it decides, removing its `OPEN(Q-###)` markers.
- Sessions never edit the file. When a session cannot proceed, the run appends its question as the next free `Q-###` (`reported by <job> on U-###: …`), and the unit is not built until the question is resolved or its spec changes.

## 9. `state.json`

```json
{
  "format": 3,
  "test": { "key": "77aa01f3b9c2", "run": "run-20261127T101500Z-p4242", "seconds": 512 },
  "units": {
    "U-004": {
      "code": "a1b2c3d4e5f6",
      "trace": { "C-001": "77de10…", "payments:C-004": "c41a7b…", "sdd.md": "3f1c9e…",
                 "tests/checkout/acceptance/test_cart.py": "5d2e81…", "unit": "9a0b44…" }
    },
    "U-006": { "blocked": "Q-004", "trace": { "sdd.md": "3f1c9e…", "unit": "e20d5a…" } }
  }
}
```

- `units.<id>.trace`: the files the unit's code was generated from (its spec and the pre-written tests its rows name), as full git blob ids (shortened above). Written when a session's work lands, or by `vitrify stamp`.
- `units.<id>.code`: the unit's code hash when its SDD last passed. Written at publish.
- `units.<id>.blocked`: an open question a session raised. The unit is not built while the question is open and its trace is unchanged.
- `test`: the SDD's test key at its last passing test pass, the run that recorded it, and the pass's duration in seconds, which sets priority.
- Written only by `vitrify run`, at publish, and by `vitrify stamp`, with sorted keys, two-space indents and a final newline. Never edit it by hand. Lint checks its shape. Entries for deleted units are dropped at the next publish.

## 10. Recipes

- **Reading set** of a unit: the global region, the unit file, then each consumed contract's file in `consumes` order; at most `lint.readset_budget_bytes` ({{lint.readset_budget_bytes}} bytes). Lint notes a reading set over 90% of it.
- **Trace**: the git blob ids of the unit file, of each consumed contract's file, of each pre-written test its rows name, and of the `sdd.md` the global region was read from. A trace matches when those blobs are unchanged, except that for `sdd.md` only the global region's text is compared, so an edit elsewhere in `sdd.md` (front matter, other regions) regenerates nothing. A regenerating session is shown the diff of each changed file of its trace. A recorded blob missing from the repository counts as changed.
- **A row names a file** when a word of its command is the file's repository path, or the tail of that path after a `/`; words split at whitespace, quotes and ``: ; | & ( ) < > = ,``, so a `::test` or `:12:` suffix falls away, and a leading `./` is dropped: `pytest tests/test_bundle.py::test_load`, under `uv run --directory eval/judge`, names `eval/judge/tests/test_bundle.py`. Failure output names files the same way, or by an absolute path inside the test checkout.
- **Hash**, for code hashes and test keys: SHA-256, recorded as its first 12 hex characters.
- **Code hash** of a unit: the hash over the sorted `(path, blob id)` pairs of the files its `owns` match.
- **Test key** of an SDD at a commit: the hash over the line `vitrify-test 3`; the commands of the SDD and of each upstream SDD, sorted by slug; the SDD's Verification rows as sorted `(unit, command)` pairs; and the sorted `(path, git object id)` pairs of its inputs, with `-` for an absent path. The inputs are the scope roots of the SDD; those of its upstream SDDs without their `tests:` paths, since an SDD's tests are its own; and its `inputs`, or their default. No `state.json` is ever an input.
- **Unit states.** A unit *needs code* when it has no trace or its trace does not match: its spec, or a pre-written test its rows name, changed. It is *dirty* when it needs code, or when its code hash differs from `code` because its own files changed, generated tests included. A dirty unit's rows run in its SDD's next test pass. A unit *is blocked*, and gets no session, when its text has `OPEN(Q-###)`, or when `blocked` names an open question and its trace matches. A unit that is not dirty is *clean*.
- **SDD state.** An SDD *needs testing* when its test key differs from `test.key`.

What an edit therefore costs:

| Edit | Regenerates | Re-tests |
|---|---|---|
| a unit file, its rows included | that unit | its SDD |
| a contract | every unit that consumes it, in any SDD | their SDDs |
| Ground Rules or Technology Decisions | every unit of the SDD | the SDD |
| a pre-written test | the units whose rows name it | its SDD |
| code or a generated test, by hand | nothing | its SDD, with that unit's rows |
| commands, front matter, other regions of `sdd.md` | nothing | the SDD, when its key moved, and SDDs downstream when commands moved |
| a file in a scope root or `inputs` | nothing | every SDD whose key covers it |

`vitrify stamp` records units as generated from their current spec, for code written by hand and edits that change no behavior; `vitrify plan` shows what an uncommitted edit regenerates and re-tests.

## 11. SDD dependencies

`depends_on` says that this SDD's commands read that SDD's code. It decides four things, and orders nothing in generation:

1. The test key covers upstream trees without their tests, so an upstream code change re-tests its dependents and an upstream test change does not.
2. A failing test pass is acted on only once every upstream SDD has passed.
3. An SDD is published only with or after its upstream SDDs.
4. A unit's priority counts the test time of every SDD that waits for it.

**Cycles are not permitted.** A cycle among SDDs, including an SDD that depends on itself, makes the spec invalid. Lint reports it as an error in every SDD on it, printed as the path that closes it, and `vitrify run` refuses. No setting, flag or field permits one: break it by moving the shared code into an SDD both depend on, or by reading the other side through a contract only.

A read of another SDD's files that `depends_on` does not name is invisible to vitrify, so every such read is declared: code in `depends_on`, other paths outside every scope root in `inputs`.

## 12. Build protocol

`vitrify run` builds the mainline head, per SDD, with no unit order:

1. **Generate.** Every unit that needs code gets a session as soon as a worker slot is free. A session reads its reading set and the pre-written tests its rows name, writes only its owned paths, runs nothing, and either reports done or asks one question. Its owned changes land on a work branch.
2. **Test.** Once no unit of an SDD or of its upstream SDDs needs code, the SDD gets one test pass (§7). A tree that passed is never tested again.
3. **Repair.** A failing row goes to the units whose tables list it; a failing command goes to the owners of the files its output names, and a pre-written test's failure to the units whose rows name it. A judge places what no path explains. Repair sessions see every unit's current code and the failure output, then the SDD is tested again.
4. **Publish.** An SDD that passed, with its upstream SDDs published, reaches mainline in one commit with its `state.json`. A blocked unit's question is published to `decisions.md` even when its code is not.

## 13. Authoring checklist

Each line is pass or fail; an SDD is ready to set Active when every line passes.

```markdown
- [ ] Derived from an Approved TDD; every decision cites `TDD §n` or a `D-###`
- [ ] No choice left open outside an `OPEN(Q-###)`, and every one names a `decisions.md` entry
- [ ] Every technology pinned exactly in Technology Decisions
- [ ] Ownership exclusive and exhaustive over the scope roots
- [ ] Every test file in `tests:`; generated tests owned and named in Implementation with
      what they assert; rows that name the pre-written tests they run
- [ ] Every cross-unit surface in exactly one contract, exact down to its module paths,
      exported names and error types
- [ ] Every requirement covered by a row; every row hermetic, failing when its code is absent
- [ ] Every reading set within budget
- [ ] Commands that keep the §7 rules: an idempotent Bootstrap, a Build that never trusts
      stale output, a Test that skips missing subjects, all safe side by side
- [ ] `depends_on` and `inputs` naming everything the commands read; no cycle
- [ ] `vitrify lint` clean
```
