# Changing a spec with an agent

For people who want a coding agent to change an existing spec: a new behavior, a fixed contract,
an answered question, or code they wrote by hand. This page says what to ask, how to read the plan
the agent shows you before it commits, what you approve, and what `authoring.approval` can
delegate.

## What to ask

Say what should change, and whether to build it:

> With vitrify, change calc so that `^` is right-associative exponentiation, binding tighter
> than `*`. Show me the plan before you commit. Start with `vitrify brief`.

> Q-004 in the checkout SDD: refunds are in the original currency. Write that into the spec and
> rebuild. Start with `vitrify brief`.

> I edited U-002 so a tab is an invalid character, and changed `calc/tokenizer.py` by hand to
> match. Record my code so it isn't regenerated, then rebuild. Start with `vitrify brief`.

The agent follows the change procedure from `vitrify brief change`. A requirement outside every
existing SDD's scope is new scope instead, and goes through [author.md](author.md).

## How a change is made

**The spec is edited in place.** The agent rewrites the text that changes and leaves no old text
beside it and no change log: git history is the record. What the edit regenerates and re-tests is
worked out from content, so nothing needs listing by hand.

**Design changes start at the TDD.** When the change moves the design, the agent sets the TDD to
`In Review`, interviews you in rounds of at most five questions, and revises it. With the default
`authoring.approval = "human"`, it hands the TDD back to you to approve before the commit. With
`authoring.approval = "agent"` in `.vitrify/config.toml` or the home file, it instead sets
`status: Approved` itself once the TDD meets every readiness criterion at the end of
`vitrify schema tdd` but the one on its status; when another is not met, it sharpens the TDD
rather than approve it. While the TDD is not Approved, its SDDs do not build. A local choice the
TDD leaves open needs no revision: the agent records it as a `D-###`.

**Where a change goes.** Specs are at schema 4.0, decided at their boundaries: a choice that
another unit, a pre-written test, a Verification row or you depend on is decided in the spec,
and a choice inside one unit is its session's. In a unit, the Requirements, Constraints and
Verification rows bind, and the Approach is advice. A rule that concerns a few units goes in their
Constraints, with its reason, rather than in the Ground Rules, which reach, and regenerate, every
unit of the SDD.

**Answering a question.** You answer; the agent writes the answer into the text it decides,
removes the `OPEN(Q-###)` markers, and marks the entry resolved in `decisions.md`. A question
that needs a design decision goes through the TDD first. A session that stops on the spec asks
every question at once, each its own `Q-###`, and its unit waits until all of them are answered
or its spec changes.

**Code written by hand.** When you changed code without changing the spec, nothing needs
recording: the next run tests your code with that unit's rows and starts no session. When you
wrote code to meet a spec edit, or made an edit that changes no behavior (a typo, a rewording),
the agent runs `vitrify stamp <slug>:U-###` so the units are not regenerated. Stamping over a
behavior change would leave code that does not meet its spec, so the agent will not.

Code that exists only on the work branch, because a run generated it and has not published it,
is fixed there instead: the agent runs `vitrify edit`, makes the fix in the edit worktree it
prints, and lands it with `vitrify land -m "<why>"` ([build.md](build.md#the-handoff-loop)).
Fixed on mainline, it would clash with the run's own copy at publish.

**The `check` command.** An SDD may set `check` among its commands: a fast check, such as a
compiler's syntax check or a linter, that sessions run on their unit's files through
`vitrify check`. A change keeps it fast and reading only the files it is given. It decides
nothing and is not in the test key, so editing it regenerates and re-tests nothing.

## Reading the plan before the commit

`vitrify plan` reads the working tree, uncommitted edits included, and prints what a run would do
and why. Ask to see it; it is the cheapest review you can make. On a repository of three SDDs,
after an edit to calc's token-stream contract:

```text
$ vitrify plan
3 SDDs · generate 3 units · test 2 SDDs · 1 blocked · harness claude
  calc   generate U-004 (C-002 changed), U-005 (unit changed), U-007 (new)
         test: code changes
  api    test: depends on calc
  docs   clean
  blocked  calc U-006: Q-003 is open
  note     calc U-007: reading set 61.2 of 64.0 KiB
  graph    api → calc
  uncommitted: specs/calc/contracts/C-002-token-stream.md → commit before vitrify run
```

Read it line by line:

- **`generate`** lists each unit a session will write, with why: a contract it consumes changed,
  its own file changed, or it is new. A contract edit reaches every consumer, in every SDD.
- **`test:`** says why each SDD is tested: `never tested`, `code changes` (a unit of its own
  changed), `depends on <slug>` (an SDD it depends on has changed code), or `inputs changed`
  (something else its test key covers: an input, a command, a row). `api` is tested because it
  depends on `calc`. A `· dirty U-###` suffix names units whose own files changed while their spec
  did not, such as code edited by hand: their rows run, and no session starts.
- **`clean`** SDDs need nothing; their records stand. A `draft` SDD is not built.
- **`blocked`** lines name a unit waiting on an open question, or a whole SDD that a lint error,
  a cycle or a blocked upstream SDD stops.
- **`note`** lines are headroom warnings and suggestions: here, U-007's reading set is close to
  its budget. A note also flags an SDD with no `inputs`, and more units needing code than
  `run.workers` starts at once.
- **`graph`** shows which SDDs depend on which; **`supplied`** names units an earlier, unfinished
  run already landed, which this run carries over instead of generating.
- **`uncommitted:`** files are what the plan saw but a run would not, until committed.

Then ask yourself, or the agent:

| You see | It means | Ask the agent to |
|---|---|---|
| a unit to generate that the change should not reach | the edit touched its reading set: a contract or the shared rules | narrow the edit, or stamp the unit if its code needs no change |
| an SDD whose commands read what changed, but which is not to be tested | its `inputs` or `depends_on` misses the read | declare it |
| a unit you meant to regenerate that is not listed | the edit did not reach its reading set | edit the text that unit reads |

## The commit and the run

The agent commits the whole change in one commit on your mainline branch: every SDD's edits, the
TDD revision, pre-written tests, stamped `state.json` files and any code you wrote. Then one run
builds it. A change spread over several commits during a run costs extra test passes, because a
run builds the commit it started from and merges later ones at publish.

**You approve:** every answer to a question and the plan, and, with the default
`authoring.approval = "human"`, the TDD revision. With `"agent"`, the agent signs off the TDD once
it meets the readiness criteria; you still decide every design question.

## What the agent never does

- edit a `state.json` by hand, or stamp to skip a behavior change;
- fix on mainline code that exists only on the work branch;
- commit a change piece by piece;
- with `authoring.approval = "human"` (the default), set a TDD Approved without your word;
- with `authoring.approval = "agent"`, set a TDD Approved before it meets every readiness
  criterion but the one on its status;
- run `vitrify init` or `vitrify probe`.

## Next

- [build.md](build.md): starting the run and reading its report.
- [../concepts/state.md](../concepts/state.md): why an edit regenerates and re-tests what it does.
