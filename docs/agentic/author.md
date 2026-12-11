# Authoring a spec with an agent

For people who have a product requirement and want a coding agent to turn it into a TDD and an
SDD ready to build. This page says what to ask for, what the agent does at each step, and where
your review matters most. The machine must be set up first
([quick-start.md](quick-start.md)).

## What to ask

Give the agent the requirement, as a file or a few lines, and say whether you want a build at the
end:

> With vitrify, write a spec for the PRD in `docs/prd/expenses.md`, and build it once I approve.
> Start with `vitrify brief`.

> With vitrify, add a currency-conversion service to this repository. Interview me first; don't
> build yet. Start with `vitrify brief`.

The agent follows the authoring procedure from `vitrify brief author`. It covers a new project and
a new scope inside an existing repository alike. When the requirement falls wholly inside an
existing SDD's scope, the agent switches to the change procedure ([change.md](change.md)); when it
is partly new and partly a change, it does both and commits them together.

## The steps, and your part in each

### 1. Routing

The agent finds the existing SDDs and their scope roots, and decides where the requirement goes.
One TDD may drive several SDDs: one per part with its own toolchain or commands, connected by
`depends_on`. **Check** the split it proposes: each SDD is built, tested and published on its
own.

### 2. The interview

The agent asks you questions in rounds of at most five, each aimed at a part of the design the
requirement leaves open, most consequential first, with options and a recommendation. It writes
each answer into the TDD.

**Answer** what you can. "I don't know yet" is a good answer: it becomes an open question in the
TDD rather than a guess. Everything you leave to the agent here is decided by it; anything left
open later where units meet is guessed by each coding session separately.

### 3. The TDD

The agent writes the TDD with `vitrify new tdd <slug>` and checks it against the readiness
criteria at the end of `vitrify schema tdd`. With the default `authoring.approval = "human"`, it
sets `status: In Review` and hands it to you: its path, the decisions it makes and its open
questions.

**Review** it as a design. This is where your review matters most. Look for:

- goals stated as numbers a test can decide, and non-goals stated outright;
- every component, and every connection between components, named;
- exact interfaces: module paths, names, types, error codes;
- rejected alternatives with their reasons, so nobody reopens them later.

Coding sessions are given the TDD's path, and read it for the reasons behind the rules the SDD
states; the SDD cites it as `TDD §n`. So its reasons matter, not only its decisions.

Ask for changes until it is right, then tell the agent it is approved. Only then does it set
`status: Approved`. With `authoring.approval = "agent"` in `.vitrify/config.toml` or the home file,
the agent instead sets `status: Approved` itself once the TDD meets every readiness criterion but
the one on its status; when another is not met, it sharpens the TDD rather than approve it.
The interview and design authority stay yours in either mode.
[../human/write-a-tdd.md](../human/write-a-tdd.md) describes a good TDD section by section.

### 4. The SDD

The agent derives the SDD, at schema 4.0, from the Approved TDD with `vitrify new sdd <slug>`,
`vitrify new contract <name> --sdd <slug>` and `vitrify new unit <name> --sdd <slug>`: scope
roots, ownership of every file, a contract for every surface that crosses a unit boundary, the
units, the commands, which tests are pre-written and which generated, and the SDD's `inputs` and
`depends_on`.

The SDD is decided at its boundaries. Every choice that another unit, a pre-written test, a
Verification row or you depend on is decided in the spec: choices the TDD left open become
`D-###` decisions, and things only you can decide become `Q-###` questions, which block just the
units they touch. Inside a unit, its coding session chooses, and reports the choices it made.
Where the repository already has code, the Ground Rules may say "match the surrounding code"
instead of fixing every convention in advance.

A unit's Requirements and Verification rows bind its session. So do its Constraints, each with
its reason: an exact surface no contract carries but something else relies on, or a prohibition.
Its Approach, where it helps, is advice the session may depart from.

Beside the four commands that judge every test pass, the SDD may set a `check` command: a fast
check, such as a compiler's syntax check or a linter, that sessions run on their own unit's files
through `vitrify check` before they report. It decides nothing; the test pass does.

**Look at** the contracts first. They are what concurrent sessions share, so a vague contract
becomes mismatched code. Each should name exact module paths, exported names, types and error
codes. Then the units' Constraints, which their sessions obey, and the commands, which judge
every run.

**Decide** any `Q-###` the agent brings you, or leave it open; the rest of the SDD still builds.

### 5. Lint, plan, commit

The agent runs `vitrify lint` until it prints `lint clean`, checks the SDD against the readiness
criteria at the end of `vitrify schema sdd`, which hold what lint cannot decide, then runs
`vitrify plan`, and commits the TDD, the SDD and any pre-written tests in one commit on your
mainline branch. It shows you the plan:

```text
$ vitrify plan
1 SDD · generate 4 units · test 1 SDD · 0 blocked · harness claude
  calc   generate U-001 (new), U-002 (new), U-003 (new), U-004 (new)
         test: never tested
```

**Check** that the plan builds what you expect, and that any blocked unit is one you meant to
leave open. A note that more units need code than `run.workers` allows at once is a suggestion
for you: settings are yours.

### 6. Hand-off

The agent reports the TDD's path and whether you or it approved the TDD, the SDD's path, units and
contracts, the open questions and the units they block, and the plan. If you asked for a build, it
starts the run next ([build.md](build.md)); otherwise it says the spec is ready.

## What the agent never does

- with `authoring.approval = "human"` (the default), set a TDD to Approved without your word;
- with `authoring.approval = "agent"`, set a TDD to Approved before it meets every readiness
  criterion but the one on its status;
- commit code a unit owns with the spec, since the run generates it, or edit a `state.json`;
- leave open, outside an `OPEN(Q-###)` question, a choice another unit, a test, a row or you
  depend on;
- run `vitrify init` or `vitrify probe`, or change your settings.

If it does any of these, stop it and point it back to `vitrify brief`.

## If you would rather write the spec yourself

[../human/write-a-tdd.md](../human/write-a-tdd.md) and
[../human/write-an-sdd.md](../human/write-an-sdd.md) cover the same ground by hand. You can mix the
two: write the TDD yourself, then ask the agent to derive the SDD from it.
