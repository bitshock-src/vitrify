# Formats

For anyone who reads vitrify's records with their own tools, or needs to know exactly why a record
holds or not: `state.json`, the hash recipes byte for byte, the run directory and its files, the
handoff bundle, the notes log, `durations.json`, the work branch and the work kept on it. Why these
records exist is in [concepts/state.md](../concepts/state.md). The spec formats themselves are in
`vitrify schema`.

| Record | Format | Where |
|---|---|---|
| `state.json` | `format: 4` | beside each `sdd.md`, committed |
| `events.jsonl` | `format: 2`, on its `run-started` event | `.vitrify/runs/<job>/` |
| `run.json` | `format: 2` | `.vitrify/runs/<job>/` |
| handoff bundle | `format: 1` | `.vitrify/runs/<job>/handoff/<slug>.json` |
| `durations.json` | `format: 1` | `.vitrify/durations.json`, machine-local |
| notes log | none: written and read by one run | `.vitrify/runs/<job>/notes/<slug>.jsonl` |

vitrify 0.11.0 reads none of the older formats and migrates nothing. A `state.json` of format 3 is
refused with its fix (below). An `events.jsonl` or `run.json` of 0.10.0 has no format and counts as
format 1: `vitrify status` names it as recorded by an older vitrify and shows nothing more of it. A
`durations.json` of another format is replaced.

## state.json

One per SDD, beside its `sdd.md`. Written only by vitrify: on the work branch when a session's work
or a hand fix lands (the traces of the units it landed), on mainline at publish (traces, code
hashes, the test record and questions), and in the working tree by `vitrify stamp` (traces, with
any recorded question cleared).

```json
{
  "format": 4,
  "test": {
    "key": "77aa01f3b9c2",
    "run": "run-20261127T101500Z-p4242",
    "seconds": 512
  },
  "units": {
    "U-004": {
      "code": "a1b2c3d4e5f6",
      "trace": {
        "C-001": "77de10a4c0e85b0f1f3c4d6e8a9b2c1d0e3f4a5b",
        "payments:C-004": "c41a7b02d93e6f5a8b1c0d2e4f6a8b9c1d3e5f70",
        "sdd.md": "3f1c9e5d7b2a4c6e8f0a1b3c5d7e9f1a2b4c6d8e",
        "tests/checkout/acceptance/test_cart.py": "5d2e81f0a3b5c7d9e1f2a4b6c8d0e2f3a5b7c9d1",
        "unit": "9a0b44c1e2d3f4a5b6c7d8e9f0a1b2c3d4e5f6a7"
      }
    },
    "U-006": {
      "blocked": [
        "Q-004",
        "Q-005"
      ],
      "trace": {
        "sdd.md": "3f1c9e5d7b2a4c6e8f0a1b3c5d7e9f1a2b4c6d8e",
        "unit": "e20d5a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f"
      }
    }
  }
}
```

| Field | Meaning |
|---|---|
| `format` | always `4` |
| `test.key` | the SDD's test key at its last passing test pass |
| `test.run` | the job id of the run that recorded it |
| `test.seconds` | that pass's wall clock, in whole seconds; it sets priority |
| `units.<U-###>.trace` | the files the unit's code was generated from, trace key → full git blob id |
| `units.<U-###>.code` | the unit's code hash when its SDD last passed; written at publish |
| `units.<U-###>.blocked` | every question (`Q-###`) a session raised about the unit, as a list; left out when empty |

The bytes are canonical: keys sorted, two-space indents, a final newline, so the same state is
always the same file. A key not in the format is refused, and so are a `test.key` or `code` that is
not 12 lowercase hex characters, a unit id that is not `U-###`, a `blocked` entry that is not
`Q-###`, and a trace value that is not a lowercase hex object id. Lint reports any of these as L1.
The records of units removed from the spec are dropped at the next publish.

The format is read first. An older one is refused before its shape is read, with its fix; lint
reports it as L1, and `vitrify plan` and `vitrify run` refuse:

```text
error: specs/calc/state.json: `state.json` is format 3; this vitrify reads format 4 → delete it (`git rm specs/calc/state.json`), after answering any open question a session raised, then run `vitrify stamp --sdd <slug>` if its code meets its spec (the 0.11.0 upgrade note)
```

## Recipes

### Reading set

A unit's reading set is, in order: the global region of its `sdd.md` (Ground Rules and Technology
Decisions), the unit file, then the file of each contract its `consumes` names, in `consumes` order.
It is rendered with each part as the line `==> <path> <==`, then the part's text, which ends in a
newline, with one empty line between parts:

```text
==> specs/calc/sdd.md <==
## Ground Rules
…

==> specs/calc/units/U-001-errors.md <==
---
…
```

Its size is the byte length of that rendering, held to `lint.readset_budget_bytes`.

### Trace

A trace maps keys to git blob ids:

| Key | Blob |
|---|---|
| `sdd.md` | the `sdd.md` the global region was read from |
| `unit` | the unit file |
| `C-###` | a consumed contract of the unit's own SDD |
| `<slug>:C-###` | a consumed contract of SDD `<slug>` |
| `<path>` | each pre-written test a Verification row names, by repository path |

A recorded trace matches the current one when every key has the same blob id and no key was added
or removed, except that for `sdd.md` only the global region's text is compared, so an edit
elsewhere in `sdd.md` changes nothing. A recorded `sdd.md` blob missing from the repository counts
as changed.

### Rows that name files

A command, or a failure's output, names a file when one of its words is the file's repository
path, or the tail of that path after a `/`. Words are split at whitespace and at the characters
``' " ` ; | & ( ) < > = , :``, so a `::test_name` or `:12:` suffix falls away, and a leading `./`
is dropped. `pytest tests/test_bundle.py::test_load`, run under `uv run --directory eval/judge`,
names `eval/judge/tests/test_bundle.py`.

### Hashes

H is SHA-256, recorded as the first 12 lowercase hex characters of the digest. Every record below
ends in a line feed (`\n`, 0x0A); fields within a record are separated by one NUL byte (`\0`,
0x00); strings are their UTF-8 bytes as written; sorting is by byte order.

**Code hash** of a unit: H over one record `<path>\0<object id>\n` for each tracked path its `owns`
globs match, sorted by path, each path once. A unit that owns no file hashes the empty input,
`e3b0c44298fc`.

**Test key** of an SDD: H over, in order,

1. the line `vitrify-test 3\n`;
2. for the SDD and each of its upstream SDDs, sorted by slug, four records
   `command\0<slug>\0<step>\0<command>\n`, one per step in the order `bootstrap`, `build`, `lint`,
   `test`, the command as written (`none` included; a missing key is the empty string);
3. one record `row\0<unit id>\0<command>\n` per distinct `(unit id, command)` pair of the SDD's
   Verification rows, sorted;
4. one record `input\0<path>\0<object id>\n` per input path, sorted by path, each path once. The
   object id is `-` for an input glob without wildcards that matches no tracked path, written as
   the glob with its trailing `/` dropped.

The inputs are the tracked paths matched by: the SDD's `scope_roots`; each upstream SDD's
`scope_roots`, less the paths its `tests` match; and the SDD's `inputs`, or, when `inputs` is
absent, every tracked path outside every SDD's scope roots and directory. No `state.json` is ever an
input. The SDD's `check` command is not part of the key: no test pass runs it.

### States

- A unit **needs code** when it has no trace, when its trace does not match, or when every
  question its `blocked` lists has been resolved.
- A unit is **dirty** when it needs code, or its code hash differs from its recorded `code` (or
  none is recorded). A dirty unit's Verification rows run in its SDD's next test pass, unless it
  is blocked.
- A unit is **blocked** when its text has `OPEN(Q-###)` for an open question, or when one of the
  questions its `blocked` lists is open and its trace matches.
- An SDD **needs testing** when its test key differs from `test.key`. `vitrify plan` also counts
  an SDD as to be tested while a unit of it or of an upstream SDD needs code and is not blocked.

## The run directory

```text
.vitrify/
  .gitignore                        `*` and `!config.toml` (written by the first run)
  config.toml                       the repository's settings, when you write one; committed
  run.lock                          held by the running run, or by vitrify repair, edit or land
  primary-behind                    present while the primary checkout lags mainline
  durations.json                    each step's last duration on this machine
  runs/<job>/
    events.jsonl
    run.json
    report.txt
    sessions/<slug>-<unit>-<n>.prompt   the prompt a session was given
    sessions/<slug>-<unit>-<n>.out      its streamed output
    sessions/<slug>-<unit>-<n>.err      its stderr
    sessions/<slug>-repair-<n>.{prompt,out,err}   a repair of a whole SDD, the same way
    tests/<slug>/<pass>/<step>.log      each step's output
    handoff/<slug>.json                 the handoff bundle of an SDD blocked with a failing pass
    handoff/<slug>.md                   its rendering
    notes/<slug>.jsonl                  the SDD's notes log
  runs/repair-<UTC>-p<pid>/             a vitrify repair: events.jsonl, sessions/, notes/
```

The job id is `run-<UTC>-p<pid>`, such as `run-20261127T101500Z-p4242`, so name order is time
order. `<n>` is the session's number in the run for its unit, or for its SDD's repairs, retries
included. A test step's log is `bootstrap.log`, `build.log`, `lint.log`, `test.log`, or
`row-<k>.log` for the `k`-th distinct Verification row of the pass, and `row-<k>-alone.log` for its
run alone after it failed beside others. The last 20 run directories are kept, counting only
`run-` ones: `vitrify status` reads the newest of those, and a `repair-` directory is neither shown
nor removed.

A `vitrify repair` job records itself in `repair-<UTC>-p<pid>/`: an `events.jsonl` with each
session's `dispatched`, `landed`, `session-ended`, `check` and `noted` events and no `run-started`,
its sessions' prompts and logs (`<slug>-repair-1` or `<slug>-<unit>-1`), and the notes its
sessions left. It writes no `run.json` and no report.

`run.lock` is held with an exclusive file lock from a run's first step until it exits, and by
`vitrify repair`, `vitrify edit` and `vitrify land` while they work; the operating system frees it
when the process dies, so a free lock means none of them is running.

`primary-behind` holds `<from> <to>`: the commit the primary checkout still holds and the mainline
commit it should follow to. The next run that publishes, or finishes, tries again.

The session pool and test checkouts live outside the repository, in `run.worktree_dir`
(default `~/.vitrify/worktrees/<repo>-<hash>/`): `s0`, `s1`, … one worktree per worker slot,
`test-<slug>` per SDD, and `edit`, the worktree of `vitrify edit`. A run's control socket is
`control.sock` in `vitrify-<pid>` under the system's temporary directory, removed when the run ends.

## events.jsonl

One JSON object per line, appended and flushed per event, so a reader sees whole events and at
worst one torn last line. Each object has `ts` (UTC, `2026-11-27T10:15:00Z`) and `event` (the kind),
then the kind's fields. Units are written `U-004`, SDDs by slug; `role` is `generate` or `repair`.
`unit` is left out of an event about a repair of a whole SDD. The log's format is the `format` of
its first event, `run-started`: `2`.

```json
{"ts":"2026-11-27T10:15:02Z","event":"landed","sdd":"calc","unit":"U-004","role":"generate","attempt":1,"files":2,"dropped":[],"commands":[]}
{"ts":"2026-11-27T10:15:02Z","event":"check","sdd":"calc","subject":"calc:U-005","label":"test","command":"python3 -m unittest","exit":-1,"millis":0,"refused":true}
```

| Event | Fields |
|---|---|
| `run-started` | `format` (`2`), `job`, `pid`, `base` (the commit the run builds), `mainline`, `remote` (when there is one), `harness`, `mode` (`repair`, or `handoff` for `vitrify run --handoff`), `roles` (per role: `role`, `model`, `effort`, `brief`, `tools`, the tools it ran with), `workers`, `jobs` |
| `dispatched` | `sdd`, `unit`, `role`, `attempt` |
| `landed` | `sdd`, `unit`, `role`, `attempt`, `files` (the number written to the work branch), `dropped` (paths it may not land, not landed), `conflicts` (paths another landing changed since its base, not landed either; left out when none), `commands` (shell commands it ran outside `vitrify check` and `vitrify note`) |
| `session-ended` | every session: `sdd`, `unit`, `role`, `attempt`, `outcome` (`done`, `blocked`, `failed` or `cancelled`), `questions` (each as asked; in a repair of a whole SDD, `<slug>:U-###: <question>`), `environment`, `elsewhere`, `decisions`, `problems`, `notes`, `closing` (the reply's last text before its report line, at most 2 KiB), `cost_usd`, `millis`, `checks` (its calls of `vitrify check` and `vitrify note`), `commands` (every other shell command that ran), `refused` (the shell commands its harness refused), `kept` (the commit its unlanded work was kept in). Each field after `outcome` but `millis` is left out when empty |
| `session-failed` | `sdd`, `unit`, `role`, `attempt`, `cause`, `log` (optional), `retry` (present and `true` when the subject is dispatched again), `stopped` (`silent` for a session stopped for silence), `retry_after` (seconds of back-off after a rate limit or an overloaded service, which counts as no attempt; the cause then starts with the error kind) |
| `check` | `sdd`, `subject` (`calc:U-004`, or `calc` for a repair of a whole SDD), `label` (the label, `check` for the SDD's check command, or the narrowed command), `command`, `exit` (-1 when refused or cut off), `millis`, `refused` (present and `true` when it was refused before it ran: its last run took longer than `run.check_seconds`, or it runs git), `capped` (present and `true` when it was cut off at the cap) |
| `noted` | `sdd`, `subject`, `text`: a note left with `vitrify note` |
| `blocked` | `sdd`, `unit` (absent when the whole SDD is blocked), `cause` |
| `test-started` | `sdd`, `pass` |
| `step` | `sdd`, `pass`, `step` (`bootstrap`, `build`, `lint`, `row` or `test`), `command`, `exit` (-1 when a signal ended it), `millis`, `log` (optional), `flaky` (present and `true` for a row that failed beside others and passed alone) |
| `test-finished` | `sdd`, `pass`, `passed`, `first_pass` (the SDD's first pass of this run), `millis`, `cancelled` (present and `true` for a pass stopped before its end, which counts in no figure) |
| `attributed` | `sdd`, `step` (`bootstrap`, `build`, `lint`, `test` or `row-<k>`), `units` (the leads, as `<slug>:U-###`; empty when nothing placed the failure), `across_units` |
| `published` | `sdd`, `commit`, `generated`, `repaired`, `hand_fixed` (unit ids; `hand_fixed` left out when none), `test_passes`, `behind` (a string, left out when there is none: the warning that the primary checkout is left behind) |
| `run-ended` | `state`, `exit`, `figures` (the report's figures, below) |

Attribution only leads: it looks at the failing SDD and its upstream SDDs, places a failure on the
units whose paths and rows it names, and never starts work by itself. A failure is *across units*
when it is attributed to more than one unit, or to a unit other than the one whose row failed.
`vitrify status --follow` prints each event as one line; a `published` line ends with
` · <behind>` when the event has one, as in
`published calc abc1234 · 1 test pass · the primary checkout still holds 4e5f6a7: README.md in the way → move them aside and run `git read-tree -m -u <from> HEAD`, or run vitrify again`.

## run.json

The snapshot `vitrify status` reads, rewritten whole through a temporary file and a rename
whenever something it shows changes. Fields, in order:

| Field | Meaning |
|---|---|
| `format` | `2` |
| `job`, `pid` | the run |
| `process_groups` | `[{pgid, label}]`: process groups spawned and not yet ended, such as `generate calc:U-004` or `test calc row-1` |
| `started`, `ended` | UTC times; `ended` is `null` while running |
| `state` | `running`, `complete`, `blocked`, `interrupted` or `failed` |
| `exit` | the run's exit status, `null` while running |
| `mode` | `repair`, or `handoff` for `vitrify run --handoff` |
| `mainline`, `remote`, `harness`, `roles`, `workers`, `jobs` | as in `run-started` |
| `sdds` | by slug: `{phase, passes}`, the phase one of `generating`, `testing`, `repairing`, `publishing`, `waiting`, `published`, `blocked`, `clean` |
| `sessions` | in flight: `[{sdd, unit, role, attempt, since}]`; `unit` is empty for a repair of a whole SDD |
| `failing` | failing steps: `[{sdd, step, command, log}]`, the log relative to the repository root |
| `handoff` | by slug: each handoff bundle written, as the path of its `.md` from the repository root |
| `work` | `{head, base}`: `refs/vitrify/work` when the run ended, and the mainline commit it was built on; `null` while running and after `Complete.` |
| `report` | `null` until the run ends, then the report: `verdict` (`complete`, `blocked`, `interrupted` or `failed`), `mode`, `sdds`, `flaky`, `notes`, `work` (left out when none), `roles`, `figures` |

`report.sdds` is a list of `{slug, outcome, …}`: `published` with `commit`, `generated`, `repaired`
and `test_passes`; `blocked` with `detail`, `leads` (left out when none) and `bundle` (the bundle's
path, left out when none); or `clean`.

`figures`, in `run.json` and in `run-ended`:

| Field | Meaning |
|---|---|
| `first_pass` | `tested`, `passed_first`, `generated_units`, `needed_no_repair` |
| `failures` | `total` (failing steps acted on, handed off or not), `by_path` (placed on units: leads), `unplaced`, `across_units`, `repairs_fixed`, `repairs` |
| `sessions` | `total`, `generate`, `repair`, `checks` (run through `vitrify check`, refused ones included), `checks_refused`, `checks_capped`, `outside` (commands run outside `vitrify check` and `vitrify note`) |
| `reported` | what sessions' reports said, with any outcome: `problems`, `decisions`, `questions` |
| `wall_seconds`, `generate_seconds`, `test_seconds` | durations |
| `repair_cycles` | repair cycles in the run |
| `cost_usd` | the sum of what the harness reported, or `null` |

## report.txt

The text `vitrify run` ends with and `vitrify status` prints again:

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · repaired 1 · 2 test passes
  api    published  b2c3d4e  1 test pass
  web    blocked    repair budget spent after 6 test passes: row `pytest tests/test_refund.py` · leads U-004 · .vitrify/runs/run-20261127T101500Z-p4242/handoff/web.md
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
  note   api U-003 asks Q-007: "Which time zone does a cutoff use?"
  note   calc U-004 problem: tests/test_cli.py imports calc.cli, which no unit owns
  note   the primary checkout still holds 4e5f6a7: README.md in the way → …
  work   refs/vitrify/work at 9f8e7d6 (kept)
first pass  1 of 3 tested SDDs passed their first test pass · 3 of 5 generated units needed no repair
failures    7: 7 placed by path, 0 unplaced · 0 across units · repairs that fixed their failure: 1 of 6
sessions    12: 6 generate, 6 repair · checks 31 (2 refused, 1 capped) · commands outside vitrify check 0
reported    problems 1 · decisions 9 · questions 1
roles       generate opus/medium lean · repair opus/high lean
48m05s · generate 6m10s · test 31m40s · 6 repair cycles · $9.84
```

The first line is `Complete.` when every SDD is published or clean and no unit is blocked, else
`Blocked.`; a run stopped by a signal starts `Interrupted.` (exit 130) and a run stopped by an
error `Failed.` (exit 1). Their unfinished SDDs are `blocked` with the cause `interrupted` or
`the run stopped`. `report.verdict` in `run.json`, `vitrify status --json` and the report's JSON
is the same word in lower case.

Then one line per SDD: `published` with the short commit and what it took, `clean`, or `blocked`
with its cause, then `· leads` and the units its failing pass points to (its own as `U-###`,
others as `<slug>:U-###`), then `·` and its handoff bundle when it has one. A blocked cause is,
for example, `handed off: <failing steps>` (`vitrify run --handoff`), `repair budget spent after
<n> test passes: <failing steps>`, `repairs changed nothing: <failing steps>`, `the fix lies
outside what a repair may change: <cause>`, `repair session failed twice: <cause> · log <path>`, `U-003 has no code: <cause>` (an SDD held back
from testing while a unit has no code because its session failed or named a cause in the machine),
or a question, `U-004 asks Q-012: "…"` once it is in `decisions.md`.

Then a `flaky` line per flaky row; a `note` line per thing a person should know (a blocked unit of
an SDD that published without it, a problem a session reported, as `<slug> U-### problem: …` or
`<slug> repair problem: …`, a primary checkout left behind, questions that could not be
published); a `work` line when the run leaves `refs/vitrify/work`; the four figure lines; the
`roles` line, each role's model, effort and brief; and the time line, which ends with the cost when
the harness reported one. Durations print as `45s`, `12m05s` or `1h02m05s`.

## The handoff bundle

Written for every SDD that ends blocked with a failing test pass, in a plain run and with
`vitrify run --handoff` alike, once per failing pass: `.vitrify/runs/<job>/handoff/<slug>.json`
and its rendering, `<slug>.md`, for agents and people. The report's blocked line, `vitrify status`
and `run.json`'s `handoff` name it, and `vitrify repair` reads the newest one of each target's SDD
for the failure it repairs.

| Field | Meaning |
|---|---|
| `format` | `1` |
| `sdd`, `job` | the SDD and the run |
| `cause` | why the SDD is blocked, as its report line says |
| `pass` | the failing pass's number in the run |
| `commit` | the failing tree's commit on `refs/vitrify/work` |
| `checkout` | the SDD's test checkout, which stays at that commit until the SDD's next pass |
| `build_failed` | `true` when Build failed: Lint ran, Test and the rows did not |
| `steps` | each failing step: `name` (`bootstrap`, `build`, `lint`, `test` or `row-<k>`), `command`, `exit` (-1 when a signal ended it), `millis`, `log` (relative to the repository root), `tail` (its last 200 lines, at most 16 KiB), `reproduce` (`cd <checkout> && <command>`) |
| `leads` | per failing step: `step`, and `units` it points to as `<slug>:U-###`, empty when nothing placed it |
| `scope` | the units a repair of the SDD may change, the SDD's and its upstream SDDs': `unit` (`<slug>:U-###`), `title`, `owns` (its globs), `reading` (its reading set, by path) |
| `sessions` | every session in the run of a unit in scope, or of a repair of an SDD in scope, oldest first: `subject`, `role`, `n`, `outcome`, and when they have one `cause`, `notes`, `decisions`, `problems`, `closing`, `landed`, `dropped`, `landing` (its commit), `kept` (the commit of its kept work), `diff` (its landing's diff) |
| `kept` | the kept work standing for the SDD and its upstream SDDs, as ref names |
| `notes` | the notes log of the SDD and its upstream SDDs, newest last, at most 8 KiB |
| `questions` | the questions sessions raised, as `<slug>:U-### asks Q-###: …`, or `<slug>:U-### asks: …` before it has an id |
| `next` | what can be done next, with the commands of the agent's loop |

The diffs are bounded at 8 KiB per session and 32 KiB in all, cut at file boundaries, each ending
``… <n> more file(s): `git show <commit>` holds the rest`` when cut. The `.md` holds the same, under
`# Handoff: <slug>` with the cause, the pass and commit, and the test checkout, then the headings
`## Failing steps` (one `### <name> (exit <n>, <millis> ms)` per step, with its command, log,
reproducing command and tail), `## Leads`, `## Units in scope`, `## Sessions`, `## Kept work`,
`## Notes` and `## Questions raised` (each left out when empty), and `## Next`:

```markdown
## Next

- the code is wrong and its fix meets the spec: fix it in the edit worktree (`vitrify edit`, the fix, the SDD's own commands there to check it, then `vitrify land -m "<why>"`), or delegate: `vitrify repair web` for the whole failure, `vitrify repair web:<U-###>` for one unit, each with `--hint "<what you found>"`
- the spec is wrong: change it through `vitrify brief change`
- it needs a decision, a change to a pre-written test, or the machine: the human, with what was tried
- then: `vitrify run --handoff`
```

## The notes log

One per SDD per run, `.vitrify/runs/<job>/notes/<slug>.jsonl`, written only by the run: one JSON
object per line, appended.

```json
{"ts":"2026-11-27T10:16:40Z","sdd":"calc","by":"calc:U-004","kind":"note","text":"the evaluator indexes tokens, so U-002 keeps them in a list"}
```

| Field | Meaning |
|---|---|
| `ts` | UTC time it was written |
| `sdd` | the SDD whose log it is |
| `by` | the session that wrote it: `calc:U-004`, or `calc` for a repair of a whole SDD |
| `kind` | `note`, `decision` or `problem` |
| `text` | the note |

`vitrify note "<text>"`, run from a session with the check tool, appends a `note` and records a
`noted` event. Every session's report appends its `notes` as a `note`, each of its `decisions` as a
`decision` and each of its `problems` as a `problem`. Every later generate or repair prompt for the
SDD, or for one downstream of it, shows the notes of the SDD and its upstream SDDs as
`- <by> <kind>: <text>`, newest last, at most 8 KiB, the oldest dropped first; `vitrify note`
with no text prints the same, and the handoff bundle carries them.

## durations.json

`.vitrify/durations.json` holds how long each command of each SDD last took on this machine.
Durations describe the machine, so the file is machine-local and ignored by git; `state.json` keeps
only each SDD's `test.seconds`.

```json
{
  "format": 1,
  "sdds": {
    "calc": {
      "build": {
        "millis": 1200,
        "exit": 0,
        "at": "2026-11-27T10:15:00Z",
        "job": "run-20261127T101500Z-p4242"
      },
      "row: python3 -m unittest tests/test_cli.py": {
        "millis": 800,
        "exit": 1,
        "at": "2026-11-27T10:15:01Z",
        "job": "run-20261127T101500Z-p4242"
      }
    }
  }
}
```

Per SDD, each step is kept under its name, `bootstrap`, `build`, `lint` or `test`, and each row
under `row: <command>`, since a pass's `row-<k>` numbering depends on the pass. Each holds the last
duration in milliseconds, its exit status, when it ended (UTC) and the job that ran it. A run
rewrites the file after each test step, through a temporary file and a rename. A session's prompt
shows each command's last duration, and `vitrify check` refuses a command whose last duration is
over `run.check_seconds`. A missing file, one that does not parse and one of another format all
read as empty.

## The work branch

`refs/vitrify/work` holds mainline plus every landed, unpublished change. It is deleted after
`Complete.` and kept after `Blocked.` or an interrupt, for the next run and for `vitrify edit`,
`vitrify land` and `vitrify repair`. The next run carries over the units it holds whose traces
still match their spec and none of whose owned files mainline changed since the branch's base. The
units it holds are those whose trace in `state.json` differs from the one at its base, and those
whose owned files differ from their base's, such as a repair or a hand fix that left the trace as
it was. Its commits:

| Commit | Message |
|---|---|
| a landed generate session: the unit's owned files and its trace in `state.json` | `vitrify: generate calc:U-004` |
| a landed repair of one unit (`vitrify repair calc:U-004`), the same way | `vitrify: repair calc:U-004` |
| a landed repair of a whole SDD: each changed path a unit of the SDD or of its upstream SDDs owns, and the current trace of each unit whose paths landed | `vitrify: repair calc (U-003, payments:U-001)`: units of the SDD by id, others by `<slug>:U-###` |
| a hand fix (`vitrify land`): the edit worktree's changes and the current trace of each unit they touch, with any question it was parked on cleared | `vitrify: hand fix calc:U-003, payments:U-001`, with `-m` as the body |
| units carried over from the previous work branch | `vitrify: carry over calc:U-002, calc:U-003` |
| mainline merged in after it moved | `vitrify: merge main` |

Each ends with the trailer `Vitrify-Base: <commit>`, naming the mainline commit it was built on; a
commit without one is its own base. A repair of a whole SDD whose every changed path was dropped or
in conflict lands no commit.

A publish is one commit on the mainline tip, with the SDD's owned paths that differ between the
run's base and the work branch, its `state.json` and its new questions:

```text
vitrify: publish calc — generated U-004, U-005; repaired U-004; fixed by hand U-003; asked Q-012

Vitrify-Run: run-20261127T101500Z-p4242
```

Empty clauses are left out; with none the subject ends `— tested`. Units carried over from the
previous work branch are listed as generated, or as fixed by hand when a `vitrify: hand fix` commit
on that branch names them. Questions whose SDD published no code reach mainline in a commit of
their own at the end of the run, such as `vitrify: publish web — asked Q-012`.

Each question a session raised is appended to the `decisions.md` of the SDD whose unit it names, as
the next free id, one entry per question. Every byte already in the file stays as it was; the one
byte appending may add is the final newline a file lacks, which lint notes. The unit's `state.json`
entry gets every question it asked in `blocked`, and the trace it was asked from:

```markdown
- **Q-012** (2026-11-27, open) — reported by run-20261127T101500Z-p4242 on U-004: Is a refund in the original currency? Blocks U-004.
```

## Kept work

No session's work is thrown away. A session that ends without landing (stopped for silence,
`blocked`, crashed, without a readable report, failed on a rate limit or an overloaded service, or
cut off by an interrupt or a stopping run) keeps everything its worktree changed, untracked files
included, as one commit whose parent is the session's base:

| Ref | Holds |
|---|---|
| `refs/vitrify/partial/<slug>/<U-###>` | a unit's kept work |
| `refs/vitrify/partial/<slug>/repair` | the kept work of a repair of the whole SDD |

The SDD's own kept work sits beside its units', not at `refs/vitrify/partial/<slug>`, since git
cannot hold a ref and refs under it. The commit's message is

```text
vitrify: kept work of calc/U-003

The generate 2 session ended without landing:

stopped: output silent for 300 s
…

Vitrify-Base: <the session's base>
Vitrify-Session: generate 2
Vitrify-Trace: sdd.md=<blob> unit=<blob>
```

`Vitrify-Base` here names the work-branch commit the session started from, `Vitrify-Session` the
session's role and number, and `Vitrify-Trace` the trace its work was written from (left out for a
repair of a whole SDD). The
subject's next session, in this run or the next, starts from it: its worktree is checked out at its
own base, and each path the kept work changed is laid over it as an uncommitted change, so landing
sees every change as the session's. A path another landing changed since the kept work's base is
left as the base has it, and the session is told. A session that changed nothing keeps nothing,
and its subject's earlier kept work goes, since the session started from it. A partial ref is
replaced by its subject's next one, and deleted when its subject's session ends done and lands (a
repair of a whole SDD even when nothing of it landed) or a hand fix lands its unit; a repair's is
also deleted when its SDD publishes. While one stands, the handoff bundle names it.
