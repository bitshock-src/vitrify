# Developing vitrify

For contributors to [bitshock-src/vitrify](https://github.com/bitshock-src/vitrify): the workspace,
building, the tests, CI, the conventions every change keeps, and the release order.

## The workspace

```text
Cargo.toml  Cargo.lock  rust-toolchain.toml  LICENSE  README.md  .github/workflows/ci.yml
crates/vitrify-core/      library, pure: no git, no processes, no printing
  src/spec/               discovery; sdd, unit, contract, decisions and TDD files; front matter
  src/graph.rs            the SDD graph: order, upstream sets, cycle paths
  src/hash.rs             reading sets, traces, code hashes, test keys, from object ids
  src/tree.rs, glob.rs    a tree's tracked files and their ids; path globs
  src/state.rs            state.json
  src/lint.rs             L1–L8
  src/plan.rs, plan/      what needs code, testing and publishing; the plan's text and JSON
  src/attribute.rs        failures to units
  src/prompt.rs           filling briefs; parsing reports and verdicts
  src/content.rs          the embedded assets and the paged frame
  assets/                 briefs/, schemas/, templates/
crates/vitrify-cli/       the binary `vitrify`, and a library target the tests reach
  src/cli.rs, help/       the command tree and its help text
  src/cmd/                init, probe, brief, schema, new, lint, plan, stamp, run, status
  src/git/                every git call: objects, temporary-index commits, refs, push, worktrees,
                          the primary checkout
  src/home.rs, config.rs, harness.rs, specs.rs
  src/engine/             scheduler, session pool, sessions, landing, test passes, repair, judge,
                          publish, events, run records, signals
crates/stub-worker/       a deterministic stand-in for the harness CLIs, for tests; not published
fixtures/                 calc and trio: specs, reference solutions, planted defects
docs/
```

`vitrify-core` decides; `vitrify-cli` runs processes and git and prints. Anything that can be
computed from file contents and object ids belongs in core, where it is tested without git.

## Building

The toolchain is pinned by `rust-toolchain.toml` (1.99.1); the published crates build with Rust
1.89 or later (`rust-version`). Edition 2024.

```sh
cargo build --workspace --locked
cargo run -p vitrify-cli -- --help
```

Never point a development build at your real home: set `VITRIFY_HOME` to a scratch directory, and
`vitrify init` there.

```sh
VITRIFY_HOME=$(mktemp -d) cargo run -p vitrify-cli -- init
```

## Tests

| Tier | Command | Holds |
|---|---|---|
| 1 | `cargo test --workspace --locked` | core unit tests; golden fixtures for lint findings, plan JSON, traces, code hashes, test keys and `state.json` bytes; help snapshots; the brief and conformance tests; end-to-end scenarios with the stub worker. Under a minute |
| 2 | `cargo test --workspace --locked -- --ignored` | the tests marked `#[ignore]`, which measure time on a quiet machine: a landing within 200 ms |

While iterating, run one crate and one test file: `cargo test -p vitrify-cli --test plan`.

- **Snapshots** are `insta` files under `tests/snapshots/`. A changed help text or output fails
  its snapshot; review the `.snap.new` file and accept it when the change is meant.
- **Conformance** (`cargo test -p vitrify-cli --test conformance`) parses every `vitrify …`
  invocation in the briefs, schemas, templates, help texts, these docs and the READMEs against the
  command tree, and checks that every brief and schema prints a frame whose first and last lines
  agree with its real output. An invocation in a doc that does not parse fails it, so write each
  example as it would be typed.
- **Git in tests.** Each test makes its repositories with `tempfile` and `git init -b main`, and
  passes the identity to every git call through `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`,
  `GIT_COMMITTER_NAME` and `GIT_COMMITTER_EMAIL`. CI runners have no git identity and no global
  config, so a test never depends on yours.
- **No real home, no real model.** Every test that touches a home sets `VITRIFY_HOME` to a
  temporary directory, and no test runs `claude`, `codex` or `opencode`.

### The stub worker

`stub-worker` stands in for every harness CLI. A test installs it into a temporary bin directory
as `claude`, `codex` or `opencode` and puts that first on PATH; it reads its own `argv[0]` to know
which CLI it is. Through `STUB_*` variables it answers `--version`, accepts or rejects given flags,
takes its prompt on stdin or as an argument, and streams output in that CLI's format, so `init` and
`probe` are tested without a model.

As a session it copies the unit's owned files from the fixture's reference solution, scripted per
unit and attempt by `STUB_SCRIPT`: rules separated by `;`, each `<slug>:<U-###>#<n>=<actions>` for
a session or `judge:<slug>#<n>=<actions>` for a judge call, where `<n>` is the attempt or `*` for
any (a rule for the attempt itself wins), and the actions are joined by `+`. The actions (`copy`,
`defect:`, `outside:`, `shell:`, `exec:`, `question:`, `environment:`, `silent`, `crash`,
`sleep:`, `noop`) plant a defect whose failure names its path or one whose failure names none,
write outside `owns`, run a command through the shell tool or silently, ask a question, report an
environment cause, report nothing, crash, sleep or change nothing. As the judge it returns a
canned verdict (`verdict:`, JSON or `@<file>`) or an unreadable one (`unreadable`).

`crates/vitrify-cli/tests/support/` is the end-to-end harness: a fixture repository committed on
`main` in a temporary directory, a home set up by `vitrify init`, and the stub on PATH.

### Fixtures

- `fixtures/calc/`: an exact rational expression evaluator in schema 3.0, with pre-written tests
  only. `repo/` is the repository as authored, `reference/` the solution sessions copy, and
  `defects/` its planted defects: `named` (the failure names the file), `anon` (it names none)
  and `row` (a Verification row fails).
- `fixtures/trio/`: three SDDs (`pkg`, `a`, `b`) with generated tests, one SDD mixing both test
  postures, dependencies between them, and the same three kinds of defect.

## CI

GitHub Actions, on Linux and macOS unless noted:

| Job | Runs |
|---|---|
| `test` | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`, tier 1 |
| `tier-2` | the ignored tests, after `test` passes |
| `msrv` | `cargo +1.89.0 check -p vitrify-cli --locked`, on Linux |
| `package` | `cargo package -p vitrify-core -p vitrify-cli --locked`, on Linux: each published crate builds from its own tarball |
| `history` | two greps over every tracked file, on Linux |

The `history` job fails on:

- a local path under a user's home directory, or the name of a private repository;
- history in comments, docs or messages: words that tell what code used to do or be called, a
  version after "since", issue numbers written with a hash sign, and versions of vitrify other
  than the current one.

Run them before you push, from the workspace root, with the patterns in
`.github/workflows/ci.yml`.

## Conventions

- **Describe what is.** Comments and docs say what the code does and why. No issue numbers, no
  versions, no fix numbers, nothing about what the code did before.
- **Errors name their fix**: `error: <cause> → <command or edit>`, printed whole as the last line of
  stderr, with the exit status of `exit.rs` (0, 1, 2, 3, 130). A usage error exits 1; exit 2 means
  findings, a failed check or a `Blocked.` run.
- **stdout carries data, stderr diagnostics.** JSON is deterministic: structs with a fixed field
  order, or `BTreeMap`; never a map iterated in hash order.
- **Dependencies.** `clap`, `serde`, `serde_json`, `toml`, `sha2`, `thiserror`, `anyhow` and
  `fs-err`; for tests `assert_cmd`, `predicates`, `insta` and `tempfile`. No others, no async
  runtime, no `build.rs`.
- **No `unwrap()` or `expect()`** on fallible I/O outside tests. No std API newer than Rust 1.89.
- **Help.** Each command's `--help` ends with its `Reads:`, `Writes:`, `Prints:`, `Exit status:`,
  `Config:` and `Examples:` block and a `Procedure` line; a change to a command changes its help
  and its snapshot in the same commit.
- **Docs** follow the same rules, link to `vitrify schema` instead of restating the spec rules, and
  point every link and install line at
  [bitshock-src/vitrify](https://github.com/bitshock-src/vitrify) and the `vitrify-cli` crate.

## The crates and releasing

- `[workspace.package]` holds one version for every crate, edition 2024, `rust-version = "1.89"`,
  `license = "MIT"` and the repository URL.
- `vitrify-cli` is what users install: its binary is `vitrify`, and it publishes its sources, its
  README and the license only.
- `vitrify-core` is its library, published at the same version with its sources and the assets it
  embeds. `vitrify-cli` requires exactly its own release (`=` in the workspace dependency), since
  the library keeps no API across releases.
- Each published crate has its own `README.md`, its crates.io page, with absolute links.
  `stub-worker` has `publish = false`.

To release, set the version in `[workspace.package]` and in the `vitrify-core` requirement of
`[workspace.dependencies]` in one commit, let CI pass, then publish in this order:

```sh
cargo publish -p vitrify-core --locked
cargo publish -p vitrify-cli --locked
```
