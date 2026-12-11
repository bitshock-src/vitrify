# vitrify

Build decision-complete specs with concurrent coding agents.

For anyone deciding whether vitrify fits their work, and where to start.

You write a technical design (a TDD) and derive from it a buildable spec (an SDD): units of code,
the exact contracts between them, and the commands that judge the result. `vitrify run` then:

- **generates every unit at once**, each in its own headless session of Claude Code, Codex or
  OpenCode, in a worktree outside your repository. A session has no time limit, and checks its own
  work with `vitrify check` before it reports, where its harness can confine a shell to that tool;
- **tests each SDD once per tree**, with the SDD's own commands, in a warm checkout;
- **repairs from the whole failure**: a failing SDD gets one repair session, which reads every
  failing step, the units the failure points to, and what earlier sessions tried, may fix the code
  of the SDD and of the SDDs it depends on, and checks its fix the same way. With
  `vitrify run --handoff`, a failing SDD comes to you or your agent instead, with a bundle of the
  failure and everything the run tried;
- **publishes green SDDs only**: an SDD reaches your mainline branch in one commit when it and every
  SDD it depends on pass.

Recorded results are keyed by content, so a unit generated from its current spec and an SDD tested
at its current tree are trusted, and nothing about them runs again. `vitrify plan` shows what an
edit will regenerate and re-test before you commit it.

## Install

```sh
cargo install vitrify-cli --locked
```

The crate is `vitrify-cli`; the binary it installs is `vitrify`. It needs git, Rust 1.89 or later
to build, and at least one of `claude`, `codex` or `opencode` (2.4.3 or later) on your PATH and
signed in.

Once per machine, set it up yourself:

```sh
vitrify init
```

After upgrading vitrify or a harness, run `vitrify probe`.

## Two ways in

**Through a coding agent.** Start your agent in the repository and tell it what you want, adding
"Start with `vitrify brief`". The agent learns the procedures from the binary, writes the TDD and
the SDD with you, and runs the build; you approve the design decisions and answer its questions.
See [docs/agentic/quick-start.md](docs/agentic/quick-start.md).

**By hand.** Write the specs yourself and run the build from your shell:

```sh
vitrify new tdd calc
vitrify new sdd calc
vitrify lint
vitrify plan
vitrify run
```

See [docs/human/quick-start.md](docs/human/quick-start.md), which builds a small calculator from
its spec.

When a run ends `Blocked.`, its report names each blocked SDD's bundle. Fix the code yourself on
the work branch with `vitrify edit` and `vitrify land`, delegate with `vitrify repair <slug>`, or
change the spec, then run again: see
[docs/human/fix-a-blocked-run.md](docs/human/fix-a-blocked-run.md).

## Documentation

- [docs/README.md](docs/README.md): the index.
- [docs/concepts/](docs/concepts/specs.md): specs, runs and the records behind them.
- [docs/reference/cli.md](docs/reference/cli.md): every command, its output and exit status.
- [docs/reference/configuration.md](docs/reference/configuration.md) and
  [docs/reference/harnesses.md](docs/reference/harnesses.md): settings, harnesses and roles.
- [docs/reference/troubleshooting.md](docs/reference/troubleshooting.md): symptoms and fixes.
- [docs/contribute/development.md](docs/contribute/development.md): building and testing vitrify.

The spec formats are part of the binary: `vitrify schema` prints the SDD schema and
`vitrify schema tdd` the TDD schema.

## License

MIT — see [LICENSE](LICENSE).
