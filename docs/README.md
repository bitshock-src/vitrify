# Documentation

For everyone who uses vitrify: start here and pick the section that matches how you work.

With vitrify, concurrent coding agents build software from decision-complete specs. You write a
technical design (a TDD) and derive from it a buildable spec (an SDD): units of code, the exact
contracts between them, and the commands that judge the result. `vitrify run` then generates every
unit at once, each in its own headless coding session, tests each SDD once, repairs what fails
from the failure output, and publishes each SDD to your mainline branch only when it passes.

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

- [concepts/specs.md](concepts/specs.md): the TDD and the SDD, the bundle, units, contracts and
  ownership.
- [concepts/runs.md](concepts/runs.md): the three phases of a run, publishing, why recorded
  results are trusted, resuming, and the risks a run reports on.
- [concepts/state.md](concepts/state.md): traces, code hashes, test keys, `state.json`, and what
  clean means.

## Working through a coding agent

- [agentic/quick-start.md](agentic/quick-start.md): install, `vitrify init`, the prompts to give
  your agent, what you approve, and what `authoring.approval` can delegate.
- [agentic/author.md](agentic/author.md): from a PRD to a TDD and an SDD with an agent, and where
  you review.
- [agentic/change.md](agentic/change.md): changing specs with an agent, and reading the plan
  before the commit.
- [agentic/build.md](agentic/build.md): starting and watching a run from the agent, and answering
  its questions.
- [agentic/discovery.md](agentic/discovery.md): how an agent learns the commands from the binary
  itself.

## Writing and building specs by hand

- [human/quick-start.md](human/quick-start.md): `init`, `new`, `lint`, `plan` and `run`, on the
  calc example.
- [human/write-a-tdd.md](human/write-a-tdd.md): the design document an SDD is derived from.
- [human/write-an-sdd.md](human/write-an-sdd.md): front matter, units, exact contracts,
  ownership, commands and tests.
- [human/run-from-the-shell.md](human/run-from-the-shell.md): the foreground, `nohup`, `status`,
  Ctrl-C and resuming, and the report.
- [human/fix-a-blocked-run.md](human/fix-a-blocked-run.md): questions, repair budgets and
  environment failures.

## Reference

- [reference/cli.md](reference/cli.md): every command, its output and its exit status.
- [reference/configuration.md](reference/configuration.md): the settings and where they are read.
- [reference/harnesses.md](reference/harnesses.md): `init` and `probe`, roles, profiles and
  permissions.
- [reference/formats.md](reference/formats.md): `state.json`, the hash recipes and `events.jsonl`.
- [reference/troubleshooting.md](reference/troubleshooting.md): symptoms and fixes.
- [reference/glossary.md](reference/glossary.md): every term these pages use.

The rules of the spec formats are not in these pages: they are in the binary. `vitrify schema`
prints the SDD schema and `vitrify schema tdd` the TDD schema, for the version you have installed.

## Contributing

[contribute/development.md](contribute/development.md): building vitrify, its tests and its
conventions.
