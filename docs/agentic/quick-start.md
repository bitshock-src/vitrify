# Quick start: working through a coding agent

For people who want a coding agent (Claude Code, Codex or OpenCode) to write the specs with them
and run the build. You set the machine up, answer the agent's questions, and approve the design
decisions; the agent does the rest. To write specs yourself instead, see
[human/quick-start.md](../human/quick-start.md).

## What you need

- git, and a Rust toolchain (1.89 or later) to install vitrify.
- At least one harness CLI on your PATH and signed in: `claude` (Claude Code), `codex` or
  `opencode` (2.4.3 or later). A run's coding sessions go through it, headless, with its sign-in.
- A git repository whose mainline branch your agent may commit to.

## 1. Install

```sh
cargo install vitrify-cli --locked
```

## 2. Set the machine up

Run this yourself, once per machine:

```sh
vitrify init
```

`init` writes `~/.vitrify/config.toml` with every setting at its default and a profile for each
role a session plays (`generate`, `repair`): its model, effort, brief variant and tools. It then
probes git, each harness CLI it finds and each role, by running it once with its flags. It prints
one line per check and exits 0 when they pass, or 2 when one fails; each failing line says what to
fix. Fix it, then run `vitrify probe`, which checks again and asks before it writes any change.

After any upgrade of vitrify, or of a harness CLI, run `vitrify probe` again.

Upgrading from 0.10.0: vitrify 0.11.0 reads none of 0.10.0's settings, specs or records, and each
refusal names its fix. For your home settings file, the fix is to move it aside and run
`vitrify init`, then carry your own changes over by hand. Specs move to SDD schema 4.0, and each
`state.json` is deleted, then stamped again where the code meets the spec: `vitrify lint` gives
each fix, and your agent applies them.

Machine setup is yours. Agents are told to hand back any error that names `vitrify init` or
`vitrify probe` rather than run them; when yours does, run the command it names.

## 3. Ask your agent

Start your agent in the repository and give it one of these.

**A new project or feature:**

> With vitrify, turn this PRD into a spec and build it. Start with `vitrify brief`.
> The PRD: `docs/prd/expenses.md`.

**A change to an existing spec:**

> With vitrify, change the calc spec so that `^` is exponentiation, then build it. Start with
> `vitrify brief`.

**A build of committed specs:**

> Build the committed specs with vitrify, and tell me how it went. Start with `vitrify brief`.

The agent reads `vitrify brief`, picks the procedure it needs, and reads that whole. You do not
need to read the procedures; [discovery.md](discovery.md) explains how the agent learns them.

## 4. What you approve

The agent asks; you decide. Expect these moments:

| When | The agent hands you | You |
|---|---|---|
| the interview | rounds of at most five questions, with options and a recommendation | answer, or say you cannot yet |
| the TDD is ready (default) | its path, the decisions it makes, its open questions | review it, ask for changes, and say "approved" when it is |
| the SDD is ready | its units, contracts, open questions and the `vitrify plan` output | check the plan matches what you meant; say "build it" |
| a run blocks | each question a session raised, an environment cause, or a failure it cannot fix within the spec, with what it tried | answer the question, fix the machine, or decide what the fix needs |
| setup is needed | an error naming `vitrify init` or `vitrify probe` | run it yourself |
| a setting matters | a suggestion such as a higher `run.workers`, or a higher effort or stronger model for the generate role when first-pass rates are low | change `~/.vitrify/config.toml`, or the repository's `.vitrify/config.toml`, if you agree |

By default, only you approve a TDD. The agent sets `status: Approved` when you say so, never on
its own judgment. To delegate that sign-off, set `authoring.approval = "agent"` in
`.vitrify/config.toml` or the home file: the agent then sets `Approved` itself once the TDD meets
every readiness criterion at the end of `vitrify schema tdd` but the one on its status, and
otherwise sharpens the TDD. The interview and design authority stay yours in either mode.
While a TDD is not Approved, its SDDs do not build.

## 5. The run

The agent starts `vitrify run --handoff` in its harness's background mode and waits to be
notified when it ends, so a long run costs no turns. Coding sessions check their own work before
they report, with `vitrify check` where their role has it: it shows what will land, and runs the
SDD's fast `check` command and its other commands under the run's caps. The run's test passes
still decide. When the run ends, the agent tells you the report's first line, each SDD's and
note's line, and the `first pass`, `failures` and `sessions` figures:

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · 1 test pass
  api    published  b2c3d4e  1 test pass
  web    blocked    U-004 asks Q-012: "Is a refund in the original currency?"
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
  work   refs/vitrify/work at c3d4e5f (kept)
first pass  2 of 2 tested SDDs passed their first test pass · 4 of 4 generated units needed no repair
failures    0: 0 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 0 of 0
sessions    4: 4 generate, 0 repair · checks 9 (0 refused, 0 capped) · commands outside vitrify check 0
reported    problems 0 · decisions 5 · questions 1
roles       generate opus/medium lean · repair opus/high lean
12m05s · generate 2m10s · test 9m10s · 0 repair cycles · $2.61
```

`Complete.` means every SDD was published or needed nothing. `Blocked.` means some SDDs or units
wait and the rest were published to your mainline branch; here, `web` asks a question, which the
run also appended to `specs/web/decisions.md`. Answer it in the conversation, and the agent
writes the answer into the spec and runs again.

With `--handoff`, an SDD whose test pass fails comes back to the agent at once, with a bundle of
the failure. The agent fixes the code itself where the fix meets the spec, delegates it to repair
sessions, or changes the spec, then runs again; what needs a decision comes to you.
[build.md](build.md) covers what the agent does with each kind of blocker.

You can watch any run yourself, from another terminal:

```sh
vitrify status --follow
```

## Next

- [author.md](author.md): from a PRD to a spec, and where to review.
- [change.md](change.md): changing a spec, and reading the plan before the commit.
- [build.md](build.md): runs, reports and blockers.
- [../concepts/specs.md](../concepts/specs.md): what the agent is writing.
