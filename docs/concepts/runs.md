# Runs: generate, test, repair, publish

For anyone who starts runs or reads their reports, from the shell or through an agent. This page
explains what `vitrify run` does with committed specs, and why it can be trusted to skip work.

## The shape of a run

```text
           ┌──────────── repair sessions land ───────────┐
           ▼                                              │
 needs code ──► generate ──► lands ──► test pass ──► fail ┴─► repair (attributed units)
                                           │
                                           └──► pass ──► publish (with upstream SDDs) ──► mainline
```

The three phases run per SDD, not in lockstep across the repository: an SDD is tested as soon as
its own code and its upstream SDDs' code has landed, and repaired as soon as its results are in,
while other SDDs are still generating.

## Start

A run builds the commit at the head of your mainline branch: the `mainline` setting, or else the
branch your checkout has checked out. Before the first session it:

1. takes the repository's run lock, `.vitrify/run.lock`, so only one run builds a repository at a
   time;
2. refuses when a file under an SDD directory has uncommitted changes, because it builds commits
   (`vitrify plan` shows the effect of uncommitted edits instead);
3. reads every SDD at the mainline head, refusing when one is not at schema 3.0 or none is
   Active, and lints them. A cycle among SDDs refuses the whole run; any other lint error blocks
   its SDD and the SDDs downstream of it, and the rest go on;
4. takes the harness from the probe record that `vitrify init` and `vitrify probe` keep: the
   `harness.preferred` setting, else the first of `claude`, `codex` and `opencode` recorded as
   working;
5. prints its header (the job id, mainline, the harness, the worker and job counts, and
   `Watch: vitrify status --follow`) and its plan, then starts sessions.

A refusal exits 3 with `error: <cause> → <fix>`. Before it, the run catches a primary checkout
left behind by an earlier publish up to mainline; when something is still in the way and it shows
as an uncommitted file, that is a refusal too (see [The end, and resuming](#the-end-and-resuming)).
None of this runs an SDD command, so the first
session starts within seconds. When there is nothing to do, the run prints `Complete.` after its
plan and exits 0 at once.

## Phase 1: generate

Every unit that needs code gets a session as soon as a worker slot is free (`run.workers`, 20 by
default). Each session runs in its own worktree from a pool outside your repository, and its prompt
holds the unit's whole reading set, the paths it owns, and the paths of the pre-written tests its
rows name. When a unit is being regenerated, the prompt also shows what changed in its spec after
its code was written, so a session whose unit needs no change sees that at once.

A generate session writes only its owned paths and runs nothing: no build, no tests, no git. It
ends with a one-line report: done, or blocked with one question.

**Landing.** When a session ends, the files its unit owns are committed onto the *work branch*,
`refs/vitrify/work`, which holds mainline plus every landed, unpublished change, together with the
unit's trace in the work branch's `state.json`. Anything else the session wrote (another unit's
files, spec files, pre-written tests, `unmanaged` paths) is dropped, recorded, and told to the
unit's next repair. Landing takes milliseconds and touches no checkout.

A session that ends without a report, times out (`run.session_timeout_minutes`, 30 by default) or
crashes is tried once more, then its unit is blocked with its log path. When the first three
sessions of a run all end without a report within 60 seconds of starting, the harness itself is
broken (an expired sign-in, say), and the run stops with `error: the harness fails: <its last
error line> → vitrify probe`.

## Phase 2: test

An SDD is tested once it needs testing, no unit of it or of its upstream SDDs needs code or is in
a session, and no upstream SDD is blocked. A *test pass* runs in the SDD's own test checkout,
`test-<slug>`, reset to the head of the work branch. The checkout persists across passes and runs
and keeps its ignored files, so environments and build output carry over:

1. Bootstrap, then Build. A failure here ends the pass.
2. Lint, then Test, the whole suite, one after the other.
3. Beside them, the Verification rows of every *dirty* unit (one whose spec, code or tests
   changed), each distinct command once, side by side. With `test: none`, every row runs. A
   blocked unit's rows do not run: it has no code to check.

A failure from step 2 on does not end the pass, so one pass collects every failure. Each command
holds one token of the run's command pool, `run.jobs` (0, the default, is one per core), and the
highest-priority SDD is served first. A row that failed while other commands ran is run once more,
alone, after the rest; if it then passes, it passes, and the report names it flaky.

A tree that passed is never tested again: an SDD needs testing only when its test key, a hash of
everything its pass reads, differs from the key of its last passing pass. A regenerated unit whose
session changed no code therefore leaves its SDD's record standing. See [state.md](state.md).

## Phase 3: repair

A failure is mapped to the units that own it, by rules, not by a model:

- a failing row goes to the units whose Verification tables list it;
- a failing command goes to the owners of the files its output names, and a failing pre-written
  test to the units whose rows name it;
- of those, the units whose code changed in this run are kept when there are any.

A failing pass is acted on only once every upstream SDD has passed at its current key; until then
it is set aside.

When no unit is found, or a unit has used its repair attempts, a *judge* (one model call with the
evidence, in the `judge` role) decides, among the units changed in this run in the SDD and its
upstream SDDs: repair a unit with a hint, block a unit with a question, or block the SDD for an
environment cause. A reply that names no unit and no environment blocks the SDD too, and an
unreadable reply is asked again once, then blocks the SDD.

A repair session sees every unit's current code and the failure output. It may run the SDD's
Bootstrap and the failing commands, narrowed to the failing tests, to check its fix; it never runs
the whole suite and never edits a pre-written test. A repair that reports a question, or a cause in
the environment, blocks the SDD with it. When every repair of a cycle has landed, the SDD is tested
again. A repair of a unit of an upstream SDD stops the running passes of that SDD and of the SDDs
downstream of it, and they are tested again, upstream first.

Budgets bound the loop: `run.repair_attempts` (3) repairs per unit per run, after which the judge
chooses between one more repair and a question, and `run.repair_cycles` (5) test passes per SDD per
run after its first, after which the SDD is blocked. A cycle whose repairs changed nothing also
blocks the SDD.

## Publish

An SDD is published once its current test key has a pass, made in this run or recorded earlier,
and each SDD it depends on has been published in this run or needed nothing. SDDs are published
upstream first, one at a time. Publishing is one commit on the tip of mainline, holding the SDD's
owned files that differ between the run's base and the work branch (additions, edits and
deletions) and its `state.json`, with a `Vitrify-Run: <job>` trailer:

```text
vitrify: publish calc — generated U-002, U-003; repaired U-003
```

With an `origin` remote that the run could fetch mainline from at its start, the commit is pushed,
never forced; otherwise mainline is moved locally by a compare-and-swap. When mainline moved during
the run, the commit is rebuilt on the new tip if the new commits touched nothing this SDD reads; if
they changed its spec or an input, mainline is merged into the work branch and the SDD is tested
again first; if they changed a file this run generated, or the merge conflicts, the SDD is blocked
and the paths named. Five lost races in a row block it as `mainline keeps moving`.

Your mainline only ever moves to tested states. Code that has not passed stays on the work branch.

A question a session or the judge raised is appended to the SDD's `decisions.md` as the next free
`Q-###` and published even when its SDD's code is not (`vitrify: publish web — asked Q-012`). An
SDD whose Test skips the missing code can publish without its blocked unit; the run still ends
`Blocked.`, and its report names the unit.

When your checkout has mainline checked out, its files follow each publish. A local change in the
way is left as it is, and the run says so in a `note` line of its report; the next publish, or
the next run's end, tries again.

## The end, and resuming

The run ends when nothing is in a session or a test pass and nothing is due. It prints the report,
keeps it in `.vitrify/runs/<job>/report.txt`, and exits 0 for `Complete.` (every SDD published or
needing nothing, and no unit blocked) or 2 for `Blocked.` (some SDD or unit is blocked; the rest
are published). A run stopped by an error ends `Failed.` and exits 1, its cause on the last line of
stderr. After `Complete.` the work branch is deleted; after `Blocked.` it is kept.

A primary checkout that has mainline checked out follows each publish. A local change in the way
leaves it behind: the publish's event line ends with the warning, and the report has a `note` line.
The next run first catches it up; when something is still in the way and it shows as an uncommitted
file, the run refuses with exit 3 and the same message, `error: the primary checkout still holds
<short>: <paths> in the way → move them aside and run `git read-tree -m -u <from> HEAD`, or run
vitrify again`; otherwise it warns on stderr and goes on.

Ctrl-C, SIGTERM or SIGHUP stops every session and command by process group, keeps the work branch,
writes the run's record and exits 130; a second signal exits at once. A signal the run was started
ignoring stays ignored, so `nohup vitrify run &` outlives its terminal. An interrupted run's report
starts `Interrupted.`, and each SDD it had not finished is `blocked` with the cause `interrupted`.

The next `vitrify run` reuses the work branch: a landed unit whose trace still matches its spec,
and none of whose owned files mainline has changed since, is carried over and gets no session, so
a run after `Blocked.` starts its unrepaired SDDs at testing, not at generation. A run that died
without ending (its record says it is running, and no process holds its lock) shows in
`vitrify status` as dead, with a `kill` command for each of its process groups still alive.

## Why recorded state is trusted

Every record is keyed by content. A unit generated from its current spec, and an SDD that passed
at its current tree, are clean, and nothing about them runs again, whether a minute or a month has
passed. Checking that a record still holds is a hash comparison, never a command. An edit therefore
costs exactly what it reaches: a contract edit regenerates its consumers and re-tests their SDDs
when their code changes, and nothing else. [state.md](state.md) has the details.

## The risks, and what the report tells you

Speed comes from generating everything at once and testing once. That has costs, each watched by a
figure in every report (see [human/run-from-the-shell.md](../human/run-from-the-shell.md) for the
report itself):

- **First sessions run no tests**, so some fail their first test pass, and each such SDD pays a
  repair session and another pass. The `first pass` line shows how often that happens.
- **Sessions see contracts, not each other's code.** An inexact contract shows up as mismatched
  imports and names between units. The `failures` line counts failures *across units*; when that
  number grows, make the contracts more exact.
- **Attribution by path can pick the wrong unit**, wasting a repair. The judge handles the
  ambiguous cases, and the `failures` line counts the repairs that fixed their failure.
- **An undeclared read is invisible.** If an SDD's commands read code of another SDD that
  `depends_on` does not name, or a path that `inputs` leaves out, a change there moves no test key
  and is never tested. No figure can show this. Leave `inputs` out when unsure: then every path
  outside the scope roots counts, and lint notes it.
- **Test checkouts keep ignored files**, so a Build that trusts stale output can pass a tree that
  should fail. Keep the command rules in
  [human/write-an-sdd.md](../human/write-an-sdd.md#commands), and delete a test checkout to start
  it clean (see [reference/troubleshooting.md](../reference/troubleshooting.md)).
- **A harness that cannot forbid commands** lets a generate session run some. Results are
  unaffected, because only the test phase judges, but the session takes longer. The `sessions` line
  counts them.
- **One run per repository.** Two machines building one repository duplicate work; the second
  publisher merges and tests again.
- **Very large changes** queue behind `run.workers`. `vitrify plan` suggests a higher value when
  more units need code than can run at once.
