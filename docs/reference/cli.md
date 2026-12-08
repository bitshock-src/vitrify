# Command line

For anyone who runs vitrify, or reads what an agent ran: every command, what it reads and writes,
what it prints and its exit status. `vitrify <command> --help` prints the same facts from the
binary you have installed.

## Rules every command keeps

- **Set-up check.** Every command but `init` first checks that `vitrify init` has set the machine
  up (its `config.toml` exists) and refuses with exit 3, naming `vitrify init`, when it has not.
- **Settings first.** Every command, `init` included, reads the home and repository settings files
  before it does its work, so a file that does not parse stops every command alike, naming the file,
  the line and the fix. See [configuration.md](configuration.md).
- **Streams.** stdout carries data, stderr diagnostics. `--json` output is deterministic: fixed
  field order, sorted maps.
- **Errors name their fix.** An error is the last line of stderr, in the form
  `error: <cause> → <fix>`, where the fix is a command or an edit.
- **Inside a repository.** `plan`, `stamp`, `run`, `status` and `lint` read the repository around
  the working directory. Outside one they refuse alike, with exit 3:
  `error: <cwd> is not in a git repository → run vitrify inside a git repository (`git init` makes one)`.
- **No prompts** except `vitrify probe`, which asks before it writes.

| Exit | Meaning |
|---|---|
| 0 | the command did what it says; a run ended `Complete.` |
| 1 | an error: git, I/O or anything unexpected, or a usage error (a missing or unknown argument, a flag no command has); its cause is the last line of stderr |
| 2 | findings, a failed check, changes not applied, or a run that ended `Blocked.` |
| 3 | refused: a precondition does not hold, or a file is in the way |
| 130 | stopped by a signal |

`vitrify --help` prints the root help on stdout, the two ways in and the commands by task, and
exits 0; `vitrify --version` prints the version on stdout and exits 0. `vitrify` alone prints the
same help on stderr and exits 1.

| Task | Commands |
|---|---|
| Machine | [`init`](#vitrify-init) · [`probe`](#vitrify-probe) |
| Author | [`new`](#vitrify-new) · [`schema`](#vitrify-schema) · [`lint`](#vitrify-lint) · [`plan`](#vitrify-plan) · [`stamp`](#vitrify-stamp) |
| Build | [`run`](#vitrify-run) · [`status`](#vitrify-status) |
| Agents | [`brief`](#vitrify-brief) |

## vitrify init

`vitrify init [--json]`

Sets this machine up, once.

- **Reads** PATH, for git and the harness CLIs `claude`, `codex` and `opencode`; the repository's
  `.vitrify/config.toml`, when the working directory is inside a repository that has one.
- **Writes** `$VITRIFY_HOME/config.toml` (default `~/.vitrify/config.toml`) and nothing else. The
  file is written first with every setting at its default and the shipped role profiles, then again
  with the probe record, so a probe cut short leaves a working file. From then on the file is
  yours; only `vitrify probe` changes it, and only its `[probe]` tables.
- **Prints** one line per check, `ok:`, `FAIL:` or `untested:`, then the path written. With
  `--json`: `{ok, checks: [{status, text}], record}`.
- **Exit** 0 when every check passed; 2 when a check failed (the file is written all the same); 3
  when `config.toml` exists.

What is probed, and the record, are in [harnesses.md](harnesses.md).

```text
$ vitrify init
ok: git version 2.47.1
ok: claude 2.1.332 (Claude Code): claude -p --output-format stream-json --verbose, prompt on stdin
ok: claude generate: --model opus --effort medium --permission-mode acceptEdits …
ok: claude repair: --model opus --effort high --permission-mode acceptEdits …
ok: claude judge: --model best --effort xhigh --tools ""
untested: codex: not found on PATH
untested: opencode: not found on PATH
wrote /home/you/.vitrify/config.toml with every setting at its default and this probe
```

## vitrify probe

`vitrify probe [-y] [--json]`

Probes git, each harness and each role again, as `init` does, then shows each change to the probe
record and asks before writing it. Run it after upgrading git or a harness, or signing in again.

- **Reads** `$VITRIFY_HOME/config.toml` (the roles are probed with that file's profiles), the
  repository's `.vitrify/config.toml`, PATH.
- **Writes** the `[probe]` tables of `$VITRIFY_HOME/config.toml`, after asking; with `-y`
  (`--yes`), without asking. A closed stdin, or any answer but `y` or `yes`, changes nothing. Every
  line outside the `[probe]` tables is kept byte for byte.
- **Prints** one line per check, one `change: <key>: <old> → <new>` line per change, the question
  `apply <n> changes to <path>? [y/N]` on stderr, then what was written (`updated …`,
  `nothing changed in …` or `no changes to …`). With `--json`:
  `{ok, checks, record, changes, applied}` on stdout, the change lines on stderr.
- **Exit** 0 when every check passed and the record is current or was updated; 2 when a check
  failed or the changes were not applied; 3 when the machine is not set up.

```sh
vitrify probe
vitrify probe -y
```

## vitrify brief

`vitrify brief [<task>] [--part <n>]`

Prints the brief index, or one brief: the procedures a coding agent follows, and the prompts a run
gives its sessions. The briefs are part of the binary; settings they name are filled in when they
print.

- **Reads** nothing on disk but the settings.
- **Writes** nothing.
- **Prints** the index (each brief, who reads it and when), or the brief, in a frame: the first
  line gives its length and its end line, and the last line is that end line. A brief longer than
  10 KiB or 250 lines prints in parts at its `##` headings; part 1 lists every part, and each
  part's end line names the next `--part`.
- **Exit** 0; 3 for an unknown task or a part that does not exist.

The tasks are `author`, `change`, `run`, `generate`, `repair` and `judge`. A brief is read whole,
to its end line: never cut with `head`, `tail` or `grep`.

```sh
vitrify brief
vitrify brief author --part 2
```

## vitrify schema

`vitrify schema [sdd|tdd] [--part <n>]`

Prints the SDD schema (the default) or the TDD schema, in the frame `vitrify brief` uses, in
parts when it is longer than 10 KiB or 250 lines. The schemas are the rules of the spec formats;
these docs link to them rather than repeat them.

- **Reads** nothing on disk but the settings (`lint.readset_budget_bytes` and, for the TDD
  schema, `authoring.approval` are filled in).
- **Writes** nothing.
- **Exit** 0; 3 for a part that does not exist.

```sh
vitrify schema
vitrify schema tdd
vitrify schema sdd --part 2
```

## vitrify new

`vitrify new <tdd|sdd|unit|contract> <name> [--sdd <slug>]`

Writes a template. `<name>` is a slug, `[a-z0-9-]+`.

| Kind | Writes |
|---|---|
| `tdd` | `<name>.md` in the current directory |
| `sdd` | the bundle `<name>/` in the current directory: `sdd.md` and `decisions.md`; its `tdd:` is the relative path to the TDD whose slug is `<name>` when the working tree has one, else `../<name>.md` |
| `unit` | `<bundle>/units/U-###-<name>.md` |
| `contract` | `<bundle>/contracts/C-###-<name>.md` |

The bundle of a unit or contract is the SDD `--sdd` names, or the repository's only SDD. Its id is
one more than the highest among the bundle's files and the units of its `state.json`, so an id is
never reused.

- **Prints** the created paths on stdout, relative to the current directory; the next step on
  stderr.
- **Exit** 0; 3 when a file or directory exists, `<name>` is not a slug, or `--sdd` is needed and
  missing or unknown.

```text
$ vitrify new unit tokens --sdd calc
specs/calc/units/U-005-tokens.md
next: fill specs/calc/units/U-005-tokens.md per `vitrify schema sdd`, then vitrify lint
```

## vitrify lint

`vitrify lint [--json]`

Runs the authoring checks L1 to L8 over every SDD in the working tree.

- **Reads** every SDD of the working tree, uncommitted edits and untracked files that git does not
  ignore included, through a temporary index; the TDDs they name; `lint.readset_budget_bytes`.
- **Writes** nothing.
- **Prints** one line per finding, `<slug>: [L3] <subject>: <cause> → <fix>`; a note is tagged
  `[L5 note]`, `[L7 note]` or `[note]`. With no error the last line is `lint clean: <n> SDDs`. With `--json`:
  `{clean, sdds, errors, notes, findings: [{slug, check, subject, cause, fix, severity}]}`.
- **Exit** 0 with no error (notes alone are clean); 2 with an error.

| Check | Finds |
|---|---|
| L1 Format | front matter that does not parse; a `schema_version` other than 3.0; a missing key; a malformed or duplicate id or file name; a slug two SDDs share; a `state.json` that does not parse |
| L2 Scope | scope roots shared between SDDs; an SDD directory inside a scope root; `tests:` or `unmanaged:` outside the scope roots, or overlapping each other |
| L3 Ownership | two units' `owns` globs that can match one path; an `owns` glob outside the scope roots or overlapping `unmanaged`; a file under a scope root that is not owned, not a test and not `unmanaged` |
| L4 References | a `consumes` entry that does not resolve; a `Producer:` naming no unit; an Active SDD consuming a contract of, or depending on, a Draft SDD; an unknown `depends_on` slug; a cycle among SDDs, reported in every SDD on it as the path that closes it |
| L5 Reading set | a reading set over budget; a note when it is over 90% of it |
| L6 Coverage | a requirement no row covers; a unit or contract missing a region |
| L7 Questions | an `OPEN(Q-###)` naming no entry; a note for each unit an open question blocks |
| L8 TDD and commands | a `tdd:` naming no file; an Active SDD whose TDD is not Approved; a missing command key |
| note | `inputs` left out: any change outside the scope roots re-tests the SDD |

An SDD at another schema version gets its L1 findings only. What each rule requires is in
`vitrify schema`.

```text
$ vitrify lint
calc: [L6] U-003.R4: is covered by no Verification row → add R4 to a row's Covers, or add a row that covers it
```

## vitrify plan

`vitrify plan [--json]`

Shows what a run would do now, from the working tree, so the effect of an edit shows before it is
committed.

- **Reads** the working tree's specs, uncommitted edits included, through a temporary index; each
  SDD's `state.json`; the SDD graph; `refs/vitrify/work`; the probe record; `run.workers`,
  `lint.readset_budget_bytes`, `harness.preferred`.
- **Writes** nothing.
- **Prints** a headline (SDDs, units to generate, SDDs to test, blocked lines, the harness, or
  `harness none → vitrify probe`), then one line per SDD in graph order: `generate` with each unit
  and why, `test: <reason>`, `clean`, `draft` or `blocked`. Then `blocked` lines, `note` lines
  (reading-set headroom, `inputs` left out, a higher `run.workers` when more units need code than
  run at once, no Active SDD), a `graph` line, a `supplied` line for units the work branch carries
  over, and an `uncommitted:` line per file under an SDD directory that differs from `HEAD`. With
  `--json`: `{counts, harness, sdds, blocked, notes, graph, supplied, uncommitted}`.
- **Exit** 0; 3 when a spec cannot be read (an `sdd.md` at another schema version, a `state.json`
  that does not parse, a bundle file that cannot be read).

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

A test line names, after `· dirty`, the units whose own files changed without their spec changing:
their rows run too. `api → calc` reads "api's commands read calc's code".

## vitrify stamp

`vitrify stamp <slug>:U-### … | --sdd <slug>`

Records units as generated from their current spec: for code written by hand, and for spec edits
that change no behavior. The unit then needs no session; its SDD is still tested when its test key
moved.

- **Reads** the working tree's specs, each unit's reading set and the pre-written tests its rows
  name, the files its `owns` match, and the SDD's `state.json`.
- **Writes** each stamped SDD's `state.json` in the working tree, created when absent: the unit's
  trace, and its recorded question cleared. Nothing is committed; commit it with the change.
- **Prints** `stamped <slug> <ids> in <path>` per SDD, then the next step.
- **Exit** 0; 2 when a named unit owns no file yet (nothing is written); 3 for a name that is not
  `<slug>:U-###`, or an unknown SDD or unit.

```sh
vitrify stamp calc:U-004 calc:U-005
vitrify stamp --sdd calc
```

## vitrify run

`vitrify run`

Generates, tests, repairs and publishes every Active SDD that needs it. What happens inside is in
[concepts/runs.md](../concepts/runs.md).

- **Reads** every SDD at the mainline head from git objects, never the working tree; each
  `state.json`; the probe record; the settings.
- **Writes** `refs/vitrify/work` (kept after `Blocked.`, deleted after `Complete.`); mainline, one
  commit per published SDD, pushed to `origin` when there is one, never forced; the run directory
  `.vitrify/runs/<job>/`; the session pool and test checkouts under `run.worktree_dir`.
- **Prints** the header, then the plan as `vitrify plan` prints it; then, when stdout is a
  terminal, one line per event (`HH:MM:SS` and the event, as `vitrify status --follow` shows it);
  then the report, which starts `Complete.`, `Blocked.`, `Interrupted.` or `Failed.`. With nothing
  to do, the header and the plan are followed by `Complete.` alone. A primary checkout left behind
  is a `note` line of the report; warnings go to stderr, such as a process group still alive at
  the end: `warning: process group <pgid> is still alive (<label>) → kill -TERM -- -<pgid>`.
- **Exit** 0 `Complete.`; 1 `Failed.`, its cause on the last line of stderr, such as a harness that
  stopped working; 2 `Blocked.`; 3 refused; 130 `Interrupted.`.

```text
run-20261127T101500Z-p4242 · mainline main on origin · harness claude · 20 workers · 8 jobs
Watch: vitrify status --follow
```

`on origin` appears when publishing pushes to `origin`; the job count is `run.jobs` with 0
resolved to the number of cores.

It refuses, before anything runs, when: a run is in progress; mainline cannot be resolved (a
detached primary checkout and no `mainline` setting) or its branch has no commit; a file under an
SDD directory differs from `HEAD`, or the primary checkout is left behind (see below); a spec file at the mainline head cannot be read (an SDD whose
`schema_version` is not 3.0, a `state.json` that does not parse, a bundle file that cannot be
read); there is no Active SDD; the SDDs form a cycle; `harness.preferred` names no harness or one
not recorded as working, or no working harness is recorded. Each refusal and its fix is in
[troubleshooting.md](troubleshooting.md#run-refusals).

Every run first catches a primary checkout left behind by an earlier run up to mainline. When
something is still in the way and it shows as an uncommitted file, the run refuses with exit 3 and
`error: the primary checkout still holds <short>: <paths> in the way → move them aside and run
`git read-tree -m -u <from> HEAD`, or run vitrify again`; otherwise it warns on stderr and goes on.

Ctrl-C, SIGTERM and SIGHUP stop every session and test command by process group, keep the work
branch, write the run record, free the lock and exit 130; a second signal exits at once. A signal
the run was started ignoring stays ignored, so this outlives its terminal:

```sh
nohup vitrify run > vitrify-run.log 2>&1 &
```

Every setting of [configuration.md](configuration.md#settings) shapes a run.

## vitrify status

`vitrify status [--follow] [--json]`

Shows the current or last run of this repository.

- **Reads** the newest directory under `.vitrify/runs/`: its `run.json` and `events.jsonl`, and the
  run lock.
- **Writes** nothing.
- **Prints** the job and its state, then each SDD's phase and test passes, the sessions in flight,
  the failing steps with their logs, and the report once the run has ended. Before any run:
  `no run yet → vitrify run`. With `--json`: `run.json` as it is ([formats.md](formats.md#runjson)),
  or `null`. With `--follow`: every event of the run from its start, one line each, then each
  event as it is appended, and the report once the run ends; with `--json` too, each event's JSON
  line and no report.
- **Exit** 0. With `--follow`, the run's own exit status (0 `Complete.`, 1 `Failed.`, 2 `Blocked.`,
  130 `Interrupted.`), so a background `vitrify status --follow` ends when the run
  does; 1 when the run turns out dead. Outside a repository it refuses with exit 3.

A run whose lock is free but whose record says it is running is dead: `status` says so, and prints
each of its process groups still alive with the `kill` command that ends it
([troubleshooting.md](troubleshooting.md#a-dead-run)).

```sh
vitrify status
vitrify status --follow
```
