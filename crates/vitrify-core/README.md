# vitrify-core

The library of [`vitrify-cli`](https://crates.io/crates/vitrify-cli), which installs the
`vitrify` binary: the SDD schema 4.0 model, lint, run planning, the hashes behind traces and test
keys, failure attribution, the session prompts and reports, and the briefs, schemas and templates
the binary embeds.

It is pure: no git, no processes, no printing. It keeps no API across releases, and each
`vitrify-cli` release requires exactly its own. To use vitrify, install the binary:

```sh
cargo install vitrify-cli --locked
```

- [Documentation](https://github.com/bitshock-src/vitrify/blob/main/docs/README.md)
- [The hash recipes and `state.json`](https://github.com/bitshock-src/vitrify/blob/main/docs/reference/formats.md)
- [Developing vitrify](https://github.com/bitshock-src/vitrify/blob/main/docs/contribute/development.md)

License: MIT.
