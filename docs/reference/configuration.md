# Configuration

For anyone who tunes how vitrify runs on a machine or in a repository: the settings files, their
precedence, the ten settings, the harness tables and their role profiles, and the environment
variables.

## The files

| File | Written by | Holds |
|---|---|---|
| `$VITRIFY_HOME/config.toml` (default `~/.vitrify/config.toml`) | `vitrify init`, once; then you. `vitrify probe` changes only its `[probe]` tables | every setting, the role profiles, the probe record |
| `<repository>/.vitrify/config.toml` | you | any setting or role-profile key, overriding the home file for this repository |

The repository is the nearest directory, from the working directory up, that has a `.git` entry.
`.vitrify/` carries an ignore file, which the first run writes: it ignores the run's scratch and
leaves `config.toml` visible, so the repository file can be committed like any other.

Every command but `vitrify check` and `vitrify note` reads both files before anything else; those
two serve a session through the run that started it, and take its settings from that run. A file
that does not parse, a key that is not a setting, or a value of the wrong type refuses any command
with exit 3, naming the file, the key or line, and the fix.

## Precedence

From lowest to highest:

1. the built-in defaults (the table below);
2. the home file;
3. the repository file, key by key: a repository `[run]` that sets only `workers` keeps every other
   `run.*` value of the home file, and a `[harness.claude.generate]` that sets only `model` keeps
   the home file's `effort`, `brief`, `tools`, `args` and `env`. An `env` table merges variable by
   variable; an array such as `tools` or `args` is replaced whole;
4. the variables `VITRIFY_<SECTION>_<KEY>`, for the ten settings only.

The repository file may not carry `[probe]` tables: they describe a machine, so a repository file
with one is refused.

## `schema = 3`

The home file starts with `schema = 3`, the format of both files. A home file with another value,
or none, is refused:

```text
error: /home/you/.vitrify/config.toml has schema = 2; this vitrify reads schema = 3 → move /home/you/.vitrify/config.toml aside, then run vitrify init
```

The repository file may leave `schema` out; when it has one, it must be `3`, or it is refused with
`set schema = 3 in <path>, or remove the key`.

Schema 3 is the format of vitrify 0.11.0. Against schema 2 it removes `run.session_timeout_minutes`,
`run.repair_attempts` and every `judge` role; it adds `run.stall_seconds`, `run.check_seconds` and
the role keys `brief` and `tools`; and the tool flags leave `args`, since vitrify builds them from
`tools`. A schema 2 home file is moved aside and written again by `vitrify init`, then your changes
are carried over by hand. In a repository file, set `schema = 3` (or remove the key) and make the
same edits: a removed key is refused as `is not a setting`, and a `[harness.<name>.judge]` table as
`is not a known key`.

## Settings

| Setting | Default | Variable | Meaning |
|---|---|---|---|
| `mainline` | `""` | `VITRIFY_MAINLINE` | the branch a run publishes to; empty is the branch the primary checkout has checked out |
| `authoring.approval` | `"human"` | `VITRIFY_AUTHORING_APPROVAL` | who sets a TDD `Approved`: `human`, the person who owns the design, or `agent`, once the TDD meets the readiness criteria |
| `run.workers` | `20` | `VITRIFY_RUN_WORKERS` | sessions at once; at least 1 |
| `run.jobs` | `0` | `VITRIFY_RUN_JOBS` | test commands at once, checks sessions run through `vitrify check` included; 0 is one per core |
| `run.repair_cycles` | `5` | `VITRIFY_RUN_REPAIR_CYCLES` | repair sessions per SDD per run, each followed by a test pass: test passes after its first. A pass that fails after the last blocks the SDD with its handoff bundle; `vitrify run --handoff` starts none |
| `run.stall_seconds` | `300` | `VITRIFY_RUN_STALL_SECONDS` | a session whose output stays silent this long is stopped, 600 seconds more once its stream holds a `result` event; at least 1 |
| `run.check_seconds` | `90` | `VITRIFY_RUN_CHECK_SECONDS` | the cap on a session's checks: a command whose last run took longer is refused, and one that runs longer is cut off; at least 1 |
| `run.worktree_dir` | `""` | `VITRIFY_RUN_WORKTREE_DIR` | where the session pool, the test checkouts and the edit worktree live; empty is `$VITRIFY_HOME/worktrees/<repo>-<hash>`, where `<repo>` is the primary checkout's directory name and `<hash>` the first 12 hex characters of the SHA-256 of its path |
| `lint.readset_budget_bytes` | `65536` | `VITRIFY_LINT_READSET_BUDGET_BYTES` | the reading-set budget; at least 1 |
| `harness.preferred` | `""` | `VITRIFY_HARNESS_PREFERRED` | the harness a run uses: `claude`, `codex`, `opencode`, or empty for the first of them the probe recorded as working |

Counts are integers; `run.jobs` and `run.repair_cycles` may be 0. A variable holding a value the
setting does not take is refused, naming the variable.

There is no setting for a session's time or spend: a session is stopped only for silence
(`run.stall_seconds`), and vitrify bounds its own loops instead. Why is in
[harnesses.md](harnesses.md#no-time-limit).

`authoring.approval = "human"` is the default: only the person who owns the design sets a TDD
`Approved`. With `"agent"`, the agent sets it itself once the TDD meets every readiness criterion
at the end of `vitrify schema tdd` but the one on its status; when one is not met, it sharpens the
TDD instead of approving it. The interview and design authority stay with the human in either mode.
A settings file without `[authoring]` stays valid at `schema = 3` and uses `human`.

`vitrify plan` suggests a higher `run.workers` when more units need code than can run at once.
[human/run-from-the-shell.md](../human/run-from-the-shell.md#settings-that-shape-a-run) says when
to change the others.

## Harness tables

Each harness has one table of flag spellings and one table per role. `vitrify init` writes the
shipped profiles, listed with the reasons for their models in
[harnesses.md](harnesses.md#shipped-profiles).

```toml
[harness.claude]
model_flag = ["--model", "{model}"]
effort_flag = ["--effort", "{effort}"]

[harness.claude.generate]
model = "opus"
effort = "medium"
brief = "lean"
tools = ["files", "check", "agents"]
```

`[harness.<name>]`, for `claude`, `codex` or `opencode`:

| Key | Type | Meaning |
|---|---|---|
| `model_flag` | array of strings | the CLI's model flag, with `{model}` where the model goes |
| `effort_flag` | array of strings | the CLI's effort flag, with `{effort}` where the effort goes |

`[harness.<name>.<role>]`, for the roles `generate` and `repair`:

| Key | Type | Meaning |
|---|---|---|
| `model` | string | the model; empty leaves out the model flag, so the harness's own default applies |
| `effort` | string | the effort; empty leaves out the effort flag. For OpenCode it is a variant name from the model's catalog entry |
| `brief` | string | the brief variant the role's sessions get: `lean` (the default), for frontier models, or `strict`, for small ones |
| `tools` | array of strings | what the role may do: `files`, `check`, `shell`, `agents`; absent or empty is a role with no tools |
| `args` | array of strings | more argv, as written; never a tool flag |
| `env` | table of strings | variables set for the role's sessions |

vitrify never reads a model's name to choose anything, so whoever changes a role's `model` sets its
`brief` too.

The tools are abstract, and vitrify spells each in the harness's own permission flags, so it knows
what a session may do and can tell the session:

| Tool | Gives a session |
|---|---|
| `files` | read, write, edit and search files |
| `check` | a shell that runs only `vitrify check` and `vitrify note`; a run gives it only to a role the probe recorded with `check = true` |
| `shell` | a shell that runs any command |
| `agents` | subagents, where the harness has them |

How each harness spells them is in [harnesses.md](harnesses.md#tools). The profiles are checked as
they load, and each of these is refused with exit 3, naming the file and the key:

- `args` that spell a flag vitrify builds from `tools`: `--tools`, `--allowedTools`,
  `--allowed-tools`, `--disallowedTools`, `--disallowed-tools`, `--permission-mode`,
  `--dangerously-skip-permissions`, `--strict-mcp-config`, `--sandbox`, or any argument containing
  `features.shell_tool`. The fix names the role's `tools`.
- `env` with `OPENCODE_PERMISSION`: OpenCode never reads it, so its rules would not hold.
- A Codex role whose `tools` list `check` (Codex's rules govern commands outside its sandbox, not
  inside it, so a shell confined to `vitrify check` cannot be enforced) or `agents` (Codex has no
  subagents).
- A `tools` entry that is not one of the four tools, or a `brief` other than `lean` or `strict`.
- A `model_flag` without `{model}` while a role sets `model`, an `effort_flag` without `{effort}`
  while a role sets `effort`, and an `effort_flag` containing `{model}` while a role sets `effort`
  but no `model`.

A session's argv is the headless spelling the probe recorded, then the filled-in model flag, the
filled-in effort flag, the flags of its tools, then `args`, then the prompt when the probe recorded
that the CLI takes it as its last argument (otherwise it goes on stdin). An `effort_flag` may also
contain `{model}` for a CLI that takes the model and its effort in one argument, as OpenCode
does with `provider/model#variant`; then it replaces the model flag for a role that sets an effort.
A session's variables are those the run gives every session (`VITRIFY_CONTROL`,
`VITRIFY_SESSION`, and a `PATH` with the running vitrify's directory first), then the role's `env`,
then those its tools need, each later one winning.

The headless spelling is not a setting: it is the probe record's, and only recorded spellings run.

### The shipped models and efforts

`vitrify init` writes these; config.toml decides from then on. Why each was chosen is in
[harnesses.md](harnesses.md#shipped-profiles).

| Harness | Role | `model` | `effort` | `brief` | `tools` |
|---|---|---|---|---|---|
| `claude` | `generate` | `opus` | `medium` | `lean` | `files`, `check`, `agents` |
| `claude` | `repair` | `opus` | `high` | `lean` | `files`, `check`, `agents` |
| `codex` | `generate` | `gpt-6.2-sol` | `medium` | `lean` | `files` |
| `codex` | `repair` | `gpt-6.2-sol` | `high` | `lean` | `files`, `shell` |
| `opencode` | `generate` | `amazon-bedrock/global.amazon.ergo-1.0` | `""` | `lean` | `files`, `check` |
| `opencode` | `repair` | `amazon-bedrock/global.amazon.ergo-1.0` | `""` | `lean` | `files`, `check` |

Ergo's reasoning effort is fixed, so both OpenCode roles leave `effort` empty, which leaves out the
variant.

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

A run sets `VITRIFY_CONTROL` and `VITRIFY_SESSION` for each session it starts, and
`VITRIFY_TEST_CHECKOUT` for each command `vitrify check` runs; they are not settings
([harnesses.md](harnesses.md#what-a-session-runs-with)).

## A repository file

```toml
# .vitrify/config.toml
schema = 3
mainline = "main"

[authoring]
approval = "agent"   # or "human" (the default): the design owner approves the TDD

[run]
workers = 8
check_seconds = 60

[harness.claude.repair]
model = "sonnet"
```
