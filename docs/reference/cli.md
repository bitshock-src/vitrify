# Command line

For anyone who runs vitrify, or reads what an agent or a session ran: every command, what it reads
and writes, what it prints and its exit status. `vitrify <command> --help` prints the same facts
from the binary you have installed.

## Rules every command keeps

- **Set-up check.** Every command but `init`, `check` and `note` first checks that `vitrify init`
  has set the machine up (its `config.toml` exists) and refuses with exit 3, naming `vitrify init`,
  when it has not.
- **Settings first.** Every command but `check` and `note`, `init` included, reads the home and
  repository settings files before it does its work, so a file that does not parse stops every
  command alike, naming the file, the line and the fix. See [configuration.md](configuration.md).
  `check` and `note` serve a session through the run that started it, and use that run's settings.
- **Streams.** stdout carries data, stderr diagnostics. `--json` output is deterministic: fixed
  field order, sorted maps.
- **Errors name their fix.** An error is the last line of stderr, in the form
  `error: <cause> → <fix>`, where the fix is a command or an edit.
- **Inside a repository.** `plan`, `stamp`, `run`, `status`, `lint`, `repair`, `edit` and `land`
  read the repository around the working directory. Outside one they refuse alike, with exit 3:
  `error: <cwd> is not in a git repository → run vitrify inside a git repository (`git init` makes one)`.
- **One at a time.** `run`, `repair`, `edit` and `land` hold the repository's run lock while they
  work; each refuses with exit 3, `error: a run is in progress → vitrify status`, while another
  holds it.
- **No prompts** except `vitrify probe`, which asks before it writes.

| Exit | Meaning |
|---|---|
| 0 | the command did what it says; a run ended `Complete.`; every repair session reported done |
| 1 | an error: git, I/O or anything unexpected, or a usage error (a missing or unknown argument, a flag no command has); its cause is the last line of stderr |
| 2 | findings, a failed or cut-off check, changes not applied, a repair session that did not report done, or a run that ended `Blocked.` |
| 3 | refused: a precondition does not hold, or a file is in the way |
| 130 | stopped by a signal |

`vitrify --help` prints the root help on stdout, the two ways in and the commands by task, and
exits 0; `vitrify --version` prints the version on stdout and exits 0. `vitrify` alone prints the
same help on stderr and exits 1.

| Task | Commands |
|---|---|
| Machine | [`init`](#vitrify-init) · [`probe`](#vitrify-probe) |
| Author | [`new`](#vitrify-new) · [`schema`](#vitrify-schema) · [`lint`](#vitrify-lint) · [`plan`](#vitrify-plan) · [`stamp`](#vitrify-stamp) |
| Build | [`run`](#vitrify-run) · [`status`](#vitrify-status) · [`repair`](#vitrify-repair) · [`edit`](#vitrify-edit) · [`land`](#vitrify-land) |
| Session | [`check`](#vitrify-check) · [`note`](#vitrify-note) |
| Agents | [`brief`](#vitrify-brief) |

The Build commands after `status` are the attending agent's: they fix code that exists only on the
work branch, or delegate the fix. The Session commands run inside a session that `vitrify run` or
`vitrify repair` started, through its check tool.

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

What is probed, the check-tool boundary each role is probed for, and the record, are in
[harnesses.md](harnesses.md).

```text
$ vitrify init
ok: git version 2.47.1
ok: claude 2.1.332 (Claude Code): claude -p --output-format stream-json --verbose, prompt on stdin
ok: claude generate: --model opus --effort medium --tools Read,Write,Edit,Glob,Grep,Bash,Agent … · check tool works
ok: claude repair: --model opus --effort high --tools Read,Write,Edit,Glob,Grep,Bash,Agent … · check tool works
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

`vitrify brief [<task>] [--part <n>] [--variant <lean|strict>]`

Prints the brief index, or one brief: the procedures a coding agent follows, and the prompts a run
gives its sessions. The briefs are part of the binary; settings they name are filled in when they
print.

- **Reads** nothing on disk but the settings.
- **Writes** nothing.
- **Prints** the index (each brief, who reads it and when, and what prints in parts), or the brief,
  in a frame: the first line gives its length and its end line, and the last line is that end
  line. A brief longer than 10 KiB or 250 lines prints in parts at its `##` headings; every part
  lists all the parts, and each part's end line names the next `--part`.
- **`--variant`**, for the session briefs `generate` and `repair` only: `lean` (the default), the
  variant for frontier models, or `strict`, for smaller ones. Either prints with the text of every
  tool a session may have. A role profile's `brief` key picks the variant a run's sessions get.
- **Exit** 0; 3 for an unknown task, a part that does not exist, or `--variant` with a brief that
  has no variants.

The tasks are `author`, `change`, `run`, `generate` and `repair`. A brief is read whole, to its end
line, before acting on any of it: never cut the first read with `head`, `tail`, `grep` or `sed -n`.
Once it has been read whole, grep a file it was saved to for what is needed again.

```sh
vitrify brief
vitrify brief author --part 2
vitrify brief generate --variant strict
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
  `[L1 note]`, `[L5 note]`, `[L7 note]` or `[note]`. With no error the last line is
  `lint clean: <n> SDDs`. With `--json`:
  `{clean, sdds, errors, notes, findings: [{slug, check, subject, cause, fix, severity}]}`.
- **Exit** 0 with no error (notes alone are clean); 2 with an error.

| Check | Finds |
|---|---|
| L1 Format | front matter that does not parse; a `schema_version` other than 4.0; a 4.0 unit with `## Implementation`; a missing key; a malformed or duplicate id or file name; a slug two SDDs share; a `state.json` that does not parse, or of an older format; a note for a `decisions.md` without a final newline |
| L2 Scope | scope roots shared between SDDs; an SDD directory inside a scope root; `tests:` or `unmanaged:` outside the scope roots, or overlapping each other |
| L3 Ownership | two units' `owns` globs that can match one path; an `owns` glob outside the scope roots or overlapping `unmanaged`; a file under a scope root that is not owned, not a test and not `unmanaged` |
| L4 References | a `consumes` entry that does not resolve; a `Producer:` naming no unit; an Active SDD consuming a contract of, or depending on, a Draft SDD; an unknown `depends_on` slug; a cycle among SDDs, reported in every SDD on it as the path that closes it |
| L5 Reading set | a reading set over budget; a note when it is over 90% of it |
| L6 Coverage | a requirement no row covers; a unit without `## Requirements` or `## Verification`; a contract missing a region |
| L7 Questions | an `OPEN(Q-###)` naming no entry; a note for each unit an open question blocks |
| L8 TDD and commands | a `tdd:` naming no file; an Active SDD whose TDD is not Approved; a missing command key (`check` is optional) |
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
  that does not parse or is of an older format, a bundle file that cannot be read).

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
  trace, and its recorded questions cleared. Nothing is committed; commit it with the change.
- **Prints** `stamped <slug> <ids> in <path>` per SDD, then the next step.
- **Exit** 0; 2 when a named unit owns no file yet (nothing is written); 3 for a name that is not
  `<slug>:U-###`, or an unknown SDD or unit.

```sh
vitrify stamp calc:U-004 calc:U-005
vitrify stamp --sdd calc
```

## vitrify run

`vitrify run [--handoff]`

Generates, tests, repairs and publishes every Active SDD that needs it. What happens inside is in
[concepts/runs.md](../concepts/runs.md).

- **Reads** every SDD at the mainline head from git objects, never the working tree; each
  `state.json`; `refs/vitrify/work` and the kept work under `refs/vitrify/partial/`; the probe
  record; `.vitrify/durations.json`; the settings.
- **Writes** `refs/vitrify/work` (kept after `Blocked.`, deleted after `Complete.`); mainline, one
  commit per published SDD, pushed to `origin` when there is one, never forced; kept work under
  `refs/vitrify/partial/` for each session that ends without landing; the run directory
  `.vitrify/runs/<job>/` (events, `run.json`, the report, session and test logs, a handoff bundle
  per SDD blocked with a failing test pass, the notes logs); `.vitrify/durations.json`; the session
  pool and test checkouts under `run.worktree_dir`.
- **Prints** the header, the `Roles:` line with each role's model, effort and brief, and
  `Watch: vitrify status --follow`, then the plan as `vitrify plan` prints it; then, when stdout is
  a terminal, one line per event (`HH:MM:SS` and the event, as `vitrify status --follow` shows it);
  then the report, which starts `Complete.`, `Blocked.`, `Interrupted.` or `Failed.`. With nothing
  to do, the header and the plan are followed by `Complete.` alone. A primary checkout left behind
  is a `note` line of the report; warnings go to stderr, such as a process group still alive at
  the end: `warning: process group <pgid> is still alive (<label>) → kill -TERM -- -<pgid>`.
- **Exit** 0 `Complete.`; 1 `Failed.`, its cause on the last line of stderr, such as a harness that
  stopped working (`error: the harness fails: <last line of stderr> → vitrify probe`); 2
  `Blocked.`; 3 refused; 130 `Interrupted.`.

```text
run-20261127T101500Z-p4242 · mainline main on origin · harness claude · mode repair · 20 workers · 8 jobs
Roles: generate opus/medium lean · repair opus/high lean
Watch: vitrify status --follow
```

`on origin` appears when publishing pushes to `origin`; the mode is `repair`, or `handoff` with
`--handoff`; the job count is `run.jobs` with 0 resolved to the number of cores.

A failing test pass is acted on once the SDD's upstream SDDs pass. It is always attributed and
counted, and its units are the leads of the SDD's line in the report. Then:

- **A plain run** starts one repair session for the SDD, which reads the whole failure and may
  change every path a unit of the SDD or of its upstream SDDs owns; the SDD is tested again after
  it lands. Once `run.repair_cycles` repairs are spent, the next failing pass blocks the SDD:
  `repair budget spent after <n> test passes: <failing steps>`. A repair that changed nothing,
  ended blocked, or failed twice blocks it too.
- **With `--handoff`** no repair session starts: the SDD is blocked at its first failing pass
  acted on, with the cause `handed off: <failing steps>`. Generation, testing and publishing of
  every other SDD go on, and the run ends `Blocked.`.

Either way an SDD blocked with a failing pass gets its handoff bundle,
`.vitrify/runs/<job>/handoff/<slug>.md` and `.json`, which the report's line names
([formats.md](formats.md#the-handoff-bundle)). The agent attending the run then fixes the code
([`vitrify edit`](#vitrify-edit) and [`vitrify land`](#vitrify-land)), delegates the fix
([`vitrify repair`](#vitrify-repair)), changes the spec (`vitrify brief change`), or asks the human;
the next `vitrify run --handoff` tests what landed.

An SDD is not tested while one of its units has no code on the work branch because its session
failed or named a cause in the machine; it is blocked instead, naming the unit and the cause, as
in `U-003 has no code: session failed twice: stopped: output silent for 300 s · log …`. A session
has no time limit: it is stopped only when its output stays silent for `run.stall_seconds`
([harnesses.md](harnesses.md#no-time-limit)), and a session that ends without landing keeps its
work for the next session of its unit or SDD.

It refuses, before anything runs, when: a run is in progress; mainline cannot be resolved (a
detached primary checkout and no `mainline` setting) or its branch has no commit; a file under an
SDD directory differs from `HEAD`, or the primary checkout is left behind (see below); a spec file
at the mainline head cannot be read (an SDD whose `schema_version` is not 4.0, a `state.json` that
does not parse or is of an older format, a bundle file that cannot be read); there is no Active
SDD; the SDDs form a cycle; `harness.preferred` names no harness or one not recorded as working, or
no working harness is recorded. Each refusal and its fix is in
[troubleshooting.md](troubleshooting.md#run-refusals).

Every run first catches a primary checkout left behind by an earlier run up to mainline. When
something is still in the way and it shows as an uncommitted file, the run refuses with exit 3 and
`error: the primary checkout still holds <short>: <paths> in the way → move them aside and run
`git read-tree -m -u <from> HEAD`, or run vitrify again`; otherwise it warns on stderr and goes on.

Ctrl-C, SIGTERM and SIGHUP stop every session and test command by process group, keep the work
branch and each stopped session's work, write the run record, free the lock and exit 130; a
second signal exits at once. A signal the run was started ignoring stays ignored, so this outlives
its terminal:

```sh
nohup vitrify run --handoff > vitrify-run.log 2>&1 &
```

Every setting of [configuration.md](configuration.md#settings) shapes a run.

## vitrify status

`vitrify status [--follow] [--json]`

Shows the current or last run of this repository.

- **Reads** the newest `run-` directory under `.vitrify/runs/`: its `run.json` and `events.jsonl`,
  and the run lock; the session logs, for how long each session in flight has been quiet.
- **Writes** nothing.
- **Prints** the job and its state, the run's line (started, pid, mainline, harness, workers, jobs
  and mode), then each SDD's phase and test passes, the sessions in flight with how long each has
  been quiet (`quiet 2m10s`), the failing steps with their logs, the handoff bundles written so
  far, and the report once the run has ended. Before any run: `no run yet → vitrify run`. A run
  an older vitrify recorded gets one line,
  `<job>  recorded by an older vitrify (format 1); this vitrify reads format 2`, and nothing more.
  With `--json`: `run.json` as it is ([formats.md](formats.md#runjson)), or `null`. With
  `--follow`: every event of the run from its start, one line each, then each event as it is
  appended, and the report once the run ends; with `--json` too, each event's JSON line and no
  report.
- **Exit** 0. With `--follow`, the run's own exit status (0 `Complete.`, 1 `Failed.`, 2 `Blocked.`,
  130 `Interrupted.`), so a background `vitrify status --follow` ends when the run does; 1 when
  the run turns out dead or was recorded by an older vitrify. Outside a repository it refuses with
  exit 3.

A run whose lock is free but whose record says it is running is dead: `status` says so, and prints
each of its process groups still alive with the `kill` command that ends it
([troubleshooting.md](troubleshooting.md#a-dead-run)).

```sh
vitrify status
vitrify status --follow
```

## vitrify repair

`vitrify repair <target>… [--hint <text>]`

Runs repair sessions on the work branch's head, for an agent that delegates a fix. A target is
`<slug>`, for one SDD's whole failure with a run's repair scope (every path a unit of the SDD or of
its upstream SDDs owns), or `<slug>:<U-###>`, for one unit's owned paths, with its reading set
inline. The failure each session reads comes from the newest handoff bundle of its SDD; `--hint`
reaches every session's prompt as what the agent found. Sessions run side by side, `run.workers` at
a time, and each lands as a run lands it. It neither tests nor publishes, and appends no question
to `decisions.md`: the agent relays them.

- **Reads** `refs/vitrify/work` (it needs one) and the SDDs at its head; the newest handoff bundle
  of each target's SDD among the run directories (its failing steps, leads and earlier sessions);
  the kept work under `refs/vitrify/partial/`; `.vitrify/durations.json`; the settings; the probe
  record.
- **Writes** `refs/vitrify/work`: one commit per session that landed (`vitrify: repair <slug> (…)`
  or `vitrify: repair <slug>:<U-###>`); kept work under `refs/vitrify/partial/` for a session that
  did not land; the session pool's worktrees; `.vitrify/runs/repair-<UTC>-p<pid>/`, with its
  events, prompts, logs and notes. Never mainline, never `decisions.md`.
- **Prints** a first line, `<job> · <n> session(s) on refs/vitrify/work at <short>`, then each
  session's report: `<subject> (repair): <outcome>` (`done`, `blocked on questions`,
  `blocked by the environment: …`, `blocked: the fix lies elsewhere: …`, `failed: …` or
  `cut off`), then its `landed:`, `dropped:`, `conflict:`, `question:`, `notes:`, `decision:` and
  `problem:` lines and the work it kept; last,
  `next: vitrify run --handoff tests what landed; relay any question to the human; logs: <dir>`.
- **Exit** 0 when every session reported done; 2 when one ended blocked, failed or cut off; else 1
  when one hit an error; 3 refused; 130 interrupted, each session keeping its work.

It refuses when: a run, or another of these commands, is in progress; there is no work branch;
a target names no SDD or unit on the work branch; a target's SDD is not Active; no handoff bundle
records a failure of a target's SDD (a unit target with `--hint` needs none); no working harness is
recorded; git is older than 2.38.

```sh
vitrify repair calc
vitrify repair calc lib --hint "the tokenizer drops a leading minus"
vitrify repair calc:U-003
```

## vitrify edit

`vitrify edit [--discard]`

Makes or resets the edit worktree, `<run.worktree_dir>/edit`, at the work branch's head, and prints
its path. An agent fixes code that exists only on the work branch there, checks it with the SDD's
own commands in that worktree, and lands it with `vitrify land`. A fix that changes a contract or a
requirement goes through `vitrify brief change` instead.

- **Reads** `refs/vitrify/work` (it needs one), the edit worktree.
- **Writes** the edit worktree, made or reset at the work branch's head; with `--discard`, its
  changes that did not land are dropped first.
- **Prints** the edit worktree's path.
- **Exit** 0; 3 refused: a run is in progress, there is no work branch, or the edit worktree holds
  changes that did not land (`vitrify land` lands them, `vitrify edit --discard` drops them).

```sh
vitrify edit
vitrify edit --discard
```

## vitrify land

`vitrify land [-m <why>] [--dry-run]`

Lands the edit worktree's changes on the work branch, all or nothing, as a hand fix. The next run,
with `--handoff` or without, tests what landed, and its publish names the units `fixed by hand`.

- **Reads** the edit worktree and its changes; `refs/vitrify/work` and the SDDs at its head.
- **Writes** `refs/vitrify/work`: one commit, `vitrify: hand fix <slug>:<U-###>, …`, with `-m`
  (`--message`) as its body and the `Vitrify-Base` trailer. In each touched SDD's `state.json` it
  records the current trace of every unit it touches, since a hand fix meets the current spec, and
  clears any question the unit was parked on. It deletes those units' kept work, then resets the
  edit worktree to the new head.
- **Prints** `landed: <path> (<slug>:<U-###>)` per path, then
  `<short> on refs/vitrify/work · next: vitrify run --handoff tests it`. With `--dry-run`, after
  the same checks: `would land: <path> (<slug>:<U-###>)` per path and the commit's subject,
  `as: vitrify: hand fix …`, landing nothing. With no change: `nothing to land: the edit worktree
  has no changes`.
- **Exit** 0 landed, or nothing to land; 1 on an error; 3 refused.

Every changed path must be owned by a unit of an Active SDD. Otherwise it refuses, naming each path
and where it belongs: a spec file or a pre-written test changes through `vitrify brief change`, and
an input outside every scope root is committed on mainline. A path another landing changed on the
work branch since `vitrify edit` is a conflict and refuses the landing: keep the edit aside, run
`vitrify edit --discard`, and make it again. It also refuses while a run is in progress, when there
is no work branch or no edit worktree, and when the work branch moved while it landed.

```sh
vitrify land -m "the evaluator divided before checking for zero"
vitrify land --dry-run
```

## vitrify check

`vitrify check [<label>] [-- <command>…]`

Run by a session, through its check tool: it checks the session's own work, through the run that
started it, under the run's caps. Outside a session of `vitrify run` or `vitrify repair` it refuses
with exit 3: run the SDD's commands yourself, in its checkout.

- `vitrify check` previews the landing, then runs the SDD's `check` command, when it has one, on the
  session's owned files that exist (for a repair of a whole SDD, the owned files it changed),
  shell-quoted after it. It is always fast.
- `vitrify check <label>` runs one command the prompt lists, by its label: `bootstrap`, `build`,
  `lint`, `test` (each one the SDD does not set to `none`), or a row as `<U-###>.<n>`, the unit's
  n-th Verification row.
- `vitrify check -- <command>` runs a narrowed command, such as one test file. A command of more
  than one word is shell-quoted word by word; one word is run as written. A command that runs git
  is refused: landing owns the work branch.

Every command runs under `sh -c` in the session's worktree, with `VITRIFY_TEST_CHECKOUT` set to the
SDD's test checkout, holds one token of the run's command pool while it runs, and is cut off at
`run.check_seconds`. A label whose last duration (`.vitrify/durations.json`) is over the cap is
refused, since the test phase runs it after landing. The run records each check, refused ones
included, as a `check` event.

- **Reads** `VITRIFY_CONTROL` and `VITRIFY_SESSION`, which the run sets for each session; the
  session's worktree; through the run's control socket, the session's context (its SDD, owned
  paths, labels with their last durations, and the cap) and what would land.
- **Writes** nothing in the worktree; the run records the check.
- **Prints** without a label: `will land: <path>` per changed path that will land (`(new file)`
  after an untracked one), or `will land: nothing has changed yet`; `dropped:   <path>: <why>` per
  path that will be dropped; then the SDD's check command, labelled `check`, or
  ``the SDD has no check command; `vitrify check <label>` runs its commands``. Each command prints
  a line `vitrify check <label>:` with the command in backticks, its output tail (the last 200
  lines, at most 16 KiB), then the same prefix with `exit <n> · <duration>`. A command cut off ends
  with `cut off: it ran past the <cap> cap; …` instead, and one refused for its duration prints
  only `refused: took <duration> in the last test pass, over the <cap> cap; …` after the prefix.
- **Exit** 0 the check passed; 1 an error, such as a run that cannot be reached; 2 the check
  failed or was cut off, or a path would be dropped; 3 refused: outside a session, an unknown label
  (the error lists the known ones), a command that runs git, a label whose last run took longer
  than the cap, or a label and a command both given.

`vitrify check --probe` answers the probe's boundary check: it leaves a mark beside the control
socket the probe named, showing that a session's shell reached it with `VITRIFY_CONTROL` and
`VITRIFY_SESSION`, says so on stdout, and exits 0; without those variables it refuses with exit 3
([harnesses.md](harnesses.md#what-init-and-probe-check)).

```sh
vitrify check
vitrify check test
vitrify check U-003.1
vitrify check -- python3 -m unittest tests/test_tokenizer.py
```

## vitrify note

`vitrify note [<text>…]`

Run by a session, through its check tool: it leaves a note for the sessions after it, or reads the
notes. Its words are joined into one note. Outside a session of `vitrify run` or `vitrify repair` it
refuses with exit 3.

- **Reads** `VITRIFY_CONTROL` and `VITRIFY_SESSION`; through the run's control socket, the notes
  log of the session's SDD and its upstream SDDs.
- **Writes** with a text, one entry of the SDD's notes log,
  `.vitrify/runs/<job>/notes/<slug>.jsonl`, which the run records as a `noted` event
  ([formats.md](formats.md#the-notes-log)).
- **Prints** with a text, `noted`; without one, the notes, newest last, at most 8 KiB, each as
  `- <by> <kind>: <text>`, or `no notes yet`.
- **Exit** 0; 1 on an error, such as a run that cannot be reached; 3 refused: outside a session.

Every later generate or repair prompt for the SDD, or for one downstream of it, shows the notes.

```sh
vitrify note "the evaluator indexes tokens, so U-002 keeps them in a list"
vitrify note
```
