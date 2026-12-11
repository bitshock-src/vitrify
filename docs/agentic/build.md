# Building with an agent

For people who have a coding agent start and watch `vitrify run`. This page says what to ask,
what the agent does while the run goes, what it brings back to you, and how to answer. What a run
does inside is in [../concepts/runs.md](../concepts/runs.md).

## What to ask

> Build the committed specs with vitrify, and tell me how it went. Start with `vitrify brief`.

> A vitrify run is going in this repository. Watch it and tell me when it ends. Start with
> `vitrify brief`.

The agent follows the run procedure from `vitrify brief run`. After authoring or a change, it
usually goes straight on to this one if you asked for a build.

## What the agent does

1. **Plans.** It runs `vitrify plan` first. Uncommitted spec files must be committed before a
   run sees them; a lint error blocks its SDD and those downstream, and the rest build.
2. **Starts the run with `vitrify run --handoff`**, in the background. With `--handoff`, an SDD
   whose test pass fails is stopped at once and handed to the agent with a bundle, instead of
   spending repair sessions the agent can direct better. A plain `vitrify run` instead gives each
   failing SDD one repair session per failing test pass, reading the whole failure, up to
   `run.repair_cycles` (5 by default), then blocks it with its bundle; it suits a run nobody
   watches. The run never goes in the foreground, because it outlasts any tool's time limit. In
   Claude Code it is a background Bash call that notifies the agent when the run exits; in Codex
   and OpenCode, a background terminal or shell call. When the harness has no background mode,
   the agent asks you to run `vitrify run --handoff` in your own terminal.
3. **Waits without spending turns.** Each check sends the whole conversation again, so the agent
   waits for the notification, or runs `vitrify status --follow` in the background, which exits
   when the run does; failing both, it checks `vitrify status` no more than every 270 seconds,
   just under the 5-minute prompt-cache lifetime most harnesses keep, so each check reuses the
   cached conversation.
4. **Reads the report** and acts on each blocker: a handed-off SDD through
   [the handoff loop](#the-handoff-loop), the rest as
   [the blockers table](#blockers-and-what-comes-back-to-you) says.

Two consequences for you:

- **Keep the agent's session open** until the run ends. If the session ends, its harness may stop
  its background commands; the run then stops cleanly, and the next run resumes it.
- **Don't commit spec changes during the run.** A run builds the commit it started from; a later
  commit is merged at publish and its SDDs are tested again.

You can watch from another terminal at any time with `vitrify status`, or follow it to the end
with `vitrify status --follow`.

## When a run refuses

A refusal exits 3 at once with one line, `error: <cause> → <fix>`. The agent handles most:

| Cause | Who acts |
|---|---|
| a run is in progress | the agent watches it instead of starting another |
| uncommitted spec files | the agent commits them |
| the primary checkout still holds a commit an earlier publish left behind | **you**: move the named paths aside; then the agent runs again |
| an SDD not at schema 4.0, or no Active SDD | the agent, through the change or authoring procedure |
| a cycle among SDDs | the agent breaks it through a change, after asking you how |
| the machine is not set up, or no working harness is recorded | **you**: `vitrify init` or `vitrify probe` |

## The report

The agent relays the first line, each SDD's and note's line, and the `first pass`, `failures` and
`sessions` figures: you need the verdict, what each SDD did, and how well the specs and sessions
are doing.

```text
Blocked.
  calc   published  a1b2c3d  generated 4 · 1 test pass
  web    blocked    handed off: row `pytest tests/test_refund.py` · leads U-004 · .vitrify/runs/run-20261210T101500Z-p4242/handoff/web.md
  note   calc U-002 problem: tests/test_cli.py imports calc.cli, which no unit owns
  work   refs/vitrify/work at c3d4e5f (kept)
first pass  1 of 2 tested SDDs passed their first test pass · 7 of 7 generated units needed no repair
failures    1: 1 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 0 of 0
sessions    7: 7 generate, 0 repair · checks 12 (0 refused, 1 capped) · commands outside vitrify check 0
reported    problems 1 · decisions 7 · questions 0
roles       generate opus/medium lean · repair opus/high lean
14m20s · generate 4m10s · test 9m10s · 0 repair cycles · $2.61
```

- `Complete.` (exit 0): every SDD is published or needed nothing. The agent reports success only
  then.
- `Blocked.` (exit 2): the SDDs marked `published` reached your mainline branch; the others, and
  any unit a `note` line names, wait. A blocked SDD's line ends with its leads, the units its
  failure points to, and the path of its handoff bundle. The `work` line names the work branch the
  run kept, which holds whatever landed and was not published.
- `Interrupted.` (exit 130): a signal stopped the run; the next run resumes.
- `Failed.` (exit 1): an error, with its cause on the last line of the run's stderr, such as a
  harness that stopped working; the agent brings it to you.

A `note` line is a blocked unit of an SDD published anyway, or a problem a session reported. A
`flaky` line is a row that failed beside other commands and passed alone.

The figure lines tell you how well the spec and the sessions served the run:

- **`first pass`**: how many tested SDDs passed their first test pass, and how many generated
  units needed no repair.
- **`failures`**: the failing steps, placed on units by the paths and rows they name, or placed on
  none; how many crossed units (a sign of an inexact contract); and how many repair sessions fixed
  what they were given.
- **`sessions`**: the sessions of each role, the checks they ran through `vitrify check`, with
  those refused because their last run took longer than `run.check_seconds` and those cut off at
  it, and the commands they ran outside `vitrify check`. These are neutral counts: sessions are
  meant to check their own work. A command outside the tool cannot run under Claude Code; where a
  role's shell is not confined, the count measures the bypass.
- **`reported`**: the problems, decisions and questions in the sessions' reports. The decisions
  are the choices sessions made where the spec left them to the unit.
- **`roles`**: each role's model, effort and brief variant, so runs can be compared.

[../concepts/runs.md](../concepts/runs.md#the-risks-and-what-the-report-tells-you) explains each.

## The handoff loop

A handed-off SDD, or one whose repairs ran out or changed nothing, has a bundle,
`.vitrify/runs/<job>/handoff/<slug>.md`: each failing step with its log and a command that
reproduces it, the leads, the units in scope, every session of the run in that scope with its
report and diff, the work kept from sessions that stopped, and the notes sessions left. The agent
reads it, then does one of four things:

- **Fixes the code itself**, when the code is wrong and its fix meets the spec. `vitrify edit`
  prints the edit worktree's path, at the work branch's head; the agent makes the fix there,
  checks it with the SDD's own commands in that worktree, and lands it with
  `vitrify land -m "<why>"`. The landing is one commit on the work branch, refused for any path
  no unit owns; the next run tests it, and the SDD's publish commit names it as fixed by hand.
- **Delegates**, with `vitrify repair <slug>` for the whole failure or
  `vitrify repair <slug>:<U-###>` for one unit, each with `--hint "<what it found>"`. Several
  targets run side by side, for independent failures. `vitrify repair` prints each session's
  report and neither tests nor publishes; the agent relays the questions it prints.
- **Changes the spec**, through the change procedure, when the spec is wrong: an inexact contract,
  a contradiction, a wrong row. A fix that would change a contract or a requirement goes this way
  too.
- **Hands it to you**, when it needs a decision, a change to a pre-written test, or something on
  the machine.

Then it runs `vitrify run --handoff` again. The run reuses the landed work, so only what changed
is generated or tested. A failure that survives `run.repair_cycles` such rounds comes to you
with what was tried: each round costs a test pass, and a failure that outlasts them
usually needs a decision.

A hand fix is only for code that exists only on the work branch, because a run generated it and
has not published it. Code already on mainline is changed through the change procedure, and
`vitrify stamp` when the code is written by hand ([change.md](change.md)).

**The agent never rescues a run** by cutting features, simplifying the spec, or weakening a test
or a check. Scope and checks are design decisions, which are yours. A failure it cannot fix within
the existing spec comes to you with what was tried, however close the run is to `Complete.`.

**When first-pass rates are low**, the agent proposes raising the generate role's effort, or its
model, before making contracts more exact or splitting units: it is the cheapest lever, and the
`roles` line shows what each role ran with. Effort and model are settings, so you decide.

## Blockers, and what comes back to you

| The report says | The agent | You |
|---|---|---|
| `handed off: …`, `repair budget spent after …`, `repairs changed nothing: …` | reads the bundle and works [the handoff loop](#the-handoff-loop) | decide anything the fix needs from you |
| a unit asks questions (`U-004 asks Q-012: "…"` on its SDD's line, or on a `note` line when the SDD published without that unit) | brings you each question, already in the SDD's `decisions.md` | answer them; the agent writes each answer into the spec |
| a lint finding | fixes it as the finding says, through a change | nothing |
| an upstream SDD is blocked | acts on the upstream one; this one follows | nothing |
| `U-### has no code: …` | acts on the cause: the unit's sessions failed, so its SDD was not tested | as the cause needs |
| an environment cause, or `its test checkout cannot be used: …` | brings you the cause | fix the machine, network, credentials or service |
| `the fix lies outside what a repair may change: …` | fixes what the path needs: a spec through a change, an input outside every scope root on mainline | approve a change to a pre-written test |
| a session failed twice | reads its log; a session stopped for silence (`run.stall_seconds`, 300 seconds by default) hung, and its work was kept for the next | sign the harness in again if that was the cause, then `vitrify probe` |
| mainline changed files this run generated, or conflicts with the work branch | brings you the paths | decide which version stands |
| mainline keeps moving | waits until it is quiet, then runs again | nothing |

A `flaky` line is not a blocker. The agent tells you and makes the row self-contained through a
change.

After its fixes the agent runs again. Units whose spec did not change are not generated again,
work that landed is reused, and their SDDs start at testing.

## Stopping a run

Ask the agent to stop it, or press Ctrl-C in the run's terminal. The run stops every session and
command, keeps their work, and exits 130; `vitrify run --handoff` resumes. A run that died shows
in `vitrify status`, with a `kill` command for each of its process groups still alive.

## What comes back to you, always

Every question and decision; causes in the machine; machine setup (`vitrify init`,
`vitrify probe`); settings such as `run.workers` or a role's effort; and mainline edits that clash
with the run. The agent never fixes code while a run is going, since the run owns the work branch
until it ends; never edits a `state.json`; and never starts a second run.
