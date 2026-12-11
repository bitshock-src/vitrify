# Glossary

For anyone reading these pages or vitrify's output: every term they use, in alphabetical order.
The rules behind the spec terms are in `vitrify schema`.

| Term | Meaning |
|---|---|
| across units | a failure attributed to more than one unit, or to a unit other than the one whose row failed; usually a sign of an inexact contract |
| Active | an SDD that `vitrify run` builds; its TDD must be Approved. A `Draft` SDD is never built or tested |
| Approach | a unit's advisory region: algorithms, edge cases worth knowing, the tests the author expects. A session may follow it or choose otherwise, and lists a departure that matters among its report's decisions |
| attribution | placing a failing step on the units it points to, within the failing SDD and its upstream SDDs: a row on the units that list it, other steps on the owners of the files their output names. What it finds are leads; what no path explains is placed on no unit. It never starts work by itself |
| blocked | a unit that gets no session (its text has `OPEN(Q-###)` for an open question, a question a session raised is open and its trace matches, or its session failed twice, or named a cause in the machine or a fix outside the unit), or an SDD that cannot go on (a lint error, a blocked upstream SDD, a unit's question, a unit with no code, a handoff, repairs out of budget or changing nothing, an environment cause, a fix outside what a repair may change, mainline clashing with the run). A run with any ends `Blocked.` |
| bundle | an SDD's directory: `sdd.md`, `units/`, `contracts/`, `decisions.md` and `state.json`. A handoff bundle is `.vitrify/runs/<job>/handoff/<slug>.md`, with `<slug>.json` beside it: everything needed to act on an SDD blocked after a failing test pass, namely each failing step with a command that reproduces it, the leads, the units in scope, every session of the run in that scope with its report and the diff it landed, the kept work, the notes and the questions |
| carry over | a unit whose code landed on the previous run's work branch, by a session, a repair or a hand fix, whose trace still matches and whose files mainline has not changed: the next run needs no session for it. `vitrify plan` calls these units supplied |
| check tool | `vitrify check`, which a session runs, through a shell that allows only it and `vitrify note`, to preview what will land and run the SDD's `check` command, its commands and rows, or a narrowed command, each holding a command-pool token and cut off at `run.check_seconds`. A check is advice: only test passes decide |
| clean | a unit that is not dirty; an SDD whose test key matches its last passing test pass |
| code hash | a hash over the paths and blob ids of the files a unit's `owns` match, recorded at publish ([formats.md](formats.md#hashes)) |
| command pool | the run's `run.jobs` tokens; every test command, and every check a session runs, holds one while it runs |
| commands | an SDD's four shell commands, `bootstrap`, `build`, `lint` and `test`, each one command or `none`; and `check`, optional, which sessions run on their own files and no test pass runs |
| Constraints | a unit's binding region: exact surfaces no contract carries but something else relies on, and prohibitions, each with its reason |
| consumes | the contracts a unit reads: `C-###` of its own SDD, `<slug>:C-###` of another |
| contract | the exact surface between units, one file `contracts/C-###-<name>.md`, with a `Producer:` |
| dead run | a run whose record says it is running while no process holds its lock |
| depends_on | the SDDs whose code an SDD's commands read. It decides test keys, when failures are acted on and publish order, never generation order. No cycles |
| dirty | a unit that needs code, or whose code (generated tests included) differs from its code hash when its SDD last passed; its rows run in the next test pass |
| downstream | the SDDs that depend on an SDD, directly or through others |
| edit worktree | `edit` in `run.worktree_dir`: a checkout of the work branch's head that `vitrify edit` makes, for a hand fix |
| flaky | a row that failed while other commands ran, then passed run alone; it passes, and the report names it |
| generate session | a unit's first session, in the `generate` role: it writes the unit's code and tests, checks them with the check tool where its role has one, and reports |
| generated test | a test file a unit owns and writes; a row that runs it by name binds that name, and the rest of the unit's tests are its session's choice |
| global region | the Ground Rules and Technology Decisions of `sdd.md`, in every unit's reading set |
| hand fix | a change to units' code made in the edit worktree and landed on the work branch by `vitrify land`, as one commit `vitrify: hand fix <slug>:<U-###>`; the SDD's publish names it `fixed by hand` |
| handoff | blocking a failing SDD with its handoff bundle instead of repairing it: at once under `vitrify run --handoff`, and in a plain run when its repairs run out or cannot go on |
| harness | the coding-agent CLI that runs sessions: Claude Code, Codex or OpenCode |
| home | `VITRIFY_HOME`, default `~/.vitrify`: `config.toml` and `worktrees/` |
| inputs | the paths outside every scope root that an SDD's commands read; absent means every such tracked path |
| job id | a run's name, `run-<UTC>-p<pid>`, and its directory under `.vitrify/runs/`; `vitrify repair` records itself as `repair-<UTC>-p<pid>` |
| kept work | what a session that ended without landing had written, kept as `refs/vitrify/partial/<slug>/<U-###>`, or `refs/vitrify/partial/<slug>/repair` for an SDD's repair; the next session of its unit or SDD starts from it, in this run or the next |
| landing | writing a finished session's owned files onto the work branch, in one commit |
| lead | a unit a failure's output or row points to; it guides a repair, and decides nothing |
| lean | the brief variant for frontier models: reasons, and room to decide inside the unit. A role profile's `brief` names its variant |
| mainline | the branch a run publishes to: the `mainline` setting, else the primary checkout's branch |
| needs code | a unit with no trace, whose trace does not match, or whose recorded questions have all been resolved: it gets a session |
| needs testing | an SDD whose test key differs from its recorded one |
| notes log | `.vitrify/runs/<job>/notes/<slug>.jsonl`, one per SDD: what sessions left with `vitrify note`, and the notes, decisions and problems of their reports. Later sessions of the SDD, and of SDDs downstream of it, read it |
| owns | a unit's globs: the files only it writes. No two units, in any SDDs, match one path |
| pre-written test | a test file no unit owns; the author writes it with the spec, and no session may change it |
| primary checkout | the repository's main working tree, which follows each publish when it has mainline checked out |
| probe record | the `[probe]` tables of `~/.vitrify/config.toml`: what `vitrify init` and `vitrify probe` found, each role's check tool included ([harnesses.md](harnesses.md#the-probe-record)) |
| publish | one commit of one SDD's tested changes onto mainline |
| question | a `Q-###` entry of `decisions.md`, open until its parenthesis says resolved |
| reading set | what a session reads of the spec: the global region, the unit file, its consumed contracts; held to `lint.readset_budget_bytes` |
| repair | a session, in the `repair` role, that reads a failing SDD's whole failure and fixes the code of the SDD and its upstream SDDs, or, through `vitrify repair <slug>:<U-###>`, one unit's; a repair cycle is one repair that changed code, then the test pass again |
| role | `generate` or `repair`, each with its own harness profile: model, effort, brief variant and tools |
| row | one line of a unit's Verification table: the requirements it covers and a command that passes on exit 0 |
| scope root | a file or directory an SDD governs; no two SDDs share one |
| SDD | the buildable spec derived from a TDD: units, contracts, commands and tests, as a bundle |
| session | one headless harness process: a `generate` session writes one unit's code, a `repair` session fixes a failure |
| session pool | one worktree per worker slot, `s0`, `s1`, …, outside the repository |
| stall | a session's output silent for `run.stall_seconds` (600 seconds more once its stream holds a result): the run stops it and keeps its work, and the stop counts as a failed session, which is tried once more |
| stamp | `vitrify stamp`: recording units as generated from their current spec, for code written by hand and for edits that change no behavior |
| strict | the brief variant for smaller models: more structure, and less left to the session's choice. A role profile's `brief` names its variant |
| TDD | the technical design an SDD is derived from; its `status` must be Approved for an Active SDD. Sessions read it for the reasons the spec cites |
| test checkout | `test-<slug>`, the worktree an SDD's test passes run in; it keeps ignored files, and deleting it starts it clean |
| test key | a hash of everything an SDD's test pass reads ([formats.md](formats.md#hashes)) |
| test pass | one run of an SDD's test sequence in its test checkout: Bootstrap, then Build, then Lint and Test one after the other while the dirty units' rows run beside them. A failing Bootstrap ends it; a failing Build runs Lint, then ends it |
| trace | the files a unit's code was generated from, as git blob ids, recorded in `state.json` |
| unit | one file `units/U-###-<name>.md`: what one session builds, with Requirements, Constraints, Approach and Verification |
| unmanaged | paths inside the scope roots that no unit writes: vendored code, committed tool output |
| upstream | the SDDs an SDD's `depends_on` names, transitively |
| work branch | `refs/vitrify/work`: mainline plus every landed, unpublished change. A run that does not complete keeps it, for the next run and for `vitrify edit`, `vitrify land` and `vitrify repair` |
