# Formats

For anyone who reads vitrify's records with their own tools, or needs to know exactly why a record
holds or not: `state.json`, the hash recipes byte for byte, the run directory and its files, and
the work branch. Why these records exist is in [concepts/state.md](../concepts/state.md). The spec
formats themselves are in `vitrify schema`.

## state.json

One per SDD, beside its `sdd.md`. Written only by vitrify: on the work branch when a session's work
lands (the unit's trace), on mainline at publish (traces, code hashes, the test record and
questions), and in the working tree by `vitrify stamp` (traces, with any recorded question
cleared).

```json
{
  "format": 3,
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
      "blocked": "Q-004",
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
| `format` | always `3` |
| `test.key` | the SDD's test key at its last passing test pass |
| `test.run` | the job id of the run that recorded it |
| `test.seconds` | that pass's wall clock, in whole seconds; it sets priority |
| `units.<U-###>.trace` | the files the unit's code was generated from, trace key → full git blob id |
| `units.<U-###>.code` | the unit's code hash when its SDD last passed; written at publish |
| `units.<U-###>.blocked` | an open question (`Q-###`) a session or the judge raised |

The bytes are canonical: keys sorted, two-space indents, a final newline, so the same state is
always the same file. A key not in the format is refused, and so are a `test.key` or `code` that is
not 12 lowercase hex characters, a unit id that is not `U-###`, a `blocked` that is not `Q-###`,
and a trace value that is not a lowercase hex object id. Lint reports any of these as L1. The
records of units removed from the spec are dropped at the next publish.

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
input.

### States

- A unit **needs code** when it has no trace, when its trace does not match, or when the question
  its `blocked` names has been resolved.
- A unit is **dirty** when it needs code, or its code hash differs from its recorded `code` (or
  none is recorded). A dirty unit's Verification rows run in its SDD's next test pass, unless it
  is blocked.
- A unit is **blocked** when its text has `OPEN(Q-###)` for an open question, or when `blocked`
  names an open question and its trace matches.
- An SDD **needs testing** when its test key differs from `test.key`. `vitrify plan` also counts
  an SDD as to be tested while a unit of it or of an upstream SDD needs code and is not blocked.

## The run directory

```text
.vitrify/
  .gitignore                        `*` and `!config.toml` (written by the first run)
  config.toml                       the repository's settings, when you write one; committed
  run.lock                          held by the running run
  primary-behind                    present while the primary checkout lags mainline
  runs/<job>/
    events.jsonl
    run.json
    report.txt
    sessions/<slug>-<unit>-<n>.prompt   the prompt a session was given
    sessions/<slug>-<unit>-<n>.out      its streamed output
    sessions/<slug>-<unit>-<n>.err      its stderr
    sessions/<slug>-judge-<ask>.{prompt,out,err}   a judge call, the same way
    tests/<slug>/<pass>/<step>.log      each step's output
```

The job id is `run-<UTC>-p<pid>`, such as `run-20261127T101500Z-p4242`, so name order is time
order. `<n>` is the unit's session number in the run, retries and repairs included; `<ask>` is 1,
or 2 when an unreadable verdict was asked again. A test step's log is `bootstrap.log`,
`build.log`, `lint.log`, `test.log`, or `row-<k>.log` for the `k`-th distinct Verification row of
the pass, and `row-<k>-alone.log` for its run alone after it failed beside others. The last 20
run directories are kept.

`run.lock` is held with an exclusive file lock from the run's first step until it exits; the
operating system frees it when the process dies, so a free lock means no run.

`primary-behind` holds `<from> <to>`: the commit the primary checkout still holds and the mainline
commit it should follow to. The next run that publishes, or finishes, tries again.

The session pool and test checkouts live outside the repository, in `run.worktree_dir`
(default `~/.vitrify/worktrees/<repo>-<hash>/`): `s0`, `s1`, … one worktree per worker slot, and
`test-<slug>` per SDD.

## events.jsonl

One JSON object per line, appended and flushed per event, so a reader sees whole events and at
worst one torn last line. Each object has `ts` (UTC, `2026-11-27T10:15:00Z`) and `event` (the kind),
then the kind's fields. Units are written `U-004`, SDDs by slug; `role` is `generate` or `repair`.

```json
{"ts":"2026-11-27T10:15:02Z","event":"landed","sdd":"calc","unit":"U-004","role":"generate","attempt":1,"files":2,"dropped":[],"commands":[]}
```

| Event | Fields |
|---|---|
| `run-started` | `job`, `pid`, `base` (the commit the run builds), `mainline`, `remote` (when there is one), `harness`, `workers`, `jobs` |
| `dispatched` | `sdd`, `unit`, `role`, `attempt` |
| `landed` | `sdd`, `unit`, `role`, `attempt`, `files` (written to the work branch), `dropped` (paths outside the unit's `owns`, not landed), `commands` (shell commands the session ran) |
| `session-failed` | `sdd`, `unit`, `role`, `attempt`, `cause`, `log` (optional), `retry` (present and `true` when the unit is dispatched again) |
| `blocked` | `sdd`, `unit` (absent when the whole SDD is blocked), `cause` |
| `test-started` | `sdd`, `pass` |
| `step` | `sdd`, `pass`, `step` (`bootstrap`, `build`, `lint`, `row` or `test`), `command`, `exit` (-1 when a signal ended it), `millis`, `log` (optional), `flaky` (present and `true` for a row that failed beside others and passed alone) |
| `test-finished` | `sdd`, `pass`, `passed`, `first_pass` (the SDD's first pass of this run), `millis`, `cancelled` (present and `true` for a pass stopped before its end, which counts in no figure) |
| `attributed` | `sdd`, `step` (`bootstrap`, `build`, `lint`, `test` or `row-<k>`), `units` (as `<slug>:U-###`), `placed` (`path` or `judge`), `across_units` |
| `judged` | `sdd`, `repair` and `block` (units, as `<slug>:U-###`), `environment` (optional cause) |
| `published` | `sdd`, `commit`, `generated`, `repaired` (unit ids), `test_passes`, `behind` (a string, left out when there is none: the warning that the primary checkout is left behind) |
| `run-ended` | `state`, `exit`, `figures` (the report's figures, below) |

A failure is *across units* when it is attributed to more than one unit, or to a unit other than the
one whose row failed. `vitrify status --follow` prints each event as one line; a `published` line ends with ` · <behind>`
when the event has one, as in
`published calc abc1234 · 1 test pass · the primary checkout still holds 4e5f6a7: README.md in the way → move them aside and run `git read-tree -m -u <from> HEAD`, or run vitrify again`.

## run.json

The snapshot `vitrify status` reads, rewritten whole through a temporary file and a rename
whenever something it shows changes. Fields, in order:

| Field | Meaning |
|---|---|
| `job`, `pid` | the run |
| `process_groups` | `[{pgid, label}]`: process groups spawned and not yet ended, such as `generate calc:U-004` or `test calc row-1` |
| `started`, `ended` | UTC times; `ended` is `null` while running |
| `state` | `running`, `complete`, `blocked`, `interrupted` or `failed` |
| `exit` | the run's exit status, `null` while running |
| `mainline`, `remote`, `harness`, `workers`, `jobs` | as in `run-started` |
| `sdds` | by slug: `{phase, passes}`, the phase one of `generating`, `testing`, `repairing`, `publishing`, `waiting`, `published`, `blocked`, `clean` |
| `sessions` | in flight: `[{sdd, unit, role, attempt, since}]` |
| `failing` | failing steps: `[{sdd, step, command, log}]`, the log relative to the repository root |
| `report` | `null` until the run ends, then the report: `verdict` (`complete`, `blocked`, `interrupted` or `failed`), `sdds`, `flaky`, `notes`, `figures` |

`figures`, in `run.json` and in `run-ended`:

| Field | Meaning |
|---|---|
| `first_pass` | `tested`, `passed_first`, `generated_units`, `needed_no_repair` |
| `failures` | `total`, `by_path`, `by_judge`, `across_units`, `repairs_fixed`, `repairs` |
| `sessions` | `total`, `generate`, `repair`, `generate_ran_commands` |
| `wall_seconds`, `generate_seconds`, `test_seconds` | durations |
| `repair_cycles` | repair cycles in the run |
| `cost_usd` | the sum of what the harness reported, or `null` |

## report.txt

The text `vitrify run` ends with and `vitrify status` prints again:

```text
Blocked.
  calc   published  a1b2c3d  generated 3 · repaired 1 · 2 test passes
  api    published  b2c3d4e  1 test pass
  web    blocked    U-004 asks Q-012: "Is a refund in the original currency?"
  docs   clean
  flaky  calc row `pytest tests/test_io.py` failed beside others and passed alone
  note   api U-003 asks Q-007: "Which time zone does a cutoff use?"
  note   the primary checkout still holds 4e5f6a7: README.md in the way → …
first pass  1 of 2 tested SDDs passed their first test pass · 2 of 3 generated units needed no repair
failures    1: 1 attributed by path, 0 by the judge · 0 across units · repairs that fixed their failure: 1 of 1
sessions    5: 4 generate, 1 repair · generate sessions that ran commands: 0
12m05s · generate 2m10s · test 9m10s · 1 repair cycle · $2.61
```

The first line is `Complete.` when every SDD is published or clean and no unit is blocked, else
`Blocked.`; a run stopped by a signal starts `Interrupted.` (exit 130) and a run stopped by an
error `Failed.` (exit 1). Their unfinished SDDs are `blocked` with the cause `interrupted` or
`the run stopped`. `report.verdict` in `run.json`, `vitrify status --json` and the report's JSON
is the same word in lower case. Then one line per SDD (`published`
with the short commit and what it took, `blocked` with its cause, or `clean`), a `flaky` line per
flaky row, a `note` line per thing a person should know (a blocked unit of an SDD that published
without it, a primary checkout left behind, questions that could not be published), the three
figure lines, and the time line, which ends with the cost when the harness reported one. A
blocked unit's question reads `U-004 asks Q-012: "…"` once it is in `decisions.md`. Durations
print as `45s`, `12m05s` or `1h02m05s`.

## The work branch

`refs/vitrify/work` holds mainline plus every landed, unpublished change. It is deleted after
`Complete.` and kept after `Blocked.` or an interrupt, and the next run carries over its units
whose traces still match their spec and none of whose owned files mainline changed since the
branch's base. Its commits:

| Commit | Message |
|---|---|
| a landed session: the unit's owned files and its trace in `state.json` | `vitrify: generate calc:U-004`, or `vitrify: repair calc:U-004` |
| units carried over from the previous work branch | `vitrify: carry over calc:U-002, calc:U-003` |
| mainline merged in after it moved | `vitrify: merge main` |

Each ends with the trailer `Vitrify-Base: <commit>`, naming the mainline commit it was built on; a
commit without one is its own base.

A publish is one commit on the mainline tip, with the SDD's owned paths that differ between the
run's base and the work branch, its `state.json` and its new questions:

```text
vitrify: publish calc — generated U-004, U-005; repaired U-004; asked Q-012

Vitrify-Run: run-20261127T101500Z-p4242
```

Empty clauses are left out; with none the subject ends `— tested`. Units carried over from the
previous work branch are listed as generated. Questions whose SDD published no code reach mainline
in a commit of their own at the end of the run, such as `vitrify: publish web — asked Q-012`. A
question is appended to the SDD's `decisions.md` as the next free id, and its unit's `state.json`
entry gets `blocked` and the trace it was asked from:

```markdown
- **Q-012** (2026-11-27, open) — reported by run-20261127T101500Z-p4242 on U-004: Is a refund in the original currency? Blocks U-004.
```
