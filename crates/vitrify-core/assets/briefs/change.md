# Change — edit specs, then build them in one run

Change one or more SDDs, and the TDD behind them when the design moves, so that the whole change lands in one commit and is built by one run.

Use when: an SDD's units, contracts, Ground Rules, Technology Decisions, commands or tests must change; an open `Q-###` has been answered; code was written by hand.
Not for: a new scope (`vitrify brief author`), or starting and watching the run (`vitrify brief run`).

- The spec text is the truth, edited in place. Leave no old text beside new and keep no change log: git history is the record, and what an edit regenerates and re-tests is worked out from content, so stale text would be built.
- Design authority is the human's: what they have not decided is a question, never a guess, since a run builds whatever the spec says.
- Machine setup is the human's: an error or a fix that names `vitrify init` or `vitrify probe` goes back to them with its message, since those commands sign in, install and probe on their machine. Never run either.

## 1. Scope

1. Find the SDDs the change touches: `git ls-files '*sdd.md'`, and each one's `scope_roots`. A change outside every scope is new scope: `vitrify brief author`.
2. A Draft SDD has never been built: edit it freely, then lint.
3. A change to the design starts with the TDD. Set its `status: In Review`, interview the human in rounds of at most five questions, so each round is quick to answer and later questions can build on the answers, each aimed at a TDD section the change leaves open, and write the answers into the sections they decide. {{approval:signoff}} While the TDD is not Approved its Active SDDs do not build, so the commit of step 6 holds the TDD Approved.
4. A local choice the TDD leaves to the SDD needs no revision: record it as a `D-###` in `decisions.md`.

## 2. Edit in place

What an edit costs, from content:

| Edit | Regenerates | Re-tests |
|---|---|---|
| a unit file: its Requirements, Constraints, Approach or Verification rows | that unit | its SDD |
| a contract | every unit that consumes it, in any SDD | their SDDs |
| Ground Rules or Technology Decisions | every unit of the SDD | the SDD |
| a pre-written test | the units whose rows name it | its SDD |
| code or a generated test, by hand | nothing | its SDD, with that unit's rows |
| commands, `inputs`, `depends_on`, other regions of `sdd.md` | nothing | the SDD when its test key moved, and its dependents when commands moved |
| `decisions.md` alone | a unit whose question, raised by a session, it resolves | nothing more |

Re-tests follow the test key: a regenerated unit whose code comes out unchanged re-tests nothing, unless the edit also moved the key (a Verification row, a command, a pre-written test).

- A contract stays exact: module paths, names, signatures, error types, since its consumers are written from it alone. Update every pre-written test that exercises it in the same commit. Its consumers in other SDDs regenerate too.
- A new unit or contract: `vitrify new unit <name> --sdd <slug>`, `vitrify new contract <name> --sdd <slug>`; each takes the next free id.
- A removed unit: delete its file, and delete the files it owned or add them to another unit's `owns`, so ownership stays exhaustive. Its id is never reused. Remove it from every contract's `Producer:` and every `consumes`.
- A file moving between units: take it out of one `owns` and put it in the other; both units regenerate.
- The global region reaches every unit of the SDD. Edit it for a convention that really changes; put a rule that concerns a few units in those units' Constraints.
- A choice that another unit, a pre-written test, a row or the human depends on is decided in the spec; a choice inside one unit is its session's, so Approach text is advice and Constraints bind.
- Keep the SDD schema's rules (`vitrify schema sdd`): Bootstrap brings the environment up to date, idempotently, in a checkout that keeps the ignored files of earlier passes; Build must not trust stale output; Test skips a test whose subject does not exist yet; every row is hermetic and names the pre-written tests it runs; a `check` command stays fast and reads only the files it is given.

## 3. Answer a question

1. Open questions are the `(<date>, open)` entries of `decisions.md`. `vitrify plan` lists the units they block; a question a session raised reads `reported by <job> on U-###: …`.
2. The human answers. A question that needs a design decision goes through the TDD first (step 1.3).
3. Write the answer into the text it decides: the unit, a contract, Ground Rules. Remove its `OPEN(Q-###)` markers. Record a `D-###` when the answer is a choice the SDD makes.
4. Edit the question's parenthesis to `(<date>, resolved <date>)`. Never delete an entry.
5. `vitrify plan` now shows the unit to generate.

## 4. Code written by hand, and `stamp`

Code that exists only on the work branch, because a run generated it and has not published it, is fixed there: `vitrify edit`, the fix in the edit worktree it prints, then `vitrify land -m "<why>"` (`vitrify brief run`, step 5). Fixing it on mainline instead would clash with the run's own copy at publish.

`vitrify stamp` records units on mainline as generated from their current spec. Use it only for these two cases:

- Code written by hand to meet a spec edit. Edit the spec, write the code, then `vitrify stamp <slug>:U-###` (several units: list them; every unit of one SDD: `vitrify stamp --sdd <slug>`). The run tests the code instead of regenerating it.
- An edit that changes no behavior: a rewording, a typo, a reordered list. Make the edit, then stamp the units it reached, so nothing regenerates.

Code edited by hand with no spec edit needs no stamp: the run tests it, with that unit's rows, and starts no session. `stamp` writes `state.json` in the working tree: commit it with the change, and never edit that file by hand, since its traces decide what regenerates. Exit 2 means a unit owns no file yet: it has nothing to stamp, so let the run generate it. Never stamp over a behavior change: the unit's code would then fail to meet its spec, and nothing would regenerate it.

## 5. Lint, then read the plan

1. `vitrify lint` until it prints `lint clean`. Every finding ends `→ <fix>`.
2. `vitrify plan` reads the working tree, uncommitted edits included, and shows what the run would do: per SDD, the units it would generate and why (`new`, `unit changed`, `C-002 changed`, `sdd.md changed`, `<path> added`, `Q-003 resolved`), the SDDs it would test and why (`never tested`, `code changes`, `depends on <slug>`, `inputs changed`), blocked units, notes, and the uncommitted files. `vitrify plan --json` gives the same as JSON.
3. Check it against the change you meant:
   - A unit to generate that the change should not reach: the edit touched its reading set (a contract, the global region). Narrow the edit, or stamp the unit if its code needs no change.
   - An SDD whose commands read what you changed, but which is not to be tested: its `inputs` or `depends_on` misses the read. Declare it.
   - A unit you meant to regenerate that is not listed: the edit did not reach its reading set.

## 6. One commit, then one run

1. Commit the whole change in one commit on the mainline branch: every SDD's edits, the TDD revision, the pre-written tests, the stamped `state.json` files and the code written by hand. One commit is built by one run, so no run sees half of a change.
2. If `vitrify status` shows a run in progress, wait for it to end first: a run builds the commit it started from; a commit made during it is merged at publish, and an SDD whose inputs or spec it changed is tested again first.
3. Start one run: `vitrify brief run`.

What stays with the human: {{approval:change_handback}}every design decision and answer; machine setup (`vitrify init`, `vitrify probe`); settings.
