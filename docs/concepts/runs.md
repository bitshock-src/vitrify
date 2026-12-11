# Runs: generate, test, repair, publish

For anyone who starts runs or reads their reports, from the shell or through an agent. This page
explains what `vitrify run` does with committed specs, and why it can be trusted to skip work.

## The shape of a run

```text
                                           ┌────────── its fix lands ──────────┐
                                           ▼                                   │
 needs code ──► generate ──► lands ──► test pass ──► fail ──► repair session ──┘
                                           │          │       (one per SDD)
                                           │          └──► --handoff, or its budget spent:
                                           │               blocked, with a handoff bundle
                                           └──► pass ──► publish (with upstream SDDs) ──► mainline
```

The three phases run per SDD, not in lockstep across the repository: an SDD is tested as soon as
its own code and its upstream SDDs' code has landed, and gets its repair session as soon as its
results are in, while other SDDs are still generating.

## Start

A run builds the commit at the head of your mainline branch: the `mainline` setting, or else the
branch your checkout has checked out. Before the first session it:

1. takes the repository's run lock, `.vitrify/run.lock`, so only one run builds a repository at a
   time (`vitrify repair`, `vitrify edit` and `vitrify land` are refused while it is held);
2. refuses when a file under an SDD directory has uncommitted changes, because it builds commits
   (`vitrify plan` shows the effect of uncommitted edits instead);
3. reads every SDD at the mainline head, refusing when one is not at schema 4.0, when a
   `state.json` cannot be read (one an older vitrify wrote included), or when none is Active, and
   lints them. A cycle among SDDs refuses the whole run; any other lint error blocks its SDD and
   the SDDs downstream of it, and the rest go on;
4. takes the harness from the probe record that `vitrify init` and `vitrify probe` keep: the
   `harness.preferred` setting, else the first of `claude`, `codex` and `opencode` recorded as
   working;
5. prints its header (the job id, mainline and its remote, the harness, the mode, `repair` or
   `handoff`, the worker and job counts, each role's model, effort, brief variant and tools, and
   `Watch: vitrify status --follow`) and its plan, then starts sessions.

A refusal exits 3 with `error: <cause> → <fix>`. Before it, the run catches a primary checkout
left behind by an earlier publish up to mainline; when something is still in the way and it shows
as an uncommitted file, that is a refusal too (see [The end, and resuming](#the-end-and-resuming)).
None of this runs an SDD command, so the first
session starts within seconds. When there is nothing to do, the run prints `Complete.` after its
plan and exits 0 at once.

## Phase 1: generate

Every unit that needs code gets a session as soon as a worker slot is free (`run.workers`, 20 by
default; a repair session waiting for a slot goes first). Each session runs in its own worktree
from a pool outside your repository, checked out at the work branch's head, so the units that
landed before it started are on disk. Its prompt holds the unit's whole reading set, the paths it
owns, the paths of the pre-written tests its rows name, and the path of the SDD's TDD, to read
when a reason matters to a choice. When a unit is being regenerated, the prompt also shows what
changed in its spec after its code was written, so a session whose unit needs no change sees that
at once. It also shows the notes of the SDD and its upstream SDDs: what earlier sessions of the run
noted, decided and found wrong.

A generate session writes only its owned paths, and never runs git: landing owns the work branch.
Its spec binds it at the boundaries (the global region, the contracts it consumes, its
Requirements, Constraints and rows, and the pre-written tests); inside its unit, it decides what
the spec leaves open (see [specs.md](specs.md#why-specs-must-be-decision-complete)).

**Checking its own work.** A session whose role has the `check` tool checks its work before it
reports, through `vitrify check`, which reaches the run that started it:

- `vitrify check` previews the landing (the paths that will land, and those that will be dropped
  and why), then runs the SDD's `check` command, when it has one, on the unit's owned files;
- `vitrify check <label>` runs one of the SDD's commands (`bootstrap`, `build`, `lint`, `test`) or
  one of the unit's rows (`U-003.1`, its first);
- `vitrify check -- <command>` runs a narrowed command, such as one test file.

Each check holds a token of the run's command pool, `run.jobs`, like a test step, and is cut off at
`run.check_seconds` (90 by default). A command whose last run on this machine took longer is
refused, since the test phase runs it after landing; the run keeps those durations in
`.vitrify/durations.json` (see [state.md](state.md#durations)). A command that runs git is refused.
Checks are advice: only the test phase decides whether code passes. The prompt lists what the
session may run, with each command's last duration, and which producers of the contracts it
consumes have landed. A role with a whole shell gets the same checks, and runs `vitrify check` from
it. A role with neither runs nothing, and the test phase alone checks its code. Codex cannot
confine a shell to `vitrify check`, so its generate role has no shell; and a role gets the check
tool in a run only where `vitrify probe` recorded it working (see
[reference/harnesses.md](../reference/harnesses.md)).

**The report.** A session ends with a one-line report: `done`, or `blocked` for exactly one
reason: every question it has about the spec, a cause in the machine (a tool, service, network or
credentials), or a fix that lies in a path it may not change. Whatever the outcome, the report also
lists the choices the session made where the spec left them open, the problems it met, and notes
for whoever comes next. The run keeps every report: in `events.jsonl`, in the SDD's notes log that
later prompts show, and in the report's `reported` line. A session with the `check` tool can also
leave a note at any point, with `vitrify note "<text>"`.

**Landing.** When a session ends `done`, the files its unit owns are committed onto the *work
branch*, `refs/vitrify/work`, which holds mainline plus every landed, unpublished change, together
with the unit's trace in the work branch's `state.json`. Anything else the session wrote (another
unit's files, spec files, pre-written tests, `unmanaged` paths) is dropped, recorded, and told to
the unit's next session. Landing takes milliseconds and touches no checkout.

**No time limit.** A session takes the time its unit needs. It is stopped only when its output
stays silent for `run.stall_seconds` (300 by default), or for 600 seconds more once its stream
holds a result, since Claude Code ends a turn while a command it moved to the background still
runs. `vitrify status` shows how long each session's output has been quiet. There is no spend
ceiling either: vitrify cannot tell a stuck session from a hard one, so it bounds its own loops
instead, with one retry per session and `run.repair_cycles` repairs per SDD. The report's last
line has the run's cost when the harness reports one.

**When a session fails.** A session that ends without landing keeps its work, under
`refs/vitrify/partial/<slug>/<U-###>` (or `refs/vitrify/partial/<slug>/repair` for a repair of a
whole SDD), and the next session of the same unit or SDD, in this run or the next, starts from it
(see [state.md](state.md#kept-work)). A session that ends without a readable
report, crashes or is stopped for silence is tried once more, and the retry is told why the last
attempt ended; a second failure blocks the unit with its log path. A rate limit or an overloaded
service counts as no attempt: the unit waits 30 seconds, doubling with each in a row up to 15
minutes, then goes again. A unit blocked with questions waits, with no session, until they are
answered. When the first three sessions of a run all end without a report within 60 seconds of
starting, rate limits aside, the harness itself is broken (an expired sign-in, say), and the run
stops with `error: the harness fails: <its last error line> → vitrify probe`.

## Phase 2: test

An SDD is tested once it needs testing, no unit of it or of its upstream SDDs is waiting for a
session or in one, and no upstream SDD is blocked. An SDD with a unit that has no code because its
sessions failed, or because a session named a cause in the machine or a fix outside its owned
paths, is not tested, since its failures would only blame the unit's neighbours: it is blocked,
naming the unit (`U-003 has no code: session failed twice: …`). A unit parked on a question does
not hold its SDD back (see [Publish](#publish)).

A *test pass* runs in the SDD's own test checkout, `test-<slug>`, reset to the head of the work
branch. The checkout persists across passes and runs and keeps its ignored files, so environments
and build output carry over:

1. Bootstrap, then Build. A failing Bootstrap ends the pass, since nothing runs without the
   environment. A failing Build runs Lint, whose output often names the cause, and then ends the
   pass: Test and the rows need what Build makes.
2. Lint, then Test, the whole suite, one after the other.
3. Beside them, the Verification rows of every *dirty* unit (one whose spec, code or tests
   changed), each distinct command once, side by side. With `test: none`, every row runs. A
   blocked unit's rows do not run: it has no code to check.

A failure from Lint on does not end the pass, so one pass collects every failure. Each command
holds one token of the run's command pool, `run.jobs` (0, the default, is one per core), which
sessions' checks share, and the highest-priority SDD is served first. A row that failed while other
commands ran is run once more, alone, after the rest; if it then passes, it passes, and the report
names it flaky. Each step's duration is written to `.vitrify/durations.json`, for the sessions'
checks. The SDD's `check` command never runs in a test pass.

A tree that passed is never tested again: an SDD needs testing only when its test key, a hash of
everything its pass reads, differs from the key of its last passing pass. A regenerated unit whose
session changed no code therefore leaves its SDD's record standing. See [state.md](state.md).

## Phase 3: repair, or hand off

A failing pass is acted on only once every upstream SDD has passed at its current key, since an
upstream failure explains many downstream ones; until then it is set aside. A pass whose tree a
landing has changed since is not acted on: the SDD is tested again.

**Leads.** The run first places each failing step on units, by rules, not by a model, and only
within the SDD and its upstream SDDs, whose code its commands read:

- a failing row points to the units whose Verification tables list it;
- a failing command points to the owners of the files its output names, and a failing pre-written
  test to the units whose rows name it;
- of those, the units whose code changed in this run are kept when there are any.

A file name that matches, by its tail, owned paths of more than one SDD of that scope (`uv.lock`,
say) points nowhere, and a step nothing points to is *unplaced*. What attribution finds is a lead,
never a verdict: it starts no work, and an unplaced failure is still repaired. Every failure is
counted in the report's `failures` line, whatever happens next.

**One repair session per failing SDD.** In a plain run, the SDD then gets one repair session, which
reads the whole failure:

- its prompt holds each failing step with its command, exit status, duration and output; the
  leads; the units in scope, every unit of the SDD and of its upstream SDDs, with their owned paths
  and the paths of their reading sets; the SDD's TDD; its place in the budget ("repair session 2 of
  5 for this SDD in this run"); the notes; and every earlier session of the run on those units,
  generate and repair, with its report and the diff it landed;
- it may change any path a unit in scope owns, generated tests included. It never edits a
  pre-written test, and never skips, weakens or deletes a test to make a failure pass;
- with the `check` tool, it checks its fix: the failing commands, narrowed to the failing tests
  where it can, and the whole Test command when its last run is under the cap.

Several failing SDDs get their repair sessions at once, within `run.workers`, ahead of generate
sessions waiting for a slot.

**Its landing** is one commit on the work branch, such as
`vitrify: repair calc (U-003, payments:U-001)`. It holds every changed path a unit in scope owns,
with each such unit's current trace, since a repair meets the current spec; other paths are
dropped. A path that another landing changed on the work branch since the session started is a
*conflict* and does not land either, so one landing never overwrites another; the next session
hears of both. The landing reopens every SDD whose files it changed, and every SDD downstream of
those: a running pass of them is cancelled, and one already published or clean is tested and
published again, upstream first. The failing SDD is tested again, which closes one *repair cycle*.

| The repair session | The run |
|---|---|
| reports `done`, and its fix landed | tests the SDD again |
| reports `done`, and changed nothing | blocks the SDD, `repairs changed nothing: …`, unless another landing changed what it tests meanwhile, which tests it again |
| stops with questions | appends each to the `decisions.md` of the SDD whose unit it names, parks those units, and blocks the SDD on them |
| stops for a cause in the machine | blocks the SDD with the cause |
| stops because the fix lies outside its scope | blocks the SDD, `the fix lies outside what a repair may change: …`, with no question |
| ends without a readable report, or is stopped for silence | tries once more, telling the retry why, from the work kept; a second failure blocks the SDD with its log |

**The budget.** `run.repair_cycles` (5) bounds the loop: an SDD gets at most that many repair
cycles per run, and a failing pass after them blocks it with
`repair budget spent after 6 test passes: …`. A rate limit costs no cycle: the session backs off,
as in Phase 1.

**Handing off.** With `vitrify run --handoff`, a failing pass, once acted on, gets no repair
session: its leads are found and its failures counted, and the SDD is blocked at once with
`handed off: <failing steps>`. Every other SDD goes on, and the run ends `Blocked.` (exit 2). This
mode suits a run that an agent or a person attends, who can direct a fix better than another
session can, and the agent's run brief starts runs this way. A plain run suits a run nobody
watches.

**The handoff bundle.** Every SDD that ends blocked with a failing pass, in either mode, gets a
bundle: `.vitrify/runs/<job>/handoff/<slug>.md`, and the same as JSON in `<slug>.json`. It holds
the cause; the failing pass and its commit on the work branch; each failing step with its command,
exit status, duration, log, output tail and a command that reproduces it in the SDD's test
checkout, which stays at the failing commit until the SDD's next pass; the leads; the units in
scope; every session of those units in the run, with its report and the diff it landed; the work
kept from sessions that stopped; the SDD's notes and questions; and what can be done next. The
report's line for the SDD ends with its leads and the bundle's path, and `vitrify status` names
the bundle too.

**After a handoff**, between runs, whoever attends the run reads the bundle and then:

- fixes the code, when the fix meets the spec. `vitrify edit` makes the edit worktree at the work
  branch's head and prints its path. After the fix, checked with the SDD's own commands in that
  worktree, `vitrify land -m "<why>"` lands it on the work branch as one commit,
  `vitrify: hand fix calc:U-003`, with the current trace of each unit it touches. Every changed
  path must be owned by a unit of an Active SDD, and a path another landing changed since
  `vitrify edit` refuses the landing;
- or delegates. `vitrify repair <slug>` runs a repair session over the SDD's whole failure, read
  from its newest bundle, and `vitrify repair <slug>:<U-###>` one over a single unit, each with an
  optional `--hint`, several targets side by side. Each session lands as a run's repair does;
  `vitrify repair` prints the reports, and neither tests nor publishes;
- or changes the spec, when the spec is wrong, through `vitrify brief change`; or takes the failure
  to the human, when it needs a decision, a change to a pre-written test, or the machine.

Then `vitrify run --handoff` again: what landed is carried over (see
[The end, and resuming](#the-end-and-resuming)), so only what changed is generated or tested.
Never rescue a run by cutting features, simplifying the spec, or weakening a test or a check:
scope and checks are design decisions, which are the human's. See
[human/fix-a-blocked-run.md](../human/fix-a-blocked-run.md) and
[agentic/build.md](../agentic/build.md).

## Publish

An SDD is published once its current test key has a pass, made in this run or recorded earlier,
and each SDD it depends on has been published in this run or needed nothing. SDDs are published
upstream first, one at a time. Publishing is one commit on the tip of mainline, holding the SDD's
owned files that differ between the run's base and the work branch (additions, edits and
deletions) and its `state.json`, with a `Vitrify-Run: <job>` trailer:

```text
vitrify: publish calc — generated U-002, U-003; repaired U-003
```

A unit fixed by hand with `vitrify land` before the run adds the clause `fixed by hand U-004`.

With an `origin` remote that the run could fetch mainline from at its start, the commit is pushed,
never forced; otherwise mainline is moved locally by a compare-and-swap. When mainline moved during
the run, the commit is rebuilt on the new tip if the new commits touched nothing this SDD reads; if
they changed its spec or an input, mainline is merged into the work branch and the SDD is tested
again first; if they changed a file this run generated, or the merge conflicts, the SDD is blocked
and the paths named. Five lost races in a row block it as `mainline keeps moving`.

Your mainline only ever moves to tested states. Code that has not passed stays on the work branch.

Each question a session raised is appended to the `decisions.md` of the SDD whose unit it names,
as the next free `Q-###`, after every byte already there, and published even when its SDD's code
is not (`vitrify: publish web — asked Q-012, Q-013`). An SDD whose Test skips the missing code can
publish without its blocked unit; the run still ends `Blocked.`, and its report names the unit.

When your checkout has mainline checked out, its files follow each publish. A local change in the
way is left as it is, and the run says so in a `note` line of its report; the next publish, or
the next run's end, tries again.

## The end, and resuming

The run ends when nothing is in a session or a test pass and nothing is due. It prints the report,
keeps it in `.vitrify/runs/<job>/report.txt`, and exits 0 for `Complete.` (every SDD published or
needing nothing, and no unit blocked) or 2 for `Blocked.` (some SDD or unit is blocked or handed
off; the rest are published). A run stopped by an error ends `Failed.` and exits 1, its cause on
the last line of stderr. After `Complete.` the work branch is deleted; after any other end it is
kept, and the report's `work` line names its head (`work   refs/vitrify/work at c3d4e5f (kept)`).

A primary checkout that has mainline checked out follows each publish. A local change in the way
leaves it behind: the publish's event line ends with the warning, and the report has a `note` line.
The next run first catches it up; when something is still in the way and it shows as an uncommitted
file, the run refuses with exit 3 and the same message, `error: the primary checkout still holds
<short>: <paths> in the way → move them aside and run `git read-tree -m -u <from> HEAD`, or run
vitrify again`; otherwise it warns on stderr and goes on.

Ctrl-C, SIGTERM or SIGHUP stops every session and command by process group, keeps the work branch
and each session's work so far, writes the run's record and exits 130; a second signal exits at
once. A signal the run was started ignoring stays ignored, so `nohup vitrify run &` outlives its
terminal. An interrupted run's report starts `Interrupted.`, and each SDD it had not finished is
`blocked` with the cause `interrupted`.

The next `vitrify run` reuses the work branch: a unit whose trace there still matches its spec,
and none of whose owned files mainline has changed since, is carried over with its code and gets
no session. That includes code a repair, `vitrify repair` or a hand fix changed after the unit was
generated, so a run after `Blocked.` starts its blocked SDDs at testing, not at generation, and
tests what was fixed between runs. A unit whose session was cut off starts from its kept work. A
run that died without ending (its record says it is running, and no process holds its lock) shows
in `vitrify status` as dead, with a `kill` command for each of its process groups still alive.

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

- **Sessions check their work, but the test phase decides.** A session's checks are capped, may
  run before the units they need have landed, and decide nothing, so some SDDs fail their first
  test pass and pay a repair session and another pass. The `first pass` line shows how often that
  happens. When it is low, raise the generate role's effort first, or its model, before making
  contracts more exact or splitting units: it is the cheapest lever. The `roles` line records the
  model, effort and brief variant each role ran with, so runs can be compared; both are settings
  (see [reference/configuration.md](../reference/configuration.md)).
- **Sessions write from contracts, mostly not from each other's code.** A session can read the
  units that landed before it started, but most of its siblings are written beside it. An inexact
  contract shows up as mismatched imports and names between units. The `failures` line counts
  failures *across units*; when that number grows, make the contracts more exact.
- **Attribution only leads.** Placing a failure by the paths and rows it names can point at the
  wrong unit, or at none. A lead decides nothing: the SDD's one repair session reads the whole
  failure and may change any unit in its scope, so a wrong lead costs it some reading, not a wasted
  repair or a question. The `failures` line says how many failures were placed by path and how
  many were unplaced, and counts the repairs that fixed their failure.
- **An undeclared read is invisible.** If an SDD's commands read code of another SDD that
  `depends_on` does not name, or a path that `inputs` leaves out, a change there moves no test key
  and is never tested. No figure can show this. Leave `inputs` out when unsure: then every path
  outside the scope roots counts, and lint notes it.
- **Test checkouts keep ignored files**, so a Build that trusts stale output can pass a tree that
  should fail. Keep the command rules in
  [human/write-an-sdd.md](../human/write-an-sdd.md#commands), and delete a test checkout to start
  it clean (see [reference/troubleshooting.md](../reference/troubleshooting.md)).
- **Commands are counted, not judged.** The `sessions` line counts the checks sessions ran, those
  refused because their last run took longer than `run.check_seconds`, those cut off at it, and the
  commands sessions ran outside `vitrify check`. Under Claude Code no command outside the tool can
  run; where a role has an unconfined shell, as Codex's repair role does, the count measures the
  bypass. Neither changes a result, because only the test phase judges. Many refused or cut-off
  checks mean the SDD's commands are too slow to run inside a session, and a fast `check` command
  gives sessions one they can run.
- **One run per repository.** Two machines building one repository duplicate work; the second
  publisher merges and tests again.
- **Very large changes** queue behind `run.workers`. `vitrify plan` suggests a higher value when
  more units need code than can run at once.
