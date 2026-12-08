# Configuration

For anyone who tunes how vitrify runs on a machine or in a repository: the settings files, their
precedence, the ten settings, the harness tables and the environment variables.

## The files

| File | Written by | Holds |
|---|---|---|
| `$VITRIFY_HOME/config.toml` (default `~/.vitrify/config.toml`) | `vitrify init`, once; then you. `vitrify probe` changes only its `[probe]` tables | every setting, the role profiles, the probe record |
| `<repository>/.vitrify/config.toml` | you | any setting or role-profile key, overriding the home file for this repository |

The repository is the nearest directory, from the working directory up, that has a `.git` entry.
`.vitrify/` carries an ignore file, which the first run writes: it ignores the run's scratch and
leaves `config.toml` visible, so the repository file can be committed like any other.

Every command reads both files before anything else. A file that does not parse, a key that is not
a setting, or a value of the wrong type refuses any command with exit 3, naming the file, the key
or line, and the fix.

## Precedence

From lowest to highest:

1. the built-in defaults (the table below);
2. the home file;
3. the repository file, key by key: a repository `[run]` that sets only `workers` keeps every other
   `run.*` value of the home file, and a `[harness.claude.generate]` that sets only `model` keeps
   the home file's `effort`, `args` and `env`;
4. the variables `VITRIFY_<SECTION>_<KEY>`, for the ten settings only.

The repository file may not carry `[probe]` tables: they describe a machine, so a repository file
with one is refused.

## `schema = 2`

The home file starts with `schema = 2`, the format of both files. A home file with another value,
or none, is refused:

```text
error: /home/you/.vitrify/config.toml has schema = 1; this vitrify reads schema = 2 → move /home/you/.vitrify/config.toml aside, then run vitrify init
```

The repository file may leave `schema` out; when it has one, it must be `2`.

## Settings

| Setting | Default | Variable | Meaning |
|---|---|---|---|
| `mainline` | `""` | `VITRIFY_MAINLINE` | the branch a run publishes to; empty is the branch the primary checkout has checked out |
| `authoring.approval` | `"human"` | `VITRIFY_AUTHORING_APPROVAL` | who sets a TDD `Approved`: `human`, the person who owns the design, or `agent`, once the readiness checklist passes |
| `run.workers` | `20` | `VITRIFY_RUN_WORKERS` | sessions at once; at least 1 |
| `run.jobs` | `0` | `VITRIFY_RUN_JOBS` | test commands at once; 0 is one per core |
| `run.session_timeout_minutes` | `30` | `VITRIFY_RUN_SESSION_TIMEOUT_MINUTES` | a session's wall-clock limit; at least 1 |
| `run.repair_attempts` | `3` | `VITRIFY_RUN_REPAIR_ATTEMPTS` | repairs per unit per run before the judge decides |
| `run.repair_cycles` | `5` | `VITRIFY_RUN_REPAIR_CYCLES` | test passes per SDD per run after its first |
| `run.worktree_dir` | `""` | `VITRIFY_RUN_WORKTREE_DIR` | where the session pool and test checkouts live; empty is `$VITRIFY_HOME/worktrees/<repo>-<hash>`, where `<repo>` is the primary checkout's directory name and `<hash>` the first 12 hex characters of the SHA-256 of its path |
| `lint.readset_budget_bytes` | `65536` | `VITRIFY_LINT_READSET_BUDGET_BYTES` | the reading-set budget; at least 1 |
| `harness.preferred` | `""` | `VITRIFY_HARNESS_PREFERRED` | the harness a run uses: `claude`, `codex`, `opencode`, or empty for the first of them the probe recorded as working |

Counts are integers; `run.jobs`, `run.repair_attempts` and `run.repair_cycles` may be 0. A
variable holding a value the setting does not take is refused, naming the variable.

`authoring.approval = "human"` is the default: only the person who owns the design sets a TDD
`Approved`. With `"agent"`, the agent sets it itself once every line of the readiness checklist at
the end of `vitrify schema tdd` passes except `status is Approved`; if any other line fails, it
sharpens that line instead of approving. The interview and design authority stay with the human in
either mode. A settings file without `[authoring]` stays valid at `schema = 2` and uses `human`.

`vitrify plan` suggests a higher `run.workers` when more units need code than can run at once.
[human/run-from-the-shell.md](../human/run-from-the-shell.md#settings-that-shape-a-run) says when
to change the others.

## Harness tables

Each harness has one table of flag spellings and one table per role. `vitrify init` writes the
shipped profiles, listed in [harnesses.md](harnesses.md#shipped-profiles).

```toml
[harness.claude]
model_flag = ["--model", "{model}"]
effort_flag = ["--effort", "{effort}"]

[harness.claude.generate]
model = "opus"
effort = "medium"
args = ["--permission-mode", "acceptEdits", "--allowedTools", "Read,Write,Edit,Glob,Grep", "--tools", "Read,Write,Edit,Glob,Grep"]
```

`[harness.<name>]`, for `claude`, `codex` or `opencode`:

| Key | Type | Meaning |
|---|---|---|
| `model_flag` | array of strings | the CLI's model flag, with `{model}` where the model goes |
| `effort_flag` | array of strings | the CLI's effort flag, with `{effort}` where the effort goes |

`[harness.<name>.<role>]`, for the roles `generate`, `repair` and `judge`:

| Key | Type | Meaning |
|---|---|---|
| `model` | string | the model; empty leaves out the model flag, so the harness's own default applies |
| `effort` | string | the effort; empty leaves out the effort flag |
| `args` | array of strings | more argv, as written |
| `env` | table of strings | variables set for the role's sessions |

A session's argv is the headless spelling the probe recorded, then the filled-in model flag, the
filled-in effort flag, then `args`, then the prompt when the probe recorded that the CLI takes it
as its last argument (otherwise it goes on stdin). An `effort_flag` may also contain `{model}` for
a CLI that takes the model and its effort in one argument, as OpenCode 2.x does with
`provider/model#variant`; then it replaces the model flag for a role that sets an effort. A
`model_flag` without `{model}` while a role sets `model` is refused, and so is an `effort_flag`
without `{effort}` while a role sets `effort`.

The headless spelling is not a setting: it is the probe record's, and only recorded spellings run.

## The probe record

The `[probe]` tables at the end of the home file are what the last `vitrify init` or
`vitrify probe` found. Run `vitrify probe` rather than edit them. Their keys are in
[harnesses.md](harnesses.md#the-probe-record).

## Environment variables

| Variable | Default | Meaning |
|---|---|---|
| `VITRIFY_HOME` | `~/.vitrify` | the home: `config.toml` and `worktrees/`; an empty value is the default |
| `VITRIFY_PROBE_TIMEOUT_SECS` | `60` | how long one probe call of `init` or `probe` may take |
| `VITRIFY_<SECTION>_<KEY>` | | one of the ten settings, as in the table above |

```sh
VITRIFY_RUN_WORKERS=8 vitrify run
```

## A repository file

```toml
# .vitrify/config.toml
schema = 2
mainline = "main"

[authoring]
approval = "agent"   # or "human" (the default): the design owner approves the TDD

[run]
workers = 8
session_timeout_minutes = 45

[harness.claude.repair]
model = "sonnet"
```
