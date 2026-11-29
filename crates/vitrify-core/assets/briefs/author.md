# Author — from a PRD to a spec ready to run

Take a PRD (product requirements: a file, or a few lines from the human) to an Approved TDD and an Active, lint-clean SDD, committed on mainline and ready for `vitrify run`. This is also how a repository with no spec starts.

Use when: a new project, or a feature outside every existing SDD's scope roots.
Not for: a change inside an existing SDD's scope (`vitrify brief change`), or starting and watching a run (`vitrify brief run`).

Authoring is where the thinking goes. A run generates every unit at once, each in its own session that reads only its reading set: the SDD's global region, its unit file and the contracts it consumes. Whatever this procedure leaves open, those sessions guess, separately.

- **Read the schemas whole** before you use them: `vitrify schema tdd` before the interview, and `vitrify schema sdd`, every part, before you derive the SDD.
- **Machine setup is the human's.** An error or a fix that names `vitrify init` or `vitrify probe` goes back to the human with its message. Never run either.
- **Design authority is the human's.** What the human has not decided is a question, never a guess.

## 1. Route the PRD

1. Find the SDDs: `git ls-files '*sdd.md'` lists them; read each one's front matter for its `sdd` slug and `scope_roots`.
2. Route the PRD:
   - Wholly inside one SDD's scope roots: follow `vitrify brief change` instead (with a TDD revision when it changes the design).
   - A new scope: a new TDD and one or more new SDDs. Go on.
   - Both: split it. The new scope goes through this procedure, the rest through `vitrify brief change`, and everything lands in the one commit of step 7.
3. One TDD may drive several SDDs. Make one SDD per part that has its own toolchain or its own commands, and connect them with `depends_on` (step 6).

## 2. Interview

1. Read the PRD against the TDD schema's sections §1 to §6.
2. Ask the human in rounds of **at most five questions**. Aim each at a TDD section the PRD leaves open, most consequential first, and offer concrete options with your recommendation where you have one.
3. Write each answer into the TDD section it decides.
4. Repeat until §1 to §6 can be written and the TDD schema's readiness checklist passes. What the human cannot answer yet goes in the TDD's Open Questions, never into a guess.

## 3. Write the TDD and have it approved

1. `vitrify new tdd <slug>` writes the template and prints its path.
2. Fill §1 to §6 from the PRD and the interview: goals with their numbers and explicit non-goals; every component, and every edge that crosses a component boundary, named; exact schemas, interfaces and error codes; thresholds as numbers; which other scopes' code this one reads; rejected alternatives with their reasons.
3. Run the readiness checklist at the end of `vitrify schema tdd`, line by line. Sharpen what fails.
4. Set `status: In Review` and hand the TDD to the human: its path, the decisions it makes, and its open questions. Revise it as they say.
5. Set `status: Approved` only when the human says it is approved. Never on your own judgment.

Derive the SDD from the Approved TDD. If the human later changes the TDD, the SDD follows it.

## 4. Lay out the SDD

1. `vitrify new sdd <slug>` writes `sdd.md` and `decisions.md` of a new bundle and prints their paths. Keep `status: Draft` until step 7.
2. Front matter: `title`; check that `tdd:` is the TDD's path from `sdd.md`; `scope_roots` disjoint from every other SDD's and containing no SDD directory.
3. `## Overview`: what is built and what is out of scope, citing TDD §1.
4. `## Ground Rules`: the conventions every unit obeys, as imperatives, and the test posture (step 6). `## Technology Decisions`: every technology at its exact version, citing `TDD §n` or a `D-###`. Both are in every unit's reading set, so they hold only what units need.
5. **Ownership.** List every file the SDD will have, then give each to exactly one unit. Tests are generated (owned by the unit that writes them) or pre-written (owned by no unit). Vendored code and committed tool output are `unmanaged`. Build output and byproducts go in `.gitignore`, and need no owner.
6. **Decisions.** Record in `decisions.md` a `D-###` for each choice the TDD leaves to the SDD. For what the human cannot decide yet, a `Q-###`, with `OPEN(Q-###)` in the text it leaves open: that unit is not built, the rest are.

## 5. Contracts and units

**Contracts first.** For every surface that crosses a unit boundary, `vitrify new contract <name> --sdd <slug>`:

- Exact, down to the module path, every exported name with its full signature, field types, ranges, nullability, error types and codes, and ordering. Sessions write side by side and see each other's contracts, never each other's code: every name a consumer imports is in a contract, spelled as the producer will spell it.
- `- Producer:` names the unit of this SDD that implements it, or reads `external — <what it transcribes>` for a surface no SDD owns.
- A surface of another SDD is consumed directly as `<slug>:C-###`; write no copy of it.

**Then units**, each with `vitrify new unit <name> --sdd <slug>`, which takes the next free id:

- A unit is code one session writes from its reading set alone, within {{run.session_timeout_minutes}} minutes, with about 2 to 8 requirements. A unit that needs another unit's text to be written is cut wrong: move the shared surface into a contract.
- Units have no order: all of them generate at once, {{run.workers}} sessions at a time. No unit may rely on another unit's code existing when it is written, only on contracts. Smaller units finish sooner.
- `owns`: every file it writes, its generated tests included. `consumes`: every contract whose surface it uses, and the one naming each module its generated tests import.
- Requirements in EARS or Given/When/Then, each `U-###.R#`. Implementation: exact paths, signatures, algorithm steps, error behavior, prohibitions where a session would stray, and every test it writes with what it asserts.
- Verification: every requirement covered by a row. A row passes on exit 0, runs from the repository root, is hermetic, fails when the code it judges is absent, and names by path every pre-written test it runs.
- Every reading set is at most {{lint.readset_budget_bytes}} bytes. Over it, split the unit, narrow a contract, or trim the global region.

## 6. Commands, tests, inputs and dependencies

**Commands.** Each of `bootstrap`, `build`, `lint` and `test` is one shell command or `none`, non-interactive, run from the repository root under `sh -c`, decided by its exit status. A test pass runs them in the SDD's test checkout, after generation: Bootstrap, then Build (a failure of either ends the pass), then Lint and Test one after the other, while the rows of the dirty units run beside them.

- **Bootstrap** brings the environment up to date, idempotently, in a checkout that keeps the ignored files of earlier passes. The checkout persists across passes and runs and keeps installed environments, caches and build output, so Bootstrap brings what it finds up to date, succeeds when everything already is, and never assumes a fresh checkout. It first runs after generation, so it may install packages the units are writing.
- **Build** must not trust stale output: what it produces is regenerated from the current tree, or by a tool that tracks its inputs exactly, and output an earlier pass left in an ignored file never stands in for the current tree's. Nothing to build: `none`.
- **Lint** checks the whole scope, with any boundary checker the Technology Decisions pin.
- **Test** runs the whole suite and passes in every state in which the units built so far are correct: a test whose subject does not exist yet skips. A unit's rows run only when the unit is dirty (its spec, code or tests changed), so every check that must keep holding belongs in Test. With `test: none`, every row runs in every pass.
- Commands and rows of every SDD run side by side: each uses its own temp directory and ports and no shared state, and a runner that fans out across every core is bounded.

**Test posture.** List every test file in `tests:`, and choose per file:

- **Generated**: owned by the unit that writes it, and named in its Implementation with what it asserts.
- **Pre-written**: you write it now, with the spec; no unit owns it and no session may change it. The rows of the units it checks name its path. Use it for behavior the human wants pinned down before any code exists.
- A test skips when its subject is missing; a row that runs it uses a mode in which a missing subject fails. State the posture, and that mode, in Ground Rules.
- Where the environment can be brought up before any unit's code exists, check it now: Test passes, skipping, and each row that names a pre-written test fails.

**`inputs`**: every path outside every scope root that the commands read (lockfiles at the root, shared tool configuration), or `[]` when there is none. A read left out is never re-tested when it changes.

**`depends_on`**: every SDD whose code the commands import, install or run. Consuming another SDD's contract alone is not a dependency. Never a cycle: move shared code into an SDD both depend on.

## 7. Lint, plan, commit

1. Set `status: Active` once the TDD is Approved.
2. Run `vitrify lint` until it prints `lint clean`. Every finding ends `→ <fix>`. Act on its notes too: reading-set headroom, `inputs` left out.
3. Run the authoring checklist at the end of `vitrify schema sdd`, line by line.
4. Run `vitrify plan`. The SDD's line lists every unit as `U-### (new)` after `generate`, then `test: never tested`; a `blocked` line is a unit you left an open question in. A note that more units need code than `run.workers` allows at once is for the human: settings are theirs.
5. Commit on the mainline branch, in one commit: the TDD, the SDD bundle, the pre-written tests, and any change done through `vitrify brief change`. Never a `state.json`: the run writes it. The run builds the mainline head and refuses uncommitted spec files.

## 8. Hand off

Report to the human: the TDD's path and that it is Approved; the SDD's path, units and contracts; open questions and the units they block; the `vitrify plan` output. Then start the run by `vitrify brief run`, if the human asked for a build; otherwise say it is ready.

Hand back to the human: approval of the TDD; every design decision and open question; machine setup (`vitrify init`, `vitrify probe`); settings.

Never: set `status: Approved` without the human's word; write code a unit owns; edit `state.json`; leave a choice open outside an `OPEN(Q-###)`.
