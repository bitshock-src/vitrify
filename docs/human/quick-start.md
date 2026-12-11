# Quick start: building calc by hand

For people who write specs themselves and run builds from the shell. In about fifteen minutes you
set your machine up, build calc (a small exact-arithmetic calculator whose spec ships with vitrify)
from its spec alone, and see how an edit is planned. To work through a coding agent instead, see
[agentic/quick-start.md](../agentic/quick-start.md).

## What you need

- git, and a Rust toolchain (1.89 or later) to install vitrify.
- `python3` 3.10 or later: calc is a Python package, and its commands run with `python3`.
- At least one harness CLI on your PATH and signed in: `claude` (Claude Code), `codex` or
  `opencode` (2.4.3 or later). The run's coding sessions go through it, headless, with its
  sign-in.

## 1. Install and set up

```sh
cargo install vitrify-cli --locked
vitrify init
```

`vitrify init` is once per machine. It writes `~/.vitrify/config.toml` (or
`$VITRIFY_HOME/config.toml`) with every setting at its default and a profile for each role a
session plays, then probes git, each harness CLI and each role by running it once. It prints one
line per check, `ok:`, `FAIL:` or `untested:` (a harness that is not installed is `untested`, not
a failure), and exits 0 when no check fails, or 2 when one does, saying what to fix; the file is
written either way, and a second `vitrify init` refuses. A role whose sessions check their own
work is also asked to run `vitrify check --probe` and then a command its shell must refuse; its
line ends `· check tool works` when both went as they should. After fixing a failure, or after any
upgrade of vitrify or of a harness, run:

```sh
vitrify probe
```

`probe` checks again, prints each change to its record, and asks before writing it.

## 2. Get calc

calc's spec, its design document and its pre-written acceptance tests are in the vitrify
repository, under `fixtures/calc/repo`. Copy them into a repository of your own:

```sh
git clone https://github.com/bitshock-src/vitrify
mkdir calc
cp -R vitrify/fixtures/calc/repo/. calc/
cd calc
git init -b main
git add -A
git commit -m "Add the calc spec"
```

You now have:

```text
.gitignore
docs/tdd/calc.md                 the TDD: why calc is built the way it is
specs/calc/sdd.md                the SDD: scope, commands, Ground Rules, Technology Decisions
specs/calc/units/U-00[1-4]-*.md  four units: errors, tokenizer, evaluator, command line
specs/calc/contracts/C-00[1-4]-*.md  the four surfaces between them
specs/calc/decisions.md          one decision, no open questions
calc/__init__.py                 the package root, written with the spec
tests/                           the acceptance suite, written with the spec
```

No code yet: `calc/tokenizer.py` and the rest are what the run writes. The spec is at schema 4.0,
the one `vitrify schema sdd` prints. Open `specs/calc/units/U-002-tokenizer.md` and
`specs/calc/contracts/C-002-token-stream.md` to see what a session gets: requirements, Constraints
that bind with their reasons, an Approach it may follow or depart from, the rows its code must
pass, and an exact surface. `sdd.md`'s commands include `check: python3 -m py_compile`, which a
session runs on its own files before it reports. [concepts/specs.md](../concepts/specs.md) walks
through every part.

The acceptance suite already runs. Each module skips while its subject does not exist:

```sh
python3 -m unittest discover -s tests -t .
```

## 3. Lint

```sh
vitrify lint
```

```text
lint clean: 1 SDD
```

Lint checks every SDD in the working tree: format, scope, ownership, references, reading-set
budgets, coverage, questions, the TDD and the commands. A finding prints as
`<slug>: [L3] <subject>: <cause> → <fix>`, and the exit status is 2 until every finding is fixed.

## 4. Plan

```sh
vitrify plan
```

```text
1 SDD · generate 4 units · test 1 SDD · 0 blocked · harness claude
  calc   generate U-001 (new), U-002 (new), U-003 (new), U-004 (new)
         test: never tested
```

The plan says what a run would do now and why: four units have never been generated, and calc has
never been tested. The headline ends with the harness the run will use, or `none → vitrify probe`
when the probe recorded no working one.

## 5. Run

```sh
vitrify run
```

The run prints its header (its job id, mainline, the harness, the mode, the worker and job
counts, each role's model, effort and brief, and a `Watch: vitrify status --follow` line) and the
plan, then, in a terminal, one line per event. Four sessions start at once, one per unit, each
writing only the file its unit owns and, where its role has the check tool, checking it with
`vitrify check` before it reports. When all four have landed, calc gets one test pass: Build
(calc's Bootstrap is `none`), then Lint and the whole suite one after the other, with the four
units' rows running beside them. It passes, and calc is published to `main` in one commit. The run
ends with its report:

```text
Complete.
  calc   published  3e9f2a1  generated 4 · 1 test pass
first pass  1 of 1 tested SDDs passed their first test pass · 4 of 4 generated units needed no repair
failures    0: 0 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 0 of 0
sessions    4: 4 generate, 0 repair · checks 6 (0 refused, 0 capped) · commands outside vitrify check 0
reported    problems 0 · decisions 2 · questions 0
roles       generate opus/medium lean · repair opus/high lean
2m48s · generate 2m31s · test 4s · 0 repair cycles · $0.92
```

Your commit, times, counts and cost will differ. `checks` counts what the sessions ran through
`vitrify check`; `reported` counts what their reports held, such as the choices they made where
the spec left one to the unit; `roles` shows each role's model, effort and brief. When a first
pass fails, calc gets a repair session that reads the whole failure, and is tested again; the
report counts both. `vitrify run --handoff` instead stops a failing SDD at once and writes a bundle
of its failure for you to act on. See [run-from-the-shell.md](run-from-the-shell.md) and
[fix-a-blocked-run.md](fix-a-blocked-run.md).

Your checkout had `main` checked out, so it followed the publish. Try calc:

```sh
python3 -m calc "1/3 + 1/6"
python3 -m calc "2 * (3 + 4)"
git log --oneline -1
```

It prints `1/2`, then `14`, and the publish commit, `vitrify: publish calc — generated U-001,
U-002, U-003, U-004`, whose message ends with the trailer `Vitrify-Run: <job>`.
`specs/calc/state.json` now records what each unit was generated from, each unit's code hash, and
the test key calc passed at. The run deleted its work branch, since it ended `Complete.`.

## 6. Run again

```sh
vitrify run
```

It prints its header, a plan in which calc is `clean`, and `Complete.`, within a second, with no
session and no command: every unit's code was
generated from its current spec, and calc passed at its current tree. Recorded results are trusted
by content; [concepts/state.md](../concepts/state.md) explains how.

## 7. Plan an edit

Reword a sentence in `specs/calc/contracts/C-002-token-stream.md` without changing what it means,
say "Tokens SHALL appear in input order." to "Tokens SHALL be emitted in input order.". Then:

```sh
vitrify plan
```

```text
1 SDD · generate 3 units · test 1 SDD · 0 blocked · harness claude
  calc   generate U-002 (C-002 changed), U-003 (C-002 changed), U-004 (C-002 changed)
         test: code changes
  uncommitted: specs/calc/contracts/C-002-token-stream.md → commit before vitrify run
```

A contract change regenerates every unit that consumes it: the tokenizer, the evaluator and the
command line all consume C-002. This one changes no behavior, so record the three units as
generated from their current spec instead:

```sh
vitrify stamp calc:U-002 calc:U-003 calc:U-004
vitrify plan
```

`stamp` prints `stamped calc U-002, U-003, U-004 in specs/calc/state.json`. calc now shows as
`clean`, with the contract and `specs/calc/state.json` on `uncommitted:` lines.
Commit both, and the next run has nothing to do. Use `stamp` only for edits that change no
behavior, and for code you wrote by hand to meet a spec edit.

## 8. Add a unit

The `new` command writes templates, giving a unit or contract the next free id:

```sh
vitrify new unit power --sdd calc
```

It writes `specs/calc/units/U-005-power.md`, prints its path and the next step, and leaves every
section for you to fill in. A real unit also needs
its contract and its tests; [write-an-sdd.md](write-an-sdd.md) covers them. Delete the file to
leave calc as it was.

For a project of your own, start with `vitrify new tdd <slug>` and
[write-a-tdd.md](write-a-tdd.md).

## Next

- [write-a-tdd.md](write-a-tdd.md) and [write-an-sdd.md](write-an-sdd.md): writing your own spec.
- [run-from-the-shell.md](run-from-the-shell.md): long runs, `nohup`, `status`, Ctrl-C and resuming.
- [fix-a-blocked-run.md](fix-a-blocked-run.md): when a run ends `Blocked.`.
- [reference/cli.md](../reference/cli.md): every command and its exit status.
