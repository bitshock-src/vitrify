# Fixing a blocked run

For people whose run ended `Blocked.` (exit 2), or refused to start (exit 3). This page goes
through each cause the report can give, where to find the evidence, and what to change. Every SDD
the report lists as `published` is already on your mainline branch; only the blocked ones wait.
A blocked SDD's line gives its cause after `blocked`, then, after a failing test pass, the units
the failure points to (`leads`) and its handoff bundle. A blocked unit of an SDD that published
anyway, and a problem a session reported, are on `note` lines. The `work` line names the work
branch the run kept: it holds every change that landed and was not published.

```text
Blocked.
  calc   blocked    handed off: row `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_evaluator.py` · leads U-003 · .vitrify/runs/run-20261127T101500Z-p4242/handoff/calc.md
  work   refs/vitrify/work at c3d4e5f (kept)
…
```

## The general loop

1. Read the SDD's line in the report (`vitrify status` prints it again), and its bundle when the
   line names one.
2. Find the evidence in `.vitrify/runs/<job>/`.
3. Fix the spec, the code or the machine, as below.
4. A spec fix: `vitrify lint`, `vitrify plan`, one commit. A code fix: `vitrify land`, or
   `vitrify repair`. Then `vitrify run`.

The next run reuses the work branch: units whose spec did not change are not generated again,
code a repair or a hand fix changed there is kept, and their SDDs start at testing.

## The handoff bundle

Every SDD blocked after a failing test pass gets a bundle, in a plain run and with
`vitrify run --handoff` alike: `.vitrify/runs/<job>/handoff/<slug>.md` to read, and `<slug>.json`
with the same content for tools. It holds what you need to act without reading the whole run:

- the cause, the failing pass, and the commit it tested on `refs/vitrify/work`;
- each failing step: its command, exit status, duration, log and output tail, and a command that
  reproduces it, `cd <test checkout> && <command>`. The test checkout stays at the failing commit
  until the SDD's next pass. When Build failed, Lint ran, and Test and the rows did not;
- the leads: the units each failing step points to, the owners of the paths its output names, or
  the unit whose row it is. A lead guides a fix and decides nothing; a failure no path explains is
  placed on no unit;
- the units in scope, the SDD's and its upstream SDDs', with the paths each owns and reads;
- every session of those units in the run: its outcome, notes, decisions, problems and closing
  text, the paths it landed and the diff of its landing, and the work kept from a session that
  ended without landing;
- the SDD's notes log, the questions sessions raised, and what can be done next.

`vitrify status` lists the bundles written so far.

## An SDD handed off

```text
  calc   blocked    handed off: row `SDD_REQUIRE_IMPL=1 python3 -m unittest tests/test_evaluator.py` · leads U-003 · .vitrify/runs/run-20261127T101500Z-p4242/handoff/calc.md
```

`vitrify run --handoff` generates and tests as a plain run does, but a failing SDD gets no repair
session: it is blocked at once with its bundle, and every other SDD goes on. Read the bundle, then:

- The code is wrong, and its fix meets the spec: fix it yourself
  ([Fixing the code by hand](#fixing-the-code-by-hand)), or delegate it
  ([Delegating to repair sessions](#delegating-to-repair-sessions)).
- The spec is wrong (an inexact contract, a contradiction, a wrong row): fix it as in
  [Repairs ran out](#repairs-ran-out), and commit it.
- It needs a decision or a change to a pre-written test: as in
  [A unit asks a question](#a-unit-asks-a-question).
- It needs the machine: [An environment cause](#an-environment-cause).

Then run again, with `--handoff` or without: what landed is tested, and only what changed is
generated.

## Fixing the code by hand

A blocked SDD's code is on the work branch only, so it is fixed there, not on mainline:

```sh
vitrify edit
```

`vitrify edit` prints the path of the edit worktree, a checkout of the work branch's head in
`run.worktree_dir` (by default `~/.vitrify/worktrees/<repo>-<hash>/edit`). Make the fix there and
check it with the SDD's own commands in that worktree, then land it:

```sh
vitrify land --dry-run
vitrify land -m "the evaluator divided before checking for zero"
```

`--dry-run` prints each path that would land, with its unit. `vitrify land` commits every change
in the edit worktree onto the work branch, all or nothing, as `vitrify: hand fix calc:U-003` with
your `-m` text as the body, and records each unit it touches as written from its current spec, so
the next run starts no session for it. The next run, with `--handoff` or without, tests what
landed, and the SDD's publish commit names it: `vitrify: publish calc — fixed by hand U-003`.

`vitrify land` refuses with exit 3, naming each path:

| Refusal | Fix |
|---|---|
| `there is no work branch (refs/vitrify/work): no run left code to fix → vitrify run --handoff` | the code is on mainline, so fix it there, or it was never generated |
| `the edit holds paths no unit may land: <path> (<where it belongs>) → …` | take those paths out of the edit, then land. A pre-written test or a spec file changes with the spec, and an input outside every scope root on its own, each committed on mainline |
| `another landing changed <paths> on the work branch since vitrify edit → …` | keep your edit aside, run `vitrify edit --discard` to start from the new head, and make it again |
| `a run is in progress → vitrify status` | wait for the run to end: it owns the work branch until then |

`vitrify edit` refuses too while the edit worktree holds changes that did not land: land them, or
drop them with `vitrify edit --discard`.

A hand fix meets the spec as it is. When the fix needs a contract or a requirement to change,
change the spec instead and commit it: the units it affects are generated again. Code a published
SDD already has on mainline is fixed on mainline: edit it and commit, and the next run tests it
with that unit's rows and starts no session for it.

## Delegating to repair sessions

```sh
vitrify repair calc --hint "the evaluator divides before it checks for zero"
vitrify repair calc:U-003
```

`vitrify repair` runs repair sessions on the work branch's head, and reads the failure from the
newest bundle of the target's SDD. A target `<slug>` gets one session for the SDD's whole failure,
which may change any path a unit of the SDD or of its upstream SDDs owns; `<slug>:<U-###>` gets
one for that unit's owned paths. Several targets run side by side within `run.workers`, and
`--hint` reaches every session's prompt. Each session lands as in a run, as one commit on the work
branch.

It prints each session's report: its outcome, the paths that landed, were dropped or conflicted
with another landing, and its notes, decisions, problems and questions. It exits 0 when every
session reported done, and 2 when one ended blocked or failed. It neither tests nor publishes, and
appends no question to `decisions.md`: answer one it prints as in
[A unit asks a question](#a-unit-asks-a-question). Its records are in
`.vitrify/runs/repair-<UTC>-p<pid>/`. Then run again to test what landed.

## A unit asks a question

```text
  calc   blocked    U-003 asks Q-002: "Is 2(3) an implicit multiplication?"
```

or, when the rest of calc published:

```text
  note   calc U-003 asks Q-002: "Is 2(3) an implicit multiplication?"
```

Inside its unit a session decides what the spec leaves open, and lists those decisions in its
report. It stops only at a gap others depend on: a surface no contract fixes, a conflict with a
contract, a requirement, a Constraint or a pre-written test, or a choice the TDD owns. It then
asks every question at once; each becomes its own `Q-###`, and the line lists them:
`U-003 asks Q-002: "…" · Q-003: "…"`. The run appended each question to the SDD's `decisions.md`
as the next free id, and published it even though the unit's code was not; the publish commit's
subject then ends `asked Q-002`:

```markdown
- **Q-002** (2026-11-27, open) — reported by run-20261127T101500Z-p4242 on U-003: Is 2(3) an implicit multiplication? Blocks U-003.
```

A generate session's questions park its unit only: the rest of the SDD is published when its Test
skips the missing code, and the unit gets no session until its questions are resolved or its spec
changes. A repair session's questions each name the unit they park, and block the whole SDD, with
its bundle, since its failure waits on the answers. To answer:

1. Decide. If the answer changes the design, revise the TDD first
   ([write-a-tdd.md](write-a-tdd.md#revising-an-approved-tdd)).
2. Write the answer into the text it decides: here, U-003's requirements and calc's C-003 grammar,
   and the pre-written tests that exercise C-003.
3. Edit each entry's parenthesis to `(2026-11-27, resolved 2026-11-28)`. Never delete an entry.
4. Once every question the unit waits on is resolved, `vitrify plan` lists U-003 to generate.
   Commit and run.

A question you left open yourself, with `OPEN(Q-###)` in a unit's text, shows in `vitrify plan` as
`blocked  calc U-006: Q-003 is open`. Answer it the same way, removing the `OPEN(Q-###)` markers.

## Repairs ran out

In a plain `vitrify run`, a failing SDD gets one repair session per failing test pass. The session
reads the whole failure (every failing step with its output, and the leads), may change the code
of every unit of the SDD and of its upstream SDDs, checks its fix, and lands it; the SDD is then
tested again. The SDD is blocked, with its bundle, when:

- it used its `run.repair_cycles` repairs (5) and the last pass failed too:
  `repair budget spent after 6 test passes: <the failing steps>`;
- a repair changed no file: `repairs changed nothing: <the failing steps>`.

The failing steps' output is in `.vitrify/runs/<job>/tests/<slug>/<pass>/<step>.log`, one
directory per test pass, with `<step>` one of `bootstrap`, `build`, `lint`, `test` and `row-<k>`;
`vitrify status` lists the failing steps with their logs. Each repair session's prompt and output
are in `.vitrify/runs/<job>/sessions/<slug>-repair-<n>.{prompt,out,err}`, and the bundle holds its
report and the diff it landed. Read the last pass first. Repeated failures of the same check
usually mean a spec defect, not bad luck:

| You find | Fix |
|---|---|
| two units disagree on a name, import or type | the contract between them is inexact: make it exact |
| a unit's requirements contradict each other, a Constraint or a contract | edit the unit or the contract |
| a row fails even with correct code, or passes with none | fix the row: hermetic, and failing when its code is absent |
| a pre-written test asserts something the spec does not say | fix the test or the spec, so they agree |
| first passes fail across units whose specs hold up: the sessions' work is shallow | raise the generate role's `effort`, or its model, first: it is the cheapest lever, and the report's `roles` line shows what each role ran with. Then make contracts more exact, or split units |

A role's `effort` and `model` are in its `[harness.<name>.generate]` table
([reference/configuration.md](../reference/configuration.md)). Sessions never edit pre-written
tests; a session that disagrees with one asks a question instead. When the code is close, fix it
yourself or delegate it, as for [an SDD handed off](#an-sdd-handed-off).

## The fix lies elsewhere

```text
  calc   blocked    the fix lies outside what a repair may change: <path and the change it needs> · leads U-003 · …
```

A repair session found that the fix needs a path outside its scope, and named it. It is not a
question, and no `Q-###` is added. A pre-written test or a spec file changes with the spec; an
input outside every scope root is committed on mainline. A generate session can stop the same way
for its unit, which then has no code: `U-003 has no code: the fix lies outside what its session
may change: …`.

## An environment cause

The SDD is blocked with the cause itself as its reason, such as a missing interpreter, a service
that is down, or a network failure: something neither the code nor Bootstrap can fix. A repair
session named it. When a generate session names one, its unit has no code, and the SDD is not
tested without it: `U-003 has no code: <cause>`. `its test checkout cannot be used: …` is a cause
in the machine too. Fix the machine, then run again. If the SDD's Bootstrap should have provided
it, make Bootstrap provide it: it must bring the environment up to date, idempotently, in a
checkout that keeps the files of earlier passes.

A test checkout whose ignored files are in a bad state (a broken environment, stale build output)
can be started clean by deleting it: it is `test-<slug>` under
`~/.vitrify/worktrees/<repo>-<hash>/` (in the vitrify home), unless `run.worktree_dir` says
otherwise. The next pass makes a fresh one.
[reference/troubleshooting.md](../reference/troubleshooting.md) has more symptoms.

## A session failed twice

A session that ends without a readable report, crashes, exits with an error, or is stopped for
silence is tried once more; the retry is told why the last one ended, and starts from its work.
A second failure blocks:

- a generate session's unit, `session failed twice: <cause> · log <path>`, and so its SDD, which is
  not tested while a unit has no code: `U-003 has no code: session failed twice: <cause> · log <path>`;
- an SDD's repair session, the SDD, with its bundle:
  `repair session failed twice: <cause> · log <path>`.

Read the log in `.vitrify/runs/<job>/sessions/`:

- a sign-in or harness error: sign the harness CLI in again, then `vitrify probe`;
- `stopped: output silent for 300 s`: the session wrote nothing for `run.stall_seconds`, and the run
  stopped it. A session has no time limit, and one at work keeps writing output, so silence means
  it hung, often on a command that waits for input or a service that never answers; the end of its
  `.out` log shows what it was doing. Once its stream holds a result, it gets 600 seconds more,
  for a command it left running in the background. When your sessions' own commands are slow and
  print nothing for that long, raise `run.stall_seconds`.

No session's work is thrown away. A session that ends without landing (stopped, crashed, blocked,
without a report, rate-limited, or cut off by Ctrl-C) keeps everything it wrote as
`refs/vitrify/partial/<slug>/<U-###>`, or `refs/vitrify/partial/<slug>/repair` for an SDD's repair,
and the bundle names it. The next session of that unit or SDD, in this run or the next, starts
from it. `git show refs/vitrify/partial/calc/U-003` shows it; it is deleted when its unit lands.

A rate limit or an overloaded service is no failure: the session is dispatched again after a
back-off of 30 seconds, doubling up to 15 minutes, and the attempt does not count. Its
`session-failed` event line says `dispatched again in 30s`.

When the first three sessions of a run all end without a report within a minute, the run stops
at once, reports `Failed.` and exits 1 with `error: the harness fails: <stderr tail> → vitrify probe`. The harness broke after it was last probed,
often through an expired sign-in. Fix it, run `vitrify probe`, and run again.

## An upstream SDD is blocked

An SDD's failures are acted on, and it is published, only after every SDD in its `depends_on` has
passed. Its line reads `upstream <slug> is blocked`. Fix the upstream SDD; this one follows it in
the next run.

## A lint error

A lint error blocks its SDD (`lint [L4] <subject>: <cause>`, with `(and <n> more)` when there are
several) and every SDD downstream of it (`depends on <slug>, which has lint errors`); the rest
build. `vitrify lint` prints each finding with its fix, as `<slug>: [L4] <subject>: <cause> →
<fix>`. A cycle among SDDs is the exception: it refuses the whole run
(`error: SDDs depend on each other: …`), and is broken by moving the shared code into an SDD both
depend on, or by reading the other side through a contract only.

## Mainline moved during the run

Publishing compares mainline with the commit the run started from.

- New commits that changed nothing the SDD reads: the publish is rebuilt on the new tip, and you
  see nothing.
- New commits that changed the SDD's spec or an input: the SDD is tested again first. When they
  cannot be merged into the work branch, the SDD is blocked with
  `mainline conflicts with the work branch: <paths>`.
- New commits that changed a file a unit of this run generated: the SDD is blocked with
  `mainline changed generated files: <paths>`. Decide which version stands, commit it, and run
  again.
- Five rejected publishes in a row: the SDD is blocked with `mainline keeps moving`. Run again when
  mainline is quiet.

## Your local change was left alone

When your checkout has mainline checked out, it follows each publish. A local change in the way is
left as it is, and the run warns and adds a `note` line to the report:

```text
  note   the primary checkout still holds 3e9f2a1: calc/tokenizer.py in the way → move them aside and run `git read-tree -m -u <from> HEAD`, or run vitrify again
```

The publish's event line ends with the same warning. Nothing is lost: move your change aside, then
run the `git read-tree` command the note gives, or run vitrify again, which first brings the
checkout up to date when nothing is in the way. When something is still in the way and it shows as
an uncommitted file, the next run refuses with exit 3 and
`error: the primary checkout still holds <short>: <paths> in the way → …`, the same message; clear
the paths, then run.

## A flaky row

```text
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
```

Not a blocker: the row passed when run on its own. But it is not hermetic. Give it its own temp
directory and ports, and no shared state, so it passes beside the other commands.

## When the run refuses

A refusal exits 3 before anything starts, with `error: <cause> → <fix>` on the last line of stderr:

| Cause | Fix |
|---|---|
| `a run is in progress` | `vitrify status`; wait for it, or stop it |
| `uncommitted changes under an SDD directory: <paths>` | commit them, then run |
| `the primary checkout still holds <short>: <paths> in the way → …` | an earlier publish left your checkout behind: move the paths aside and run the `git read-tree` command it gives, or run vitrify again |
| a spec file that cannot be read, such as an SDD not at schema 4.0 or a `state.json` of another format, named with its path | bring it to the current format (`vitrify schema`), as the fix after `→` says; [reference/upgrading.md](../reference/upgrading.md) covers specs and records of an older vitrify |
| `no SDD is Active, so there is nothing to build` | write one (`vitrify new sdd <slug>`), or set a finished one `Active` |
| `SDDs depend on each other: …` | break the cycle, as above |
| `the primary checkout is detached and no mainline is set` | check out the mainline branch, or set `mainline` |
| `no working harness is recorded`, or `harness.preferred` not recorded as working | `vitrify probe` |
| the machine is not set up (`… not set up on this machine: <path> not found`) | `vitrify init` |
