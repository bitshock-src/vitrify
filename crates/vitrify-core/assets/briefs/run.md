# Run — start, watch and finish a `vitrify run`

`vitrify run` generates every unit that needs code, tests each SDD once its code has landed, repairs what fails, and publishes each SDD that passes to mainline. You start it where it survives, wait for it without spending turns, read its report, and act on each blocker.

Use when: committed specs are ready to build, or a run the human started needs watching or finishing.
Not for: writing or changing specs (`vitrify brief author`, `vitrify brief change`).

- **Machine setup is the human's.** An error or a fix that names `vitrify init` or `vitrify probe` goes back to the human with its message. Never run either.
- **The run writes the code.** Never write code a unit owns, or edit `state.json`, while a run is going or to finish one.

## 1. Plan

Run `vitrify plan`. It shows what the run would do: the units to generate and why, the SDDs to test and why, blocked units, and the harness the run will use.

- An `uncommitted:` line: the run builds the mainline head and refuses uncommitted spec files. Commit them as `vitrify brief change` says, or leave them out of this run.
- A lint error blocks its SDD and the SDDs downstream of it, and the rest build. Fix it first through `vitrify brief change` unless the human wants the rest built now.
- Nothing to generate and nothing to test: the run prints `Complete.` and exits 0.

## 2. Start it in the background

Never in the foreground: a run outlasts every tool's time limit, and a tool that kills it stops it.

- **Claude Code**: the Bash tool with `run_in_background: true`, command `vitrify run`. You are notified when it exits; do not read its output while you wait.
- **Codex**: a background terminal running `vitrify run`. Check it as step 3 says, not by reading the terminal in a loop.
- **OpenCode**: a background shell call running `vitrify run`.
- **No background mode**: ask the human to run `vitrify run` in their own terminal, then watch it as step 3 says.

The run first prints its header: the job id (`run-<UTC>-p<pid>`), mainline and remote, the harness, the worker and job counts, a `Watch:` line naming `vitrify status --follow`, and the plan. In a terminal it then prints one line per event; otherwise its output ends with the report. Keep the job id: its records are in `.vitrify/runs/<job>/`.

A run that refuses exits 3 at once with `error: <cause> → <fix>`:

| Cause | Act |
|---|---|
| a run is in progress | watch it (step 3); never start a second |
| uncommitted spec files | commit them (`vitrify brief change`), then start again |
| the primary checkout still holds a commit an earlier publish left behind, with paths in the way | the human: they move the named paths aside and run the `git read-tree` command the message gives; then start again |
| an SDD not at schema 3.0, or no Active SDD | `vitrify brief author` |
| a cycle among SDDs | break it through `vitrify brief change` |
| no working harness, or the machine is not set up | the human: `vitrify probe`, `vitrify init` |
| anything else (a spec file that cannot be read, no mainline branch) | act as its `→` says; a setting goes to the human |

When your session ends, the harness may stop its background commands. The run then stops cleanly, and the next `vitrify run` resumes it: tell the human.

## 3. Wait without spending turns

Every check costs a turn that sends the whole conversation again. Check rarely:

1. You started it with a notifying background call: wait for the notification.
2. Otherwise, run `vitrify status --follow` in the background. It exits when the run ends, with the run's own exit status (0 `Complete.`, 1 `Failed.`, 2 `Blocked.`, 130 `Interrupted.`), or with 1 when the run died.
3. Where neither notifies, run `vitrify status` once every 270 seconds, no more often. Never poll in a loop or sleep in the foreground.

Run `vitrify status` whenever the human asks: each SDD's phase and test pass, the sessions in flight, the failing steps. Do not commit spec changes while the run goes: it builds the commit it started from; a later commit is merged at publish, and an SDD whose inputs or spec it changed is tested again first.

## 4. Read the report

| Exit | Means |
|---|---|
| 0 | `Complete.`: every SDD is published, or needed nothing |
| 2 | `Blocked.`: some SDDs or units are blocked; every other SDD is published |
| 3 | refused before it started (step 2) |
| 130 | `Interrupted.`: stopped by a signal; the next `vitrify run` resumes |
| 1 | `Failed.`: an error, its cause on the last line of stderr, such as a harness that stopped working; `the harness fails: … → vitrify probe` goes to the human |

After the run ends, `vitrify status` prints its report, also kept in `.vitrify/runs/<job>/report.txt`:

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · repaired 1 · 2 test passes
  web    blocked    U-004 asks Q-012: "Is a refund in the original currency?"
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
first pass  1 of 2 tested SDDs passed their first test pass · 2 of 3 generated units needed no repair
failures    1: 1 attributed by path, 0 by the judge · 0 across units · repairs that fixed their failure: 1 of 1
sessions    5: 4 generate, 1 repair · generate sessions that ran commands: 0
12m05s · generate 2m10s · test 9m10s · 1 repair cycle · $2.61
```

A blocked unit of an SDD that was published anyway shows as a `note` line (`note   calc U-006 asks Q-013: "…"`); its question is in that SDD's `decisions.md`. Relay to the human the first line, each SDD's and note's line, and the `first pass`, `failures` and `sessions` figures. Report success only on `Complete.`.

## 5. Act on each blocker

| A blocked line's cause | Act |
|---|---|
| `U-### asks Q-###: "…"` | hand the question to the human; write the answer through `vitrify brief change` |
| `lint [L#] …`, or `depends on <slug>, which has lint errors` | fix it as `vitrify lint` says, through `vitrify brief change` |
| `upstream <slug> is blocked` | act on the upstream SDD; this one follows it |
| `repair budget spent after <n> test passes: …` (the limit is {{run.repair_cycles}} after the first), `repairs changed nothing: …`, `the judge's reply is unreadable`, `the judge found nothing to repair` | read the failing steps' logs, `.vitrify/runs/<job>/tests/<slug>/<pass>/<step>.log`. A spec defect (an inexact contract, a contradiction, a wrong row, a pre-written test that disagrees with the spec) goes through `vitrify brief change`; anything else to the human |
| an environment cause (a tool, service, network or credentials the commands need), or `its test checkout cannot be used: …` | the human |
| `session failed twice: … · log <path>` | read the log. A sign-in or harness failure goes to the human (`vitrify probe`); a session that timed out after {{run.session_timeout_minutes}} minutes means a unit too large: split it through `vitrify brief change` |
| `mainline changed generated files: <paths>`, `mainline conflicts with the work branch: <paths>` | the human decides which version stands; then run again |
| `mainline keeps moving` | run again once mainline is quiet |
| `interrupted`, `the run stopped` | run again: it resumes |

A `flaky` line is not a blocker: the row failed beside other commands and passed alone. Tell the human, and make the row hermetic through `vitrify brief change`. When the run warns that the primary checkout still holds an older commit because a local change was in the way, tell the human: their change is untouched, and the message names the paths to move aside.

After the fixes: one commit, then `vitrify run` again. It reuses the landed work: units whose spec did not change are not generated again, and their SDDs start at testing.

## 6. Stop, resume, dead runs

- Stop the run itself, never its sessions: Ctrl-C in its terminal, or `kill -INT <pid>` with the pid from the job id. It stops every session and command, keeps its work, and exits 130.
- Resume with `vitrify run`.
- A run that died shows in `vitrify status` with a `kill` command for each of its process groups still alive. Run them, then `vitrify run`.

Hand back to the human: every question; environment causes; machine setup (`vitrify init`, `vitrify probe`); settings such as `run.workers`; mainline edits that clash with the run.

Never: start a run in the foreground; start a second run; write code a unit owns; edit `state.json`; report success before `Complete.`.
