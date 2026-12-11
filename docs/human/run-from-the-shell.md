# Running from the shell

For people who start `vitrify run` themselves: in a terminal, in the background, or on a machine
they leave running. This page covers starting, watching, stopping and resuming a run, and reading
its report. What happens inside a run is in [concepts/runs.md](../concepts/runs.md).

## Before you start

```sh
vitrify lint
vitrify plan
```

`vitrify plan` shows what the run would do, from your working tree. A run builds the commit at the
head of your mainline branch, so commit your spec first: the run refuses when a file under an SDD
directory has uncommitted changes, and `plan` lists them on its `uncommitted:` line.

Mainline is the `mainline` setting, or, when it is empty, the branch your primary checkout has
checked out; with neither (a detached checkout and no setting) the run refuses. With an `origin`
remote whose mainline branch the run can fetch, each publish is pushed to it, never forced, and
the header says `mainline <branch> on origin`. Without one, or when the fetch fails, the branch is
moved locally, after a warning when there is an `origin`.

## In the foreground

```sh
vitrify run
```

The run prints its header (the job id, mainline and remote, the harness, the mode, the worker and
job counts, a `Roles:` line with each role's model, effort and brief, and a `Watch:` line naming
`vitrify status --follow`), then the plan. In a terminal it then prints one line per event, each
with its UTC time: sessions dispatched, the checks they ran, sessions ended and landed, test steps,
test passes started and finished, failures attributed, blocks, publishes. It ends with the report:

```text
run-20261127T101500Z-p4242 · mainline main · harness claude · mode repair · 20 workers · 8 jobs
Roles: generate opus/medium lean · repair opus/high lean
Watch: vitrify status --follow
1 SDD · generate 4 units · test 1 SDD · 0 blocked · harness claude
  calc   generate U-001 (new), U-002 (new), U-003 (new), U-004 (new)
         test: never tested
10:15:01 dispatched calc:U-001 generate 1
…
10:17:12 session-ended calc:U-001 generate 1 done
10:17:12 landed calc:U-001 generate 1 · 1 file
10:17:40 test-started calc pass 1
10:17:41 step calc pass 1 build ok · exit 0 · 1s
…
10:17:44 test-finished calc pass 1 passed (first pass) · 4s
10:17:45 published calc 3e9f2a1 · 1 test pass
Complete.
…
```

The job count is `run.jobs` resolved: its default, 0, prints as the number of cores.

The job id has the form `run-<UTC>-p<pid>`, such as `run-20261127T101500Z-p4242`. Everything the
run records is in `.vitrify/runs/<job>/`.

A session has no time limit. Where its role has the check tool, it checks its own work with
`vitrify check` before it reports: what will land, the SDD's `check` command on its files, and the
SDD's commands and rows, each cut off at `run.check_seconds`. Its checks decide nothing: only test
passes do. A session whose output stays
silent for `run.stall_seconds` is stopped, and its work is kept for the next session of its unit.

When there is nothing to do, the run prints its header, the plan and `Complete.`, and exits 0 at
once.

## Repairing or handing off

A plain `vitrify run` repairs: a failing SDD gets one repair session per failing test pass, which
reads the whole failure, may change the code of every unit of the SDD and of its upstream SDDs,
and checks its fix; then the SDD is tested again, up to `run.repair_cycles` repairs. That suits a
run nobody watches.

```sh
vitrify run --handoff
```

`vitrify run --handoff` hands each failing SDD off instead: it is blocked at once with a bundle of
its failure, `.vitrify/runs/<job>/handoff/<slug>.md`, and no repair session runs. Every other SDD
goes on, and the run ends `Blocked.` when anything was handed off. Use it when you will act on
failures yourself: fix the code (`vitrify edit`, then `vitrify land`), delegate it
(`vitrify repair`), or change the spec, then run again. The header says which mode a run is in,
`mode repair` or `mode handoff`. [fix-a-blocked-run.md](fix-a-blocked-run.md) walks through each.

## In the background

A run can take longer than you want to keep a terminal open. Start it so that it outlives the
terminal:

```sh
nohup vitrify run > vitrify-run.log 2>&1 &
```

A signal the run was started ignoring stays ignored, so closing the terminal does not stop it.
Its output is not a terminal, so the log gets the header, the plan and the report but no event
lines. Watch it from anywhere in the repository:

```sh
vitrify status
vitrify status --follow
```

`vitrify status` prints the current or last run once: its job id, mode and state, each SDD's phase
and test passes, the sessions in flight with how long each one's output has been quiet, the
failing steps with their logs, the handoff bundles written so far, and, after the end, the report.
With no run yet it prints `no run yet → vitrify run`. `--follow` prints every event line of the
run, from its start, as it is appended, then the report, and exits with the run's own exit status
(0 `Complete.`, 1 `Failed.`, 2 `Blocked.`, 130 `Interrupted.`), so you can chain on it; it exits 1
when the run died. `--json` prints the snapshot (`run.json`) as JSON, and with `--follow` each
event as a JSON line.

Only one run builds a repository at a time. Starting a second refuses with exit 3:
`error: a run is in progress → vitrify status`.

## Stopping and resuming

Press Ctrl-C, or send SIGTERM or SIGHUP to the run's pid (the number after `-p` in its job id).
The run stops every session and test command, keeps the work it has landed and the work of each
session it stopped, writes its record, and exits 130. A second Ctrl-C exits at once.

To resume:

```sh
vitrify run
```

The next run reuses the work branch. A unit already landed whose spec has not changed, and whose
files mainline has not changed meanwhile, is carried over with no session, and so is code a repair
or a hand fix changed there. A session that was stopped kept its work in
`refs/vitrify/partial/<slug>/<U-###>`, and its unit's next session starts from it. So stopping
throws no code away: it costs the test passes that were in flight.

If the machine crashed or the run was killed with SIGKILL, the run is dead: its lock is free but
its record says it was running. `vitrify status` reports it (`<job> is dead: its record says it was
running, but no process holds its lock → vitrify run starts again from the work branch`) and prints
a `kill -TERM -- -<pgid>` command for each of its process groups still alive; the next
`vitrify run` warns about them too. Run those commands, then `vitrify run`.

## The report

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · repaired 1 · 2 test passes
  api    published  b2c3d4e  1 test pass
  web    blocked    U-004 asks Q-012: "Is a refund in the original currency?" · leads U-004 · .vitrify/runs/run-20261127T101500Z-p4242/handoff/web.md
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
  note   web U-004 problem: tests/test_refund.py gives no currency for a partial refund
  work   refs/vitrify/work at c3d4e5f (kept)
first pass  1 of 3 tested SDDs passed their first test pass · 3 of 4 generated units needed no repair
failures    2: 2 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 1 of 1
sessions    6: 4 generate, 2 repair · checks 12 (2 refused, 1 capped) · commands outside vitrify check 0
reported    problems 1 · decisions 7 · questions 1
roles       generate opus/medium lean · repair opus/high lean
12m05s · generate 2m10s · test 9m10s · 1 repair cycle · $2.61
```

It is also kept in `.vitrify/runs/<job>/report.txt`, and `vitrify status` prints it after the run.

**The first line** is the outcome. `Complete.` (exit 0): every SDD is published or needed nothing,
and no unit is blocked. `Blocked.` (exit 2): some SDD or unit is blocked; every other SDD is
published or needed nothing. A run stopped by a signal (exit 130) prints a report too:
`Interrupted.`, with each unfinished SDD `blocked    interrupted`. A run stopped by an error (exit
1) prints `Failed.`, and its cause is the last line of stderr. The same word is `report.verdict` in
`run.json` and `vitrify status --json`, in lower case.

**One line per SDD.** `published` gives the publish commit and what it took: units generated and
repaired, test passes (a count that is 0 is left out). `clean` means the SDD needed nothing.
`blocked` gives the cause; after a failing test pass it then names the leads, the units the
failure points to, and the SDD's handoff bundle. Here a repair session of `web` asked a question,
appended to `web`'s `decisions.md`. A blocked unit of an SDD that still published, a problem a
session reported, and a primary checkout left as it was get a `note` line each. `work` names the
head of the work branch, which a run that did not complete keeps for the next run and for
`vitrify edit`, `vitrify land` and `vitrify repair`. See [fix-a-blocked-run.md](fix-a-blocked-run.md).

**`flaky`** names a row that failed while other commands ran and passed when run alone. It passed,
but it is not hermetic: give it its own temp directory and ports.

**The figures.** `first pass`: how many tested SDDs passed their first test pass, and how many
generated units needed no repair. `failures`: every failing step the run acted on, handed off or
not; how many were placed on units by the paths and rows they name, and how many on none; how many
crossed units (a sign of an inexact contract); and how many repairs fixed what they were given.
`sessions`: generate and repair sessions; the checks they ran through `vitrify check`, with those
refused (their last run took longer than `run.check_seconds`) and those cut off at that cap; and
the commands sessions ran outside `vitrify check`, which only a role whose shell is not confined to
it can run. `reported`: what sessions' reports held, whatever their outcome: problems with the task
or the machine, the decisions they took where the spec left a choice to the unit, and questions.
`roles`: the model, effort and brief variant each role ran with; when first passes are low,
raising the generate effort is the first thing to try.
[concepts/runs.md](../concepts/runs.md#the-risks-and-what-the-report-tells-you) says what each
figure watches.

**The last line**: wall clock, time spent generating and testing, repair cycles, and the cost the
harness reported, left out when it reported none.

After `Complete.` the work branch is deleted. After `Blocked.` it is kept, and the next run starts
the unrepaired SDDs at testing, not at generation.

## Your checkout during a run

The run never touches your working files except to follow a publish. When your checkout has
mainline checked out, each publish is merged into it; a local change in the way is left as it is,
and the run says so when it happens and in the report. Sessions and test passes run in worktrees
outside your repository, under `~/.vitrify/worktrees/<repo>-<hash>/` (in the vitrify home) unless
`run.worktree_dir` says otherwise.

Do not commit spec changes during a run. It builds the commit it started from. At publish, a later
commit that changed nothing an SDD reads is built on; one that changed the SDD's spec or an input
is merged into the work branch and the SDD is tested again; one that changed a file a unit of this
run generated blocks the SDD. The run owns the work branch until it ends, so `vitrify edit`,
`vitrify land` and `vitrify repair` refuse while it goes.

## The run's records

```text
.vitrify/runs/<job>/
  events.jsonl                    one JSON object per event
  run.json                        the snapshot the status command reads
  report.txt                      the report
  sessions/<slug>-<unit>-<n>.*    each session's prompt, output and errors
  sessions/<slug>-repair-<n>.*    the same, for each repair of an SDD's whole failure
  tests/<slug>/<pass>/<step>.log  each test step's output
  handoff/<slug>.md, .json        the bundle of each SDD blocked after a failing test pass
  notes/<slug>.jsonl              the SDD's notes log: what sessions left for later sessions
```

A step's log is `bootstrap.log`, `build.log`, `lint.log`, `test.log` or `row-<k>.log`, and
`row-<k>-alone.log` for a row run again on its own. The last 20 runs are kept. The first run writes
`.vitrify/.gitignore`, which ignores everything in `.vitrify/` but a repository's `config.toml`, so
the records are never committed. The formats are in
[reference/formats.md](../reference/formats.md).

## Settings that shape a run

| Setting | Default | Raise or lower it when |
|---|---|---|
| `run.workers` | 20 | more units need code than can run at once; `vitrify plan` suggests it |
| `run.jobs` | 0 (one per core) | test commands overload the machine |
| `run.repair_cycles` | 5 | rarely: an SDD that needs more passes usually has a spec defect |
| `run.stall_seconds` | 300 | sessions are stopped for silence while their own commands still work |
| `run.check_seconds` | 90 | checks sessions need, such as a unit's rows, are refused or cut off on a slow machine; the `checks` figure counts them |

Set them in `~/.vitrify/config.toml`, in a repository's `.vitrify/config.toml`, or for one run as
environment variables, such as `VITRIFY_RUN_WORKERS=8`.
[reference/configuration.md](../reference/configuration.md) has every setting.
