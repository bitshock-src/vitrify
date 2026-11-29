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
2. **Starts the run in the background**, never in the foreground, because a run outlasts any
   tool's time limit. In Claude Code it is a background Bash call that notifies the agent when the
   run exits; in Codex and OpenCode, a background terminal or shell call. When the harness has no
   background mode, the agent asks you to run `vitrify run` in your own terminal.
3. **Waits without spending turns.** Each check sends the whole conversation again, so the agent
   waits for the notification, or runs `vitrify status --follow` in the background, which exits
   when the run does; failing both, it checks `vitrify status` no more than every 270 seconds.
4. **Reads the report** and acts on each blocker.

Two consequences for you:

- **Keep the agent's session open** until the run ends. If the session ends, its harness may stop
  its background commands; the run then stops cleanly, and the next `vitrify run` resumes it.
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
| an SDD not at schema 3.0, or no Active SDD | the agent, through the authoring procedure |
| a cycle among SDDs | the agent breaks it through a change, after asking you how |
| the machine is not set up, or no working harness is recorded | **you**: `vitrify init` or `vitrify probe` |

## The report

The agent relays the first line, each SDD's line, and the three figure lines:

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · repaired 1 · 2 test passes
  api    published  b2c3d4e  1 test pass
  web    blocked    U-004 asks Q-012: "Is a refund in the original currency?"
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
first pass  1 of 2 tested SDDs passed their first test pass · 2 of 3 generated units needed no repair
failures    1: 1 attributed by path, 0 by the judge · 0 across units · repairs that fixed their failure: 1 of 1
sessions    5: 4 generate, 1 repair · generate sessions that ran commands: 0
12m05s · generate 2m10s · test 9m10s · 1 repair cycle · $2.61
```

- `Complete.` (exit 0): every SDD is published or needed nothing. The agent reports success only
  then.
- `Blocked.` (exit 2): the SDDs marked `published` reached your mainline branch; the others, and
  any unit a `note` line names, wait.
- `Interrupted.` (exit 130): a signal stopped the run; the next `vitrify run` resumes.
- `Failed.` (exit 1): an error, with its cause on the last line of the run's stderr, such as a
  harness that stopped working; the agent brings it to you.

The figure lines tell you how well the spec served the run: how many SDDs passed their first test
pass, whether failures were placed by path or needed the judge, how many crossed units (a sign of
an inexact contract), and how many generate sessions ran commands they should not have.
[../concepts/runs.md](../concepts/runs.md#the-risks-and-what-the-report-tells-you) explains each.

## Blockers, and what comes back to you

| The report says | The agent | You |
|---|---|---|
| a unit asks a question (`U-004 asks Q-012: "…"` on its SDD's line, or on a `note` line when the SDD published without that unit) | brings you the question, already in the SDD's `decisions.md` | answer it; the agent writes the answer into the spec |
| a lint finding | fixes it as the finding says | nothing |
| an upstream SDD is blocked | acts on the upstream one; this one follows | nothing |
| repairs ran out, or a repair cycle changed nothing | reads the failing steps' logs; fixes a spec defect through a change | decide anything the fix needs from you |
| an environment cause | brings you the cause | fix the machine, network, credentials or service |
| a session failed twice | reads its log; splits a unit that timed out | sign the harness in again if that was the cause, then `vitrify probe` |
| mainline changed files this run generated | brings you the paths | decide which version stands |
| mainline keeps moving | waits until it is quiet, then runs again | nothing |

A `flaky` line is not a blocker: a row failed beside other commands and passed alone. The agent
tells you and makes the row self-contained through a change.

After the fixes the agent makes one commit and runs again. Units whose spec did not change are not
generated again, and their SDDs start at testing.

## Stopping a run

Ask the agent to stop it, or press Ctrl-C in the run's terminal. The run stops every session and
command, keeps its work, and exits 130; `vitrify run` resumes. A run that died shows in
`vitrify status`, with a `kill` command for each of its process groups still alive.

## What comes back to you, always

Every question; environment causes; machine setup (`vitrify init`, `vitrify probe`); settings such
as `run.workers`; and mainline edits that clash with the run. The agent never writes code a unit
owns, never edits a `state.json`, and never starts a second run.
