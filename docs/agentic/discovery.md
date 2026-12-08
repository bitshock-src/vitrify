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
   Build    run · status
   Agents   brief

   Every command's --help says what it reads, writes and prints, and its exit status.
   ```

2. **`vitrify brief`** prints the index of procedures: each one, who reads it, and when, and
   which briefs and schemas print in parts.
3. **`vitrify brief author`**, **`vitrify brief change`** and **`vitrify brief run`** are the three
   procedures an agent follows: writing a new spec, changing one, and running the build.
4. **`vitrify schema`** and **`vitrify schema tdd`** print the SDD and TDD schemas, which the
   procedures tell the agent to read whole before writing a spec.
5. Every command's `--help` ends by naming the procedure that covers it, as
   `Procedure (read it whole): vitrify brief <task>`, and says what the command reads, writes and
   prints, and its exit status.

The index also lists `generate`, `repair` and `judge`. Those are the prompts `vitrify run` gives
its own sessions; an agent may print one to see what a session is told, but never follows it.

## The read-whole rule

A procedure works only when it is read to its end: its last steps say what the agent must hand
back to you and what it must never do. Agents are prone to cutting long output with `head`, `tail`
or `grep`, or to working from the part a tool displayed before truncating it.

So every procedure and schema is framed. Its first line names the command that printed it, gives
its length in lines and bytes, and quotes its last line, `— end of vitrify brief run (<n> lines) —`
for the run procedure; the text then ends with that line. Its second line tells the agent to read
all of it before acting on any of it, and never to cut it, or a file it was saved to, with `head`,
`tail`, `grep` or `sed -n`.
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
- Every lint finding and every refusal ends with the command or edit that fixes it:
  `error: <cause> → <fix>`.
- `vitrify status --follow` exits with the run's own exit status (0 `Complete.`, 1 `Failed.`, 2
  `Blocked.`, 130 `Interrupted.`, and 1 when the run died without ending), so an agent that runs it in the background
  is notified when the run ends.

## When an agent goes wrong

| You notice | Say |
|---|---|
| it guesses at commands or flags | "Read `vitrify brief` and the procedure it points to, whole." |
| it reads a procedure with `head`, `tail` or `grep`, or stops partway | "Read the whole procedure to its end line; write it to a file if your tool truncates." |
| it runs `vitrify init` or `vitrify probe` | "Machine setup is mine: hand me the error instead." |
| it sets a TDD Approved on its own | with `authoring.approval = "human"` (the default): "Only I approve the TDD. Set it back to In Review." With `"agent"`, check that it waited for every readiness-checklist line but `status is Approved` to pass |
| it edits a `state.json`, or writes code a unit owns | "The run writes code and state. Revert that, and follow the procedure." |
| it starts `vitrify run` in the foreground | "Start the run in the background, as the run procedure says." |

## Which agents

vitrify's sessions run through Claude Code, Codex or OpenCode: the `harness.preferred` setting,
or else the first of `claude`, `codex` and `opencode` that the probe recorded as working. The
agent you talk to can be any of them, independent of the harness the run uses.
[../reference/harnesses.md](../reference/harnesses.md) lists the harnesses and their role
profiles.
