# Glossary

For anyone reading these pages or vitrify's output: every term they use, in alphabetical order.
The rules behind the spec terms are in `vitrify schema`.

| Term | Meaning |
|---|---|
| across units | a failure attributed to more than one unit, or to a unit other than the one whose row failed; usually a sign of an inexact contract |
| Active | an SDD that `vitrify run` builds; its TDD must be Approved. A `Draft` SDD is never built or tested |
| attribution | mapping a failing step to the units that own it: a row to the units that list it, other steps to the owners of the files their output names. What no path explains goes to the judge |
| blocked | a unit that gets no session (its text has `OPEN(Q-###)` for an open question, a question a session or the judge raised is open and its trace matches, or its session failed twice), or an SDD that cannot go on (a lint error, a blocked upstream SDD, a unit's question, repairs out of budget or changing nothing, an environment cause, mainline clashing with the run). A run with any ends `Blocked.` |
| bundle | an SDD's directory: `sdd.md`, `units/`, `contracts/`, `decisions.md` and `state.json` |
| carry over | a unit landed on the previous run's work branch whose trace still matches and whose files mainline has not changed: the next run needs no session for it. `vitrify plan` calls these units supplied |
| clean | a unit that is not dirty; an SDD whose test key matches its last passing test pass |
| code hash | a hash over the paths and blob ids of the files a unit's `owns` match, recorded at publish ([formats.md](formats.md#hashes)) |
| command pool | the run's `run.jobs` tokens; every test command holds one while it runs |
| commands | an SDD's four shell commands, `bootstrap`, `build`, `lint` and `test`, each one command or `none` |
| consumes | the contracts a unit reads: `C-###` of its own SDD, `<slug>:C-###` of another |
| contract | the exact surface between units, one file `contracts/C-###-<name>.md`, with a `Producer:` |
| dead run | a run whose record says it is running while no process holds its lock |
| depends_on | the SDDs whose code an SDD's commands read. It decides test keys, when failures are acted on and publish order, never generation order. No cycles |
| dirty | a unit that needs code, or whose code (generated tests included) differs from its code hash when its SDD last passed; its rows run in the next test pass |
| downstream | the SDDs that depend on an SDD, directly or through others |
| flaky | a row that failed while other commands ran, then passed run alone; it passes, and the report names it |
| generate session | a unit's first session, in the `generate` role |
| generated test | a test file a unit owns and writes; its Implementation names it and what it asserts |
| global region | the Ground Rules and Technology Decisions of `sdd.md`, in every unit's reading set |
| harness | the coding-agent CLI that runs sessions: Claude Code, Codex or OpenCode |
| home | `VITRIFY_HOME`, default `~/.vitrify`: `config.toml` and `worktrees/` |
| inputs | the paths outside every scope root that an SDD's commands read; absent means every such tracked path |
| job id | a run's name, `run-<UTC>-p<pid>`, and its directory under `.vitrify/runs/` |
| judge | one model call, in the `judge` role, that places failures no path explains and decides for units out of repair attempts |
| landing | writing a finished session's owned files onto the work branch, in one commit |
| mainline | the branch a run publishes to: the `mainline` setting, else the primary checkout's branch |
| needs code | a unit with no trace, whose trace does not match, or whose recorded question has been resolved: it gets a session |
| needs testing | an SDD whose test key differs from its recorded one |
| owns | a unit's globs: the files only it writes. No two units, in any SDDs, match one path |
| pre-written test | a test file no unit owns; the author writes it with the spec, and no session may change it |
| primary checkout | the repository's main working tree, which follows each publish when it has mainline checked out |
| probe record | the `[probe]` tables of `~/.vitrify/config.toml`: what `vitrify init` and `vitrify probe` found ([harnesses.md](harnesses.md#the-probe-record)) |
| publish | one commit of one SDD's tested changes onto mainline |
| question | a `Q-###` entry of `decisions.md`, open until its parenthesis says resolved |
| reading set | what a session reads of the spec: the global region, the unit file, its consumed contracts; held to `lint.readset_budget_bytes` |
| repair | a session, in the `repair` role, that fixes a unit from the failure output; a repair cycle is the repairs of one failed pass, then the pass again |
| role | `generate`, `repair` or `judge`, each with its own harness profile and permissions |
| row | one line of a unit's Verification table: the requirements it covers and a command that passes on exit 0 |
| scope root | a file or directory an SDD governs; no two SDDs share one |
| SDD | the buildable spec derived from a TDD: units, contracts, commands and tests, as a bundle |
| session | one headless harness process that writes one unit's code: `generate` first, `repair` after a failure |
| session pool | one worktree per worker slot, `s0`, `s1`, …, outside the repository |
| stamp | `vitrify stamp`: recording units as generated from their current spec, for code written by hand and for edits that change no behavior |
| TDD | the technical design an SDD is derived from; its `status` must be Approved for an Active SDD |
| test checkout | `test-<slug>`, the worktree an SDD's test passes run in; it keeps ignored files, and deleting it starts it clean |
| test key | a hash of everything an SDD's test pass reads ([formats.md](formats.md#hashes)) |
| test pass | one run of an SDD's test sequence in its test checkout: Bootstrap, then Build, then Lint and Test one after the other while the dirty units' rows run beside them |
| trace | the files a unit's code was generated from, as git blob ids, recorded in `state.json` |
| unit | one file `units/U-###-<name>.md`: what one session builds, with Requirements, Implementation and Verification |
| unmanaged | paths inside the scope roots that no unit writes: vendored code, committed tool output |
| upstream | the SDDs an SDD's `depends_on` names, transitively |
| work branch | `refs/vitrify/work`: mainline plus every landed, unpublished change |
