# Harnesses

For the person who sets a machine up and keeps it working: which coding-agent CLIs vitrify drives,
how `vitrify init` and `vitrify probe` check them, the roles and their permissions, and the
profiles vitrify ships.

## The harnesses

vitrify runs every session as a headless process of a harness CLI, signed in the way you signed it
in; vitrify holds no credentials of its own.

| Harness | Program | Headless spelling the probe tries |
|---|---|---|
| Claude Code | `claude` | `claude -p --output-format stream-json --verbose` |
| Codex | `codex` | `codex exec --json --skip-git-repo-check` |
| OpenCode | `opencode` | `opencode run --format json` |

Each spelling streams the session as it happens, one JSON event per line, so a session's log holds
everything up to the moment it stops. From that stream vitrify reads the final text (whose last line
is the session's report), the shell commands the session ran, and the cost, where the harness
reports one: Claude Code and OpenCode do, Codex reports tokens only.

A run uses `harness.preferred` when it is set, else the first of `claude`, `codex` and `opencode`
that the probe recorded as working. A harness is working when it was found, its headless spelling
answered, and every role ran.

**What this release was checked against.** The Claude Code spellings and profiles were checked
against Claude Code 2.1.332, and the OpenCode ones against OpenCode 2.4.6. The Codex spellings
and profiles are researched, not checked on a machine with that CLI installed: `vitrify probe`
checks them on the machine that runs them, so a flag your version rejects fails there, naming the
table to fix, and not in a run.

## Roles

| Role | Runs | May |
|---|---|---|
| `generate` | a unit's first session | read and write files; no shell |
| `repair` | a repair session after a failed test pass | read and write files, and run the SDD's Bootstrap and its failing commands in a shell to check its fix |
| `judge` | one call for failures no path explains, or a unit out of repair attempts | nothing but answer the prompt |

The shipped profiles grant each role those permissions, so a run works right after `vitrify init`.
That is safe enough because a session runs in a pooled worktree outside your repository, and only
the paths its unit owns ever land. Whatever a session writes elsewhere is dropped and recorded.

## Shipped profiles

`vitrify init` writes these into `~/.vitrify/config.toml`. Edit them there, or override them per
repository; the keys are in [configuration.md](configuration.md#harness-tables).

### Claude Code

`model_flag = ["--model", "{model}"]`, `effort_flag = ["--effort", "{effort}"]`.

| Role | Model | Effort | Flags after them |
|---|---|---|---|
| `generate` | `opus` | `medium` | `--permission-mode acceptEdits --allowedTools Read,Write,Edit,Glob,Grep --tools Read,Write,Edit,Glob,Grep` |
| `repair` | `opus` | `high` | `--permission-mode acceptEdits --allowedTools Read,Write,Edit,Glob,Grep,Bash` |
| `judge` | `best` | `xhigh` | `--tools ""` |

`--model` takes an alias (`opus`, `sonnet`, `fable`, `best`, the strongest model the account
can reach) or a full model name; `--effort` takes `low`, `medium`, `high`, `xhigh` or `max`.
`--tools` sets the built-in tools a session has, and `--allowedTools` approves them without asking.
A `CLAUDE_CODE_EFFORT_LEVEL` variable in your shell outranks `--effort`.

### Codex

`model_flag = ["-m", "{model}"]`, `effort_flag = ["-c", "model_reasoning_effort=\"{effort}\""]`.

| Role | Model | Effort | Flags after them |
|---|---|---|---|
| `generate` | `gpt-6.1-sol` | `medium` | `--sandbox workspace-write -c features.shell_tool=false` |
| `repair` | `gpt-6.1-sol` | `high` | `--sandbox workspace-write` |
| `judge` | `gpt-6-astra` | `xhigh` | `--sandbox read-only -c features.shell_tool=false` |

`--sandbox workspace-write` lets a session edit its worktree; turning off the shell tool keeps a
session from running commands.

### OpenCode

`model_flag = ["--model", "{model}"]`, `effort_flag = ["--model", "{model}#{effort}"]`. Models are
`provider/model`: pick a provider you have credentials for. OpenCode 2.x takes the effort as a
variant in the same argument, `provider/model#variant` (there is no `--variant` flag), so the
effort flag contains `{model}` and replaces the model flag when a role sets an effort.

The defaults use `opencode/deepseek-v4.1-flash-free`, OpenCode's free open-weight DeepSeek V4.1
Flash, so `vitrify init` works without a paid provider; its variants are `low`, `high` and `max`.
For stronger sessions, pick a model your account can reach, such as `opencode/kimi-k3.1-pro` or
`opencode/glm-5.3`. Permissions are OpenCode's own JSON, set for each role in `env`:

| Role | Model | Effort | `OPENCODE_PERMISSION` |
|---|---|---|---|
| `generate` | `opencode/deepseek-v4.1-flash-free` | `low` | `{"edit":"allow","bash":"deny","webfetch":"deny"}` |
| `repair` | `opencode/deepseek-v4.1-flash-free` | `high` | `{"edit":"allow","bash":"allow","webfetch":"deny"}` |
| `judge` | `opencode/deepseek-v4.1-flash-free` | `max` | `{"edit":"deny","bash":"deny","webfetch":"deny"}` |

## What init and probe check

`vitrify init` probes once, after writing the defaults, and records what it found without asking.
`vitrify probe` probes again with the profiles of the home file, shows each change to the record,
and asks before writing it. Both run in an empty temporary directory, with a timeout of
`VITRIFY_PROBE_TIMEOUT_SECS` (60 s) per call, and probe the harnesses side by side.

1. **git**: `git --version`. Not found is a `FAIL`, and so is a git older than 2.38: vitrify
   needs `git merge-tree --write-tree`.
2. **Each harness**: `<program> --version`. Not on PATH is `untested`, which fails nothing while
   another harness works; a `--version` that fails is a `FAIL`.
3. **Its headless spelling**, with no role flags, over the prompt `Reply with the single word OK`:
   first on stdin, then as the last argument. The first way that exits 0 with a reply containing
   `OK` is recorded, and every run passes prompts that way.
4. **Each role**, side by side: the headless spelling with the role's flags, the prompt passed the
   recorded way, as a run will. So a flag the CLI rejects, or a model the account cannot reach,
   fails here and not mid-run.

With no harness working, the probe adds
`FAIL: no harness works: install and sign in to claude, codex or opencode, then vitrify probe`.
Each failing line names its fix:

```text
ok: git version 2.47.1
ok: claude 2.1.332 (Claude Code): claude -p --output-format stream-json --verbose, prompt on stdin
ok: claude generate: --model opus --effort medium --permission-mode acceptEdits --allowedTools Read,Write,Edit,Glob,Grep --tools Read,Write,Edit,Glob,Grep
ok: claude repair: --model opus --effort high --permission-mode acceptEdits --allowedTools Read,Write,Edit,Glob,Grep,Bash
FAIL: claude judge: --model best --effort xhigh --tools "": exit status 1: unknown model → fix [harness.claude.judge] in /home/you/.vitrify/config.toml, then vitrify probe
untested: codex: not found on PATH
untested: opencode: not found on PATH
```

A repository's override of a profile is not probed: the probe checks the machine's profiles. Run
`vitrify plan`, then a small run, after changing a repository's profile.

## The probe record

The `[probe]` tables at the end of `~/.vitrify/config.toml`:

```toml
# What `vitrify init` and `vitrify probe` found on this machine.
# Run `vitrify probe` rather than edit these tables.
[probe]
git = "git version 2.47.1"

[probe.claude]
found = true
version = "2.1.332 (Claude Code)"
headless = ["claude", "-p", "--output-format", "stream-json", "--verbose"]
prompt = "stdin"

[probe.claude.generate]
works = true

[probe.claude.repair]
works = true

[probe.claude.judge]
works = true

[probe.codex]
found = false

[probe.opencode]
found = false
```

| Key | Meaning |
|---|---|
| `probe.git` | `git --version`; absent when git was not found |
| `probe.<harness>.found` | whether the CLI is on PATH |
| `probe.<harness>.version` | the first line of its `--version` |
| `probe.<harness>.headless` | the headless spelling it accepted, program first |
| `probe.<harness>.prompt` | `stdin` or `argument`: how it takes the prompt |
| `probe.<harness>.failure` | why `--version` or the headless spelling failed |
| `probe.<harness>.<role>.works` | whether the role ran with its flags |
| `probe.<harness>.<role>.failure` | why it did not |

A record that does not read as one counts as empty: no harness is working until `vitrify probe`
rewrites it. `vitrify probe` replaces only these tables and keeps every other line of the file byte
for byte.
