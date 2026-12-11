# How an agent learns vitrify

For people who hand vitrify's commands to a coding agent and want to know what the agent reads, why it needs
no setup beyond the binary, and what to do when an agent skips part of a procedure. You never need
to read the procedures yourself.

## Everything comes from the binary

The procedures an agent follows, and the spec schemas it writes against, are compiled into the
binary. Nothing is copied to disk, so what the agent reads always matches the version you
installed. Values that your settings decide, such as `run.workers`, are filled in when the agent
prints a procedure.

An agent needs only one hint to start: "start with `vitrify brief`". From there:

1. **`vitrify --help`** names both ways in. Under its version line it prints:

   ```text
   Once per machine: vitrify init, then vitrify probe after any upgrade.
   Through a coding agent: the agent starts at `vitrify brief`, and reads each
   brief whole, to its end line — never | head, | tail or | grep.
   By hand: start with `vitrify new tdd <slug>`; the docs' human quick start
   walks through the rest.

   Machine  init · probe
   Author   new · schema · lint · plan · stamp
   Build    run · status · repair · edit · land
   Session  check · note
   Agents   brief

   Every command's --help says what it reads, writes and prints, and its exit status.
   ```

2. **`vitrify brief`** prints the index of procedures: each one, who reads it, and when, and
   which briefs and schemas print in parts.
3. **`vitrify brief author`**, **`vitrify brief change`** and **`vitrify brief run`** are the three
   procedures an agent follows: writing a new spec, changing one, and running the build. The run
   procedure also covers `vitrify repair`, `vitrify edit` and `vitrify land`, with which the agent
   acts on an SDD a run hands off.
4. **`vitrify schema`** and **`vitrify schema tdd`** print the SDD schema, at version 4.0, and the
   TDD schema, which the procedures tell the agent to read whole before writing a spec.
5. Every command's `--help` ends by naming the procedure that covers it, as
   `Procedure (read it whole): vitrify brief <task>`, and says what the command reads, writes and
   prints, and its exit status.

The index also lists `generate` and `repair`. Those are the prompts `vitrify run` and
`vitrify repair` give their own sessions; an agent may print one to see what a session is told,
but never follows it. Each has two variants: `lean`, the default, for frontier models, and
`strict`, for smaller ones, printed by `vitrify brief generate --variant strict`. A role's profile
in the settings names the variant its sessions get.

The commands under `Session`, `vitrify check` and `vitrify note`, are for those sessions only: a
session checks its own work with `vitrify check`, which runs the SDD's fast `check` command on the
unit's files and its other commands under the run's caps, and leaves notes for later sessions with
`vitrify note`. Outside a session, both refuse with exit 3.

## The read-whole rule

A procedure works only when it is read to its end: later steps rely on earlier ones, and its last
lines say what stays with you. Agents are prone to cutting long output with `head`, `tail`
or `grep`, or to working from the part a tool displayed before truncating it.

So every procedure and schema is framed. Its first line names the command that printed it, gives
its length in lines and bytes, and quotes its last line, `— end of vitrify brief run (<n> lines) —`
for the run procedure; the text then ends with that line. Its second line tells the agent to read
all of it before acting on any of it, and never to cut its first read with `head`, `tail`, `grep`
or `sed -n`. Once it has read the text whole, it may grep a file it saved it to for what it needs
again.
An agent that does not see the end line, or whose tool says it truncated the output, knows it has
not read the whole text, and is told to run the command again into a file, such as
`vitrify brief run > brief-run.md`, and read the file to its end.

Anything that would print over 10 KiB or 250 lines prints in parts, split at its `##` headings.
Each part says which part it is of how many, lists every part with the command that prints it,
such as `vitrify schema sdd --part 2`, and its end line names the next part's command; the last
part's end line says it is the last.

## Machine setup stays with you

Every procedure tells the agent that an error or a fix naming `vitrify init` or `vitrify probe` is
machine setup, which goes back to you with its message. The agent never runs either. This keeps
your harness sign-ins, role profiles and probe record under your control.

## Built for agents to act on

- `vitrify lint`, `vitrify plan` and `vitrify status` take `--json`, for exact parsing.
- `vitrify run --handoff` hands each SDD whose test pass fails to the agent with a bundle,
  `.vitrify/runs/<job>/handoff/<slug>.md`: the failing steps with a command that reproduces each,
  the units the failure points to, and what the run's sessions tried. It ends with the commands
  for the next step.
- Every lint finding and every refusal ends with the command or edit that fixes it:
  `error: <cause> → <fix>`.
- `vitrify status --follow` exits with the run's own exit status (0 `Complete.`, 1 `Failed.`, 2
  `Blocked.`, 130 `Interrupted.`, and 1 when the run died without ending), so an agent that runs
  it in the background is notified when the run ends.

## When an agent goes wrong

| You notice | Say |
|---|---|
| it guesses at commands or flags | "Read `vitrify brief` and the procedure it points to, whole." |
| it reads a procedure with `head`, `tail` or `grep`, or stops partway | "Read the whole procedure to its end line; write it to a file if your tool truncates." |
| it runs `vitrify init` or `vitrify probe` | "Machine setup is mine: hand me the error instead." |
| it sets a TDD Approved on its own | with `authoring.approval = "human"` (the default): "Only I approve the TDD. Set it back to In Review." With `"agent"`, check that it waited until the TDD met every readiness criterion but the one on its status |
| it edits a `state.json` | "Only vitrify writes state. Revert that, and follow the procedure." |
| it fixes a failure a run handed off by editing code on mainline, or edits code while a run is going | "Fix code the run has not published through `vitrify edit` and `vitrify land`, once the run has ended." |
| it starts `vitrify run` in the foreground | "Start the run in the background, as the run procedure says." |

## Which agents

vitrify's sessions run through Claude Code, Codex or OpenCode: the `harness.preferred` setting,
or else the first of `claude`, `codex` and `opencode` that the probe recorded as working. The
agent you talk to can be any of them, independent of the harness the run uses.
[../reference/harnesses.md](../reference/harnesses.md) lists the harnesses and their role
profiles.
