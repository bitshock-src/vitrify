# Fixing a blocked run

For people whose run ended `Blocked.` (exit 2), or refused to start (exit 3). This page goes
through each cause the report can give, where to find the evidence, and what to change. Every SDD
the report lists as `published` is already on your mainline branch; only the blocked ones wait.
A blocked SDD's line gives its cause after `blocked`; a blocked unit of an SDD that published
anyway is on a `note` line.

## The general loop

1. Read the SDD's line in the report (`vitrify status` prints it again).
2. Find the evidence in `.vitrify/runs/<job>/`.
3. Fix the spec, the code or the machine, as below.
4. `vitrify lint`, `vitrify plan`, one commit, `vitrify run`.

The next run reuses the work branch: units whose spec did not change are not generated again, and
their SDDs start at testing.

## A unit asks a question

```text
  calc   blocked    U-003 asks Q-002: "Is 2(3) an implicit multiplication?"
```

or, when the rest of calc published:

```text
  note   calc U-003 asks Q-002: "Is 2(3) an implicit multiplication?"
```

A session (or the judge) found the spec silent or contradictory and stopped rather than guess.
The run appended the question to the SDD's `decisions.md` as the next free id, and published it
even though the unit's code was not; the publish commit's subject then ends `asked Q-002`:

```markdown
- **Q-002** (2026-11-27, open) — reported by run-20261127T101500Z-p4242 on U-003: Is 2(3) an implicit multiplication? Blocks U-003.
```

The rest of the SDD is published when its Test skips the missing code; the unit gets no session
until the question is resolved or its spec changes. To answer it:

1. Decide. If the answer changes the design, revise the TDD first
   ([write-a-tdd.md](write-a-tdd.md#revising-an-approved-tdd)).
2. Write the answer into the text it decides: here, U-003's requirements and calc's C-003 grammar,
   and the pre-written tests that exercise C-003.
3. Edit the entry's parenthesis to `(2026-11-27, resolved 2026-11-28)`. Never delete an entry.
4. `vitrify plan` now lists U-003 to generate. Commit and run.

A question you left open yourself, with `OPEN(Q-###)` in a unit's text, shows in `vitrify plan` as
`blocked  calc U-006: Q-003 is open`. Answer it the same way, removing the `OPEN(Q-###)` markers.

## Repairs ran out

The SDD failed, repair sessions tried, and the budget ended:

- a unit used its `run.repair_attempts` repairs (3) and the judge chose a question or a block;
  or the judge, asked about the failure, named nothing to act on: `the judge found nothing to
  repair`;
- the SDD used its `run.repair_cycles` test passes after its first (5):
  `repair budget spent after 6 test passes: <the failing steps>`;
- a repair cycle changed no file: `repairs changed nothing: <the failing steps>`.

The failing steps' output is in `.vitrify/runs/<job>/tests/<slug>/<pass>/<step>.log`, one
directory per test pass, with `<step>` one of `bootstrap`, `build`, `lint`, `test` and `row-<k>`;
`vitrify status` lists the failing steps with their logs. Each repair session's prompt and output
are in `.vitrify/runs/<job>/sessions/<slug>-<unit>-<n>.{prompt,out,err}`. Read the last pass first. Repeated failures of the same check
usually mean a spec defect, not bad luck:

| You find | Fix |
|---|---|
| two units disagree on a name, import or type | the contract between them is inexact: make it exact |
| a unit's requirements contradict each other or a contract | edit the unit or the contract |
| a row fails even with correct code, or passes with none | fix the row: hermetic, and failing when its code is absent |
| a pre-written test asserts something the spec does not say | fix the test or the spec, so they agree |
| a unit timed out or is too large to get right | split it, moving the shared surface into a contract |

Sessions never edit pre-written tests; a repair session that disagrees with one reports a question
instead. If the code is close and you would rather fix it yourself, edit it and commit: the next
run tests it with that unit's rows and starts no session for it. If you also edited the unit's
spec to match, record that with `vitrify stamp calc:U-003` before the commit.

## An environment cause

The SDD is blocked with the cause itself as its reason, such as a missing interpreter, a service
that is down, or a network failure: something neither the code nor Bootstrap can fix. A repair
session or the judge named it. Fix the machine, then run
again. If the SDD's Bootstrap should have provided it, make Bootstrap provide it: it must bring
the environment up to date, idempotently, in a checkout that keeps the files of earlier passes.

A test checkout whose ignored files are in a bad state (a broken environment, stale build output)
can be started clean by deleting it: it is `test-<slug>` under
`~/.vitrify/worktrees/<repo>-<hash>/` (in the vitrify home), unless `run.worktree_dir` says
otherwise. The next pass makes a fresh one.
[reference/troubleshooting.md](../reference/troubleshooting.md) has more symptoms.

## A session failed twice

A session that ends without its report, times out or crashes is tried once more; the second time,
its unit is blocked: `U-004 session failed twice: <cause> · log <path>`. Read the log in
`.vitrify/runs/<job>/sessions/`:

- a sign-in or harness error: sign the harness CLI in again, then `vitrify probe`;
- a timeout after `run.session_timeout_minutes`: the unit is too large; split it.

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
- New commits that changed the SDD's spec or an input: the SDD is tested again first.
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
| a spec file that cannot be read, such as an SDD not at schema 3.0, named with its path | bring it to the current schema (`vitrify schema`), as the fix after `→` says |
| `no SDD is Active, so there is nothing to build` | write one (`vitrify new sdd <slug>`), or set a finished one `Active` |
| `SDDs depend on each other: …` | break the cycle, as above |
| `the primary checkout is detached and no mainline is set` | check out the mainline branch, or set `mainline` |
| `no working harness is recorded`, or `harness.preferred` not recorded as working | `vitrify probe` |
| the machine is not set up (`… not set up on this machine: <path> not found`) | `vitrify init` |
