# Quick start: working through a coding agent

For people who want a coding agent (Claude Code, Codex or OpenCode) to write the specs with them
and run the build. You set the machine up, answer the agent's questions, and approve the design
decisions; the agent does the rest. To write specs yourself instead, see
[human/quick-start.md](../human/quick-start.md).

## What you need

- git, and a Rust toolchain (1.89 or later) to install vitrify.
- At least one harness CLI on your PATH and signed in: `claude` (Claude Code), `codex` or
  `opencode`. A run's coding sessions go through it, headless, with its sign-in.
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
role a session plays (`generate`, `repair`, `judge`), then probes git, each harness CLI it finds and
each role, by running it once with its flags. It prints one line per check and exits 0 when they
pass, or 2 when one fails; each failing line says what to fix. Fix it, then run `vitrify probe`,
which checks again and asks before it writes any change.

After any upgrade of vitrify, or of a harness CLI, run `vitrify probe` again.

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
| a run blocks | each question a session raised, or an environment cause | answer the question, or fix the machine |
| setup is needed | an error naming `vitrify init` or `vitrify probe` | run it yourself |
| a setting matters | a suggestion such as a higher `run.workers` | change `~/.vitrify/config.toml`, or the repository's `.vitrify/config.toml`, if you agree |

By default, only you approve a TDD. The agent sets `status: Approved` when you say so, never on
its own judgment. To delegate that sign-off, set `authoring.approval = "agent"` in
`.vitrify/config.toml` or the home file: the agent then sets `Approved` itself once every line of
the readiness checklist at the end of `vitrify schema tdd` passes except `status is Approved`, and
otherwise sharpens the failing line. The interview and design authority stay yours in either mode.
While a TDD is not Approved, its SDDs do not build.

## 5. The run

The agent starts `vitrify run` in its harness's background mode and waits to be notified when it
ends, so a long run costs no turns. When it ends, the agent tells you the report's first line, each
SDD's line, and the `first pass`, `failures` and `sessions` figures:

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

`Complete.` means every SDD was published or needed nothing. `Blocked.` means some SDDs or units
wait on you and the rest were published to your mainline branch; here, `web` asks a question, which
the run also appended to `specs/web/decisions.md`. Answer it in the conversation, and the agent
writes the answer into the spec and runs again.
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
