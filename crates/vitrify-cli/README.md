# vitrify-cli

`vitrify-cli` installs `vitrify`, which builds decision-complete specs with concurrent coding
agents.

You write a technical design and derive from it a buildable spec: units of code, the exact
contracts between them, and the commands that judge the result. `vitrify run` generates every unit
at once in headless sessions of Claude Code, Codex or OpenCode, which check their own work, tests
each spec once with its own commands, gives each failing spec a repair session that reads the
whole failure (or, with `vitrify run --handoff`, hands it to your agent with a bundle), and
publishes to your mainline branch only what passes.

```sh
cargo install vitrify-cli --locked
vitrify init
```

`vitrify init` sets the machine up once; it needs git and at least one of `claude`, `codex` or
`opencode` on PATH and signed in.

- Through a coding agent: tell the agent to start with `vitrify brief`
  ([quick start](https://github.com/bitshock-src/vitrify/blob/main/docs/agentic/quick-start.md)).
- By hand: start with `vitrify new tdd <slug>`
  ([quick start](https://github.com/bitshock-src/vitrify/blob/main/docs/human/quick-start.md)).

The documentation is at
[github.com/bitshock-src/vitrify](https://github.com/bitshock-src/vitrify/blob/main/docs/README.md),
and every command is in the
[command-line reference](https://github.com/bitshock-src/vitrify/blob/main/docs/reference/cli.md).

License: MIT.
