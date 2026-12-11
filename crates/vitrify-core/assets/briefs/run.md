# Run — start, watch and finish a `vitrify run`

`vitrify run` generates every unit that needs code, tests each SDD once its code has landed, and publishes each SDD that passes to mainline. A failing SDD either gets repair sessions that read its whole failure, or, with `--handoff`, comes to you with a bundle that holds what you need to fix or delegate it. You start the run where it survives, wait for it without spending turns, read its report, and act on each blocker.

Use when: committed specs are ready to build, or a run the human started needs watching or finishing.
Not for: writing or changing specs (`vitrify brief author`, `vitrify brief change`).

Machine setup is the human's: an error or a fix that names `vitrify init` or `vitrify probe` goes back to them with its message, since those commands sign in, install and probe on their machine. Never run either.

## 1. Plan

Run `vitrify plan`: the units to generate and why, the SDDs to test and why, blocked units, and the harness. An `uncommitted:` line means the run, which builds the mainline head, refuses those spec files: commit them as `vitrify brief change` says, or leave them out. A lint error blocks its SDD and those downstream, and the rest build: fix it first through `vitrify brief change` unless the human wants the rest now. With nothing to do, the run prints `Complete.` and exits 0.

## 2. Start it in the background

Start runs with `vitrify run --handoff`: a failing SDD is then handed to you at once, with its bundle, instead of spending repair sessions you could direct better. A plain `vitrify run` repairs each failing SDD itself, up to {{run.repair_cycles}} repair sessions, and suits a run nobody watches.

Never in the foreground: a run outlasts every tool's time limit, and a tool that kills it stops it. In Claude Code, the Bash tool with `run_in_background: true`; you are notified when it exits. In Codex, a background terminal; in OpenCode, a background shell call. With no background mode, ask the human to run it in their own terminal. Then wait as step 3 says.

The run first prints its header and the plan. Keep its job id, `run-<UTC>-p<pid>`: the run's records are in `.vitrify/runs/<job>/`.

A run that refuses exits 3 at once with `error: <cause> → <fix>`. A run in progress: watch it, since a second would race it for the work branch. A primary checkout left behind with paths in the way, no working harness, or a machine not set up: the human. Anything else: act as its `→` says; a setting goes to the human.

When your session ends, the harness may stop its background commands. The run then stops cleanly, and the next run resumes it: tell the human.

## 3. Wait without spending turns

Every check costs a turn that sends the whole conversation again. Check rarely:

1. You started it with a notifying background call: wait for the notification.
2. Otherwise, run `vitrify status --follow` in the background. It exits when the run ends, with the run's own exit status, or with 1 when the run died.
3. Where neither notifies, run `vitrify status` once every 270 seconds, no more often: that is just under the 5-minute prompt-cache lifetime most harnesses keep, so each check reuses the cached conversation. Use your harness's own lifetime when you know it. Never poll in a loop or sleep in the foreground.

Commit no spec change while the run goes: it builds the commit it started from, and a later one is merged at publish, its SDDs tested again first.

## 4. Read the report

Exit 0 is `Complete.`: every SDD is published, or needed nothing. 2 is `Blocked.`: some SDDs or units are blocked or handed off, and every other SDD is published. 3: refused (step 2). 130 is `Interrupted.`: the next run resumes. 1 is `Failed.`, its cause on the last line of stderr; `the harness fails: … → vitrify probe` goes to the human.

`vitrify status` prints the report after the run ends; it is also in `.vitrify/runs/<job>/report.txt`:

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · 1 test pass
  web    blocked    handed off: row `pytest tests/test_refund.py` · leads U-004 · .vitrify/runs/run-20261210T101500Z-p4242/handoff/web.md
  note   calc U-002 problem: tests/test_cli.py imports calc.cli, which no unit owns
  work   refs/vitrify/work at c3d4e5f (kept)
first pass  1 of 2 tested SDDs passed their first test pass · 4 of 4 generated units needed no repair
failures    1: 1 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 0 of 0
sessions    4: 4 generate, 0 repair · checks 12 (0 refused, 1 capped) · commands outside vitrify check 0
reported    problems 1 · decisions 7 · questions 0
roles       generate opus/medium lean · repair opus/high lean
9m40s · generate 2m10s · test 6m50s · 0 repair cycles · $1.84
```

A `note` line is a blocked unit of an SDD published anyway, or a problem a session reported; a question is in its SDD's `decisions.md`. A `flaky` line is a row that failed beside others and passed alone: tell the human, and make it hermetic through `vitrify brief change`. Relay to the human the first line, each SDD's and note's line, and the `first pass`, `failures` and `sessions` figures: they need the verdict, what each SDD did, and how well specs and sessions are doing. Report success only on `Complete.`.

## 5. Act on each blocker

A handed-off SDD, or one whose repairs ran out or changed nothing, has a bundle, `.vitrify/runs/<job>/handoff/<slug>.md`: each failing step with its log and a command that reproduces it, the leads, the units in scope, every session of the run in that scope with its report and diff, the kept work, and the notes. Read it, then:

- The code is wrong, and its fix meets the spec: fix it yourself, or delegate.
  - Yourself: `vitrify edit` prints the edit worktree's path, at the work branch's head. Make the fix there, check it with the SDD's own commands in that worktree, then `vitrify land -m "<why>"`. A fix that changes a contract or a requirement goes through `vitrify brief change` instead.
  - Delegate: `vitrify repair <slug>` for the whole failure, `vitrify repair <slug>:<U-###>` for one unit, each with `--hint "<what you found>"`. Several targets run side by side, for independent failures. Relay the questions their reports print.
- The spec is wrong (an inexact contract, a contradiction, a wrong row): `vitrify brief change`.
- It needs a decision, a change to a pre-written test, or something on the machine: the human.

Then run `vitrify run --handoff` again: it reuses the landed work, so only what changed is generated or tested. A failure that survives {{run.repair_cycles}} such rounds goes to the human with what was tried: each round costs a test pass, and a failure that outlasts them usually needs a decision.

When first-pass rates are low, propose raising the generate effort, or the model, before making contracts more exact or splitting units: it is the cheapest lever, and the `roles` line shows what each role ran with. They are settings, so the human decides.

Never rescue a run by cutting features, simplifying the spec, or weakening a test or a check. Scope and checks are design decisions, which are the human's. A failure you cannot fix within the existing spec goes to the human with what was tried, however close the run is to `Complete.`.

| Other causes | Act |
|---|---|
| `U-### asks Q-###: "…"` | the question to the human; the answer through `vitrify brief change` |
| `lint [L#] …`, `depends on <slug>, which has lint errors` | fix it as `vitrify lint` says, through `vitrify brief change` |
| `upstream <slug> is blocked` | act on the upstream SDD; this one follows it |
| `U-### has no code: …` | the unit's sessions failed, so its SDD was not tested: act on the cause |
| a cause in the machine, `its test checkout cannot be used: …` | the human |
| `the fix lies outside what a repair may change: …` | the path it names: a pre-written test or a spec through `vitrify brief change`, an input outside every scope root on mainline |
| `session failed twice: … · log <path>` | read the log: a sign-in or harness failure goes to the human; a session stopped for silence ({{run.stall_seconds}} seconds without output) hung, and its work was kept |
| `mainline changed generated files: …`, `mainline conflicts with the work branch: …` | the human decides which version stands; then run again |
| `mainline keeps moving`, `interrupted`, `the run stopped` | run again once mainline is quiet: it resumes |

A warning that the primary checkout still holds an older commit, because a local change was in the way, goes to the human: their change is untouched.

## 6. Stop, resume, dead runs

- Stop the run itself, never its sessions: Ctrl-C in its terminal, or `kill -INT <pid>` with the pid from the job id. It stops every session and command, keeps their work, and exits 130.
- Resume with `vitrify run --handoff`.
- A run that died shows in `vitrify status` with a `kill` command for each of its process groups still alive. Run them, then start again.

Never fix code, `vitrify edit` or `vitrify land` while a run is going: the run owns the work branch until it ends. Never edit `state.json`: the run and `vitrify land` write it, with the traces that decide what regenerates.

What stays with the human: every question and decision; causes in the machine; machine setup (`vitrify init`, `vitrify probe`); settings, such as `run.workers` or a role's effort; mainline edits that clash with the run.
