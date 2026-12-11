# Documentation

For everyone who uses vitrify: start here and pick the section that matches how you work.

With vitrify, concurrent coding agents build software from decision-complete specs. You write a
technical design (a TDD) and derive from it a buildable spec (an SDD): units of code, the exact
contracts between them, and the commands that judge the result. `vitrify run` then generates every
unit at once, each in its own headless coding session that checks its own work, tests each SDD
once, gives each failing SDD one repair session that reads the whole failure, and publishes each
SDD to your mainline branch only when it passes. With `vitrify run --handoff`, a failing SDD comes
back to you or your agent instead, with a bundle of the failure and everything the run tried.

```sh
cargo install vitrify-cli --locked
```

The crate is `vitrify-cli`; the binary it installs is named vitrify. The source is
[bitshock-src/vitrify](https://github.com/bitshock-src/vitrify).

## Two ways in

The commands behave the same whoever runs them. What differs is who types them.

| You want to | Start at |
|---|---|
| work through a coding agent (Claude Code, Codex, OpenCode) that writes the specs with you and runs the build | [agentic/quick-start.md](agentic/quick-start.md) |
| write the specs yourself and run the build from your shell | [human/quick-start.md](human/quick-start.md) |

Either way, the machine is set up once, by a person, with `vitrify init`.

## Concepts

Read these to understand what a run does with your specs. Both ways in assume them.

- [concepts/specs.md](concepts/specs.md): the TDD and the SDD, what decision-complete means, the
  bundle, units and their regions, contracts and ownership.
- [concepts/runs.md](concepts/runs.md): the three phases of a run (generate, test, and repair or
  hand off), publishing, why recorded results are trusted, resuming, and the risks a run reports
  on.
- [concepts/state.md](concepts/state.md): traces, code hashes, test keys, `state.json`, kept work,
  durations, and what clean means.

## Working through a coding agent

- [agentic/quick-start.md](agentic/quick-start.md): install, `vitrify init`, the prompts to give
  your agent, what you approve, and what `authoring.approval` can delegate.
- [agentic/author.md](agentic/author.md): from a PRD to a TDD and an SDD with an agent, and where
  you review.
- [agentic/change.md](agentic/change.md): changing specs with an agent, and reading the plan
  before the commit.
- [agentic/build.md](agentic/build.md): starting and watching a run from the agent, the handoff
  loop in which it fixes or delegates each failing SDD, and answering its questions.
- [agentic/discovery.md](agentic/discovery.md): how an agent learns the commands from the binary
  itself.

## Writing and building specs by hand

- [human/quick-start.md](human/quick-start.md): `init`, `new`, `lint`, `plan` and `run`, on the
  calc example.
- [human/write-a-tdd.md](human/write-a-tdd.md): the design document an SDD is derived from.
- [human/write-an-sdd.md](human/write-an-sdd.md): front matter, units with their Constraints and
  Approach, exact contracts, ownership, commands (the optional `check` among them) and tests.
- [human/run-from-the-shell.md](human/run-from-the-shell.md): the foreground, `nohup`,
  `--handoff`, `status`, Ctrl-C and resuming, and the report.
- [human/fix-a-blocked-run.md](human/fix-a-blocked-run.md): handed-off SDDs and their bundles,
  fixing code with `vitrify edit` and `vitrify land` or delegating with `vitrify repair`,
  questions, repair budgets and environment failures.

## Commands

`vitrify --help` lists them in these groups, and each command's `--help` says what it reads,
writes and prints, and its exit status. [reference/cli.md](reference/cli.md) has them all.

| Group | Commands | Who runs them |
|---|---|---|
| Machine | `vitrify init`, `vitrify probe` | a person, once per machine and after upgrading vitrify or a harness |
| Author | `vitrify new`, `vitrify schema`, `vitrify lint`, `vitrify plan`, `vitrify stamp` | whoever writes the specs |
| Build | `vitrify run`, `vitrify status`, `vitrify repair`, `vitrify edit`, `vitrify land` | whoever runs the build. `vitrify run --handoff` hands each failing SDD back instead of repairing it; `repair`, `edit` and `land` act between runs, on the work branch a blocked run left |
| Session | `vitrify check`, `vitrify note` | a run's coding sessions only, to check their work and leave notes for later sessions; outside a session they refuse |
| Agents | `vitrify brief` | a coding agent, to learn a procedure; `vitrify brief generate --variant strict` prints what a session of a smaller model is told |

## Reference

- [reference/cli.md](reference/cli.md): every command, its output and its exit status.
- [reference/configuration.md](reference/configuration.md): the settings and where they are read.
- [reference/harnesses.md](reference/harnesses.md): `init` and `probe`, roles, profiles (model,
  effort, brief variant and tools) and permissions.
- [reference/formats.md](reference/formats.md): `state.json`, the hash recipes, `events.jsonl`,
  `run.json`, handoff bundles, `durations.json`, the notes log and the work branch's refs.
- [reference/troubleshooting.md](reference/troubleshooting.md): symptoms and fixes.
- [reference/glossary.md](reference/glossary.md): every term these pages use.
- [reference/upgrading.md](reference/upgrading.md): upgrading from 0.10.0, whose settings, specs
  and records 0.11.0 refuses until they are brought up to date.

The rules of the spec formats are not in these pages: they are in the binary. `vitrify schema`
prints the SDD schema and `vitrify schema tdd` the TDD schema, for the version you have installed.

## Contributing

[contribute/development.md](contribute/development.md): building vitrify, its tests and its
conventions.
