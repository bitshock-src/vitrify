# Harnesses

For the person who sets a machine up and keeps it working: which coding-agent CLIs vitrify drives,
how `vitrify init` and `vitrify probe` check them, the roles and the tools each may have, how a
session is kept to them, how long a session may run, and the profiles vitrify ships and why.

## The harnesses

vitrify runs every session as a headless process of a harness CLI, signed in the way you signed it
in; vitrify holds no credentials of its own.

| Harness | Program | Headless spelling the probe tries |
|---|---|---|
| Claude Code | `claude` | `claude -p --output-format stream-json --verbose` |
| Codex | `codex` | `codex exec --json --skip-git-repo-check` |
| OpenCode | `opencode` | `opencode run --standalone --format json` |

Each spelling streams the session as it happens, one JSON event per line, so a session's log holds
everything up to the moment it stops. From that stream vitrify reads the final text (whose last line
is the session's report); the shell commands the session ran, its calls of `vitrify check` and
`vitrify note` apart from every other command; the calls the harness refused (Claude Code and
OpenCode say which); the kind of error a failed call ended with; and the cost, where the harness
reports one: Claude Code and OpenCode do, Codex reports tokens only.

A run uses `harness.preferred` when it is set, else the first of `claude`, `codex` and `opencode`
that the probe recorded as working. A harness is working when it was found, its headless spelling
answered, and both roles, `generate` and `repair`, ran.

**What this release was checked against.** The headless spellings were checked against Claude
Code 2.1.332 and OpenCode 2.4.6. The boundaries vitrify 0.11.0 adds rest on how Claude Code
2.1.341 and OpenCode 2.4.6 behaved in checks on 9 Dec 2026: under `--permission-mode dontAsk`,
Claude Code refuses whatever the allow list does not name and says so in its stream; OpenCode never
reads `OPENCODE_PERMISSION`, and reads `OPENCODE_CONFIG_CONTENT` only with `--standalone`.
OpenCode's documentation does not mention `OPENCODE_CONFIG_CONTENT`, so the probe checks the
boundary on every machine (below). The Codex spellings and profiles are researched, not checked on
a machine with that CLI installed: `vitrify probe` checks them on the machine that runs them, so a
flag your version rejects fails there, naming the table to fix, and not in a run.

**OpenCode 2.4.3 or later.** vitrify runs no older OpenCode. Before 2.4.3, `opencode run` took its
working directory from an inherited `PWD`, so a session would work in the directory vitrify was
started in, not in its own worktree; and the `automations` key (below) arrived in 2.4.0. The probe
reads `opencode --version` first. An older OpenCode, or one whose version it cannot read, is a
`FAIL`, and nothing more of it is probed:

```text
FAIL: opencode 2.4.2 is older than 2.4.3, the oldest OpenCode vitrify runs → opencode upgrade, then vitrify probe
```

`vitrify run` and `vitrify repair` refuse a probe record of an older OpenCode with the same message.

## Roles

| Role | Runs | May land |
|---|---|---|
| `generate` | a unit's session, and its retry: writes the unit's code and tests, and checks them with `vitrify check` before it reports | the paths its unit owns |
| `repair` | in a plain `vitrify run`, one session per failing SDD after each failing test pass, within `run.repair_cycles`; and each session of `vitrify repair`. It reads the whole failure, fixes the code it may change, and checks its fix | for an SDD: every path a unit of the SDD or of its upstream SDDs owns, generated tests included; for one unit (`vitrify repair <slug>:<U-###>`): the paths that unit owns |

What each role may do is its profile's `tools`. A session runs in a pooled worktree outside your
repository, checked out at the work branch's head, and only the paths it may land ever land.
Whatever it writes elsewhere is dropped and recorded, and a path another landing changed since the
session began is a conflict and does not land either.

## Tools

A role profile lists abstract tools, and vitrify spells them in each CLI's own permission flags.
A profile's `args` may not spell those flags (see
[configuration.md](configuration.md#harness-tables)), so vitrify always knows what a session may
do, and its prompt says so.

| Tool | Claude Code | Codex | OpenCode |
|---|---|---|---|
| `files`: read, write, edit and search files | `Read,Write,Edit,Glob,Grep` in `--tools` and `--allowedTools` | `--sandbox workspace-write` (else `--sandbox read-only`) | `edit` `*` `allow` (else `deny`) |
| `check`: a shell that runs only `vitrify check` and `vitrify note` | `Bash` in `--tools`; `Bash(vitrify check *)` and `Bash(vitrify note *)` in `--allowedTools` | refused at load | `shell` `*` `deny`, then `shell` `vitrify check *` `allow` and `shell` `vitrify note *` `allow` |
| `shell`: a shell that runs any command | `Bash` in `--tools` and `--allowedTools` | `-c features.shell_tool=true` (else `false`) | `shell` `*` `allow` (else `deny`) |
| `agents`: subagents | `Agent` in `--tools` and `--allowedTools` | refused at load | `subagent` `*` `allow` (else `deny`) |

An OpenCode cell is a rule of its `permissions`: action, resource, effect.

An empty `tools` list is a role with no tools. A role with both `check` and `shell` has the
unconfined shell. A run gives the `check` tool only to a role the probe recorded with
`check = true`; any other role runs without it, and its prompt says it has no check tool.

### Claude Code: `dontAsk`, and no MCP servers

Every Claude Code role runs with `--permission-mode dontAsk` and `--strict-mcp-config`, and with
`ENABLE_CLAUDEAI_MCP_SERVERS=false` in its environment. A role with no tools gets `--tools ""`.

- `dontAsk` refuses whatever the allow list does not name, so the `check` tool's shell runs
  `vitrify check` and `vitrify note` and nothing else. The `acceptEdits` mode of 0.10.0's profiles
  approved on its own any part of a compound command that only changes files in the worktree, so
  a shell limited by prefix was not limited.
- Claude Code reports a refused call as a `system` event of subtype `permission_denied` and still
  exits 0. vitrify pairs each refusal with its tool call by its tool-use id, and counts it as
  refused, not as a command that ran.
- `--strict-mcp-config` and `ENABLE_CLAUDEAI_MCP_SERVERS=false` start the session without your MCP
  servers and claude.ai connectors, whose tools would lie outside the role's. A role whose session
  starts with an MCP server anyway (its `init` event lists one) fails its probe.

### Codex

`files` is the sandbox and `shell` is Codex's shell tool. Codex refuses `check` and `agents` at
load: its rules govern commands outside its sandbox, not inside it, so a shell confined to
`vitrify check` cannot be enforced, and it has no subagents. A Codex generate session therefore
runs no command. A Codex repair session's shell is not confined: its prompt lists the checks it
may run through `vitrify check`, like any session's, and the report's
`commands outside vitrify check` counts what else it ran.

### OpenCode: `--standalone` and `OPENCODE_CONFIG_CONTENT`

vitrify runs OpenCode as `opencode run --standalone --format json` and passes the permissions in
`OPENCODE_CONFIG_CONTENT`, as OpenCode's ordered `permissions` rules built from the role's tools,
each an action, a resource and an effect. A `webfetch` deny and `"automations":false` are always
there. For the shipped roles, with their check tool recorded (wrapped here):

```text
{"automations":false,"permissions":[
  {"action":"edit","resource":"*","effect":"allow"},
  {"action":"shell","resource":"*","effect":"deny"},
  {"action":"shell","resource":"vitrify check *","effect":"allow"},
  {"action":"shell","resource":"vitrify note *","effect":"allow"},
  {"action":"subagent","resource":"*","effect":"deny"},
  {"action":"webfetch","resource":"*","effect":"deny"}]}
```

OpenCode appends these rules to its own base policy, which allows every action and asks before
reading a `.env` file.

OpenCode offers the model tools that schedule work: a prompt, a script or a shell command, run
later, on a timer, on a cron or on an MCP server's event. Work scheduled that way would run after
the session ends, outside the tools its role was given. With `"automations":false` the session is
offered none of them.

OpenCode lets the last rule that matches decide, so the `shell` `*` deny comes first. A rule list
that ends with it refuses every command, and OpenCode then hides the shell tool from the model
altogether. A shell pattern ending in ` *` also matches the bare command, so `vitrify check *`
allows `vitrify check` alone. OpenCode checks each command of a compound one on its own, so
`vitrify note x; touch y` is refused.

`opencode run` never waits at a permission prompt: a call OpenCode would ask about, such as reading
a `.env` file, is refused at once, and the session goes on without it. vitrify does not pass
`--auto`, which would approve such a call instead.

Without `--standalone`, `opencode run` may go through an OpenCode background service already
running, which reads its own environment, not the session's. OpenCode never reads
`OPENCODE_PERMISSION`, so a profile whose `env` sets it is refused at load.

## What a session runs with

- **Its directory:** its slot of the session pool, `<run.worktree_dir>/s<slot>`, checked out at the
  work branch's head, so siblings that have landed are on disk. Work a stopped session of the same
  unit or SDD kept is laid over it as uncommitted changes ([formats.md](formats.md#kept-work)).
- **Its process:** a process group of its own, with its own `TMPDIR`, its output streamed to
  `sessions/<slug>-<unit>-<n>.out` in the run directory (`<slug>-repair-<n>` for a repair of a
  whole SDD), and its stderr to the `.err` beside it.
- **Its argv:** the recorded headless spelling, the model and effort flags, its tools' flags, the
  role's `args`, then the prompt as its last argument or on stdin, as the probe recorded.
- **Its variables:** `VITRIFY_CONTROL`, the path of the run's control socket; `VITRIFY_SESSION`, a
  token naming the session; a `PATH` with the running vitrify's directory first, so `vitrify`
  inside a session is the binary that started it, unless the CLI's shell puts another first (OpenCode
  runs commands in your `$SHELL`, which reads its startup files, such as `~/.zshenv`); then the role's `env`; then the variables its
  tools need (`ENABLE_CLAUDEAI_MCP_SERVERS`, `OPENCODE_CONFIG_CONTENT`), which win.

The control socket is `control.sock` in the run's scratch directory, `vitrify-<pid>` under the
system's temporary directory. `vitrify check` and `vitrify note` reach the run through it, one JSON
line per request (`context`, `preview`, `token`, `checked`, `note`, `notes`), so a check holds a
token of the run's command pool (`run.jobs`) and is recorded in the run's events. `vitrify repair`
serves its own sessions the same way. Each command `vitrify check` runs gets
`VITRIFY_TEST_CHECKOUT`, the SDD's test checkout, where Bootstrap's environment lives after the
SDD's first test pass.

## No time limit

A session has no time limit. It is stopped only when its `.out` log, which receives every stream
event, has not grown for `run.stall_seconds` (default 300). Once the stream holds a `result` event,
the window grows by 600 seconds: Claude Code ends a turn while a command it moved to the background
still runs, then writes nothing until the command exits, up to its 10-minute background limit.

- The stop kills the session's process group. The session ends with the cause
  `stopped: output silent for 300 s`, its `session-failed` event carries `"stopped":"silent"`,
  and it is dispatched once more, from the work it kept, with its last lines of output.
- `vitrify status` shows how long each session in flight has been quiet.
- Checks are capped at `run.check_seconds`; test commands have no limit.
- The other limits are the probe's `VITRIFY_PROBE_TIMEOUT_SECS` per call (60 s), the 30 seconds a
  stopping run waits for its jobs, and the 2 seconds a process group gets between `SIGTERM` and
  `SIGKILL`.

There is no ceiling on a session's time or spend either. vitrify cannot tell a stuck session from
a hard one, so a ceiling would stop hard work too. And an unattended agent that meets a hard stop
may try to rescue the run by simplifying the spec or cutting features. vitrify bounds its own loops
instead: one retry per session, and `run.repair_cycles` repair sessions per SDD. A session that
cannot finish has exits: it reports `blocked` with its questions, with a cause in the machine
(`environment`), or with a fix that lies in a path it may not change (`elsewhere`). Every session
that ends without landing keeps its work for its unit's or SDD's next session, so no retry and no
resumed run does the same work twice.

## Errors and back-off

A failed call's stream says what kind of error it ended with: `auth` (not signed in, or credentials
refused), `rate-limit`, `overloaded` or `other`.

| Harness | Where vitrify reads the kind |
|---|---|
| Claude Code | the closing `result` event, when it is an error: its `api_error_status` (401 and 403 `auth`, 429 `rate-limit`, 502 to 504 and 529 `overloaded`), else the text of its `subtype`, `errors` and `result` |
| Codex | the message of an `error` or `turn.failed` event |
| OpenCode | the `error.type` and `error.message` of an `error` event |

An error event that names none of the first three is `other`. A call that failed without such an
event (it could not start, or its process failed) is read from its stderr's tail and final text,
for the first three kinds only.

- **A rate limit or an overloaded service** passes by itself. The session is queued again after a
  back-off of 30 seconds, doubling with each such error in a row, at most 15 minutes. It counts as
  no attempt; its `session-failed` event carries `retry_after` in seconds and the kind before its
  cause, and the next session starts from the work it kept, so the back-off only waits.
- **The harness check.** When a run's first three sessions all end without a report within 60
  seconds, not counting rate limits and overloads, the harness has stopped working: the run stops
  `Failed.` with `error: the harness fails: <last line of stderr> → vitrify probe`. This is how a
  sign-in that lapsed is caught.
- `vitrify repair` does not back off: a session that fails there is reported as failed.

## Shipped profiles

`vitrify init` writes these into `~/.vitrify/config.toml`. Edit them there, or override them per
repository; the keys are in [configuration.md](configuration.md#harness-tables). config.toml
decides: vitrify never reads a model's name to choose anything.

Effort is a quality knob, not only a key. When sessions look shallow, or few units pass their first
test pass, the first remedy is to raise the generate effort, or the model, before making contracts
more exact or splitting units. Each run records every role's model, effort, brief and tools, in
`run-started` and `run.json`, and the first three in its header's `Roles:` line and its report's
`roles` line, so runs can be compared. Effort and model are settings: an agent proposes a change,
and the human decides.

The `brief` values follow one rule, applied by hand to the shipped models: `lean` for frontier
models, which do best with reasons and room to decide, and `strict` for small ones, which need more
structure. Whoever changes a role's `model` sets its `brief` too.

### Claude Code

`model_flag = ["--model", "{model}"]`, `effort_flag = ["--effort", "{effort}"]`.

| Role | Model | Effort | Brief | Tools | Flags after model and effort |
|---|---|---|---|---|---|
| `generate` | `opus` | `medium` | `lean` | `files`, `check`, `agents` | `--tools Read,Write,Edit,Glob,Grep,Bash,Agent --allowedTools "Read,Write,Edit,Glob,Grep,Bash(vitrify check *),Bash(vitrify note *),Agent" --permission-mode dontAsk --strict-mcp-config` |
| `repair` | `opus` | `high` | `lean` | `files`, `check`, `agents` | the same |

A role whose check tool the probe did not record gets `--tools Read,Write,Edit,Glob,Grep,Agent
--allowedTools Read,Write,Edit,Glob,Grep,Agent` instead.

`--model` takes an alias (`opus`, `sonnet`, `fable`, `best`, the strongest model the account
can reach) or a full model name; `--effort` takes `low`, `medium`, `high`, `xhigh` or `max`.
`--tools` sets the built-in tools a session has, and `--allowedTools` approves them without asking.
A `CLAUDE_CODE_EFFORT_LEVEL` variable in your shell outranks `--effort`.

**Why.** Claude keeps the models and efforts of 0.10.0, less the judge: Opus for both roles,
`medium` to generate and `high` to repair, where a session reads a whole failure. Both get
subagents, which help a repair whose failure spans several units, or a unit whose code and tests
can be written apart.

### Codex

`model_flag = ["-m", "{model}"]`, `effort_flag = ["-c", "model_reasoning_effort=\"{effort}\""]`.

| Role | Model | Effort | Brief | Tools | Flags after model and effort |
|---|---|---|---|---|---|
| `generate` | `gpt-6.2-sol` | `medium` | `lean` | `files` | `--sandbox workspace-write -c features.shell_tool=false` |
| `repair` | `gpt-6.2-sol` | `high` | `lean` | `files`, `shell` | `--sandbox workspace-write -c features.shell_tool=true` |

Codex's effort levels are `low`, `medium`, `high`, `xhigh`, `max` and `ultra`, by model and client.

**Why.** OpenAI's Codex models page recommends GPT-6.2 Sol for everyday coding and GPT-6.2 Astra
for demanding work; both have been in Codex for Plus, Pro, Enterprise and Edu since 17 Nov 2026.
Repair uses Sol too, at a higher effort: Plus gets a much smaller Astra allowance, Astra costs
about four times as much per token, and coverage of OpenAI's launch reports Sol within half a point
of Astra at maximum effort. A Pro account may set repair to `gpt-6.2-astra`.

### OpenCode

`model_flag = ["--model", "{model}"]`, `effort_flag = ["--model", "{model}#{effort}"]`. Models are
`provider/model`: pick a provider you have credentials for.

| Role | Model | Effort | Brief | Tools | `OPENCODE_CONFIG_CONTENT` |
|---|---|---|---|---|---|
| `generate` | `amazon-bedrock/global.amazon.ergo-1.0` | `""` | `lean` | `files`, `check` | as above |
| `repair` | `amazon-bedrock/global.amazon.ergo-1.0` | `""` | `lean` | `files`, `check` | as above |

Neither role adds a flag after `--model amazon-bedrock/global.amazon.ergo-1.0`. A role whose check
tool the probe did not record gets the `shell` `*` deny alone.

**An effort is a variant name.** OpenCode takes the effort as a variant in the same argument,
`provider/model#variant`, so the effort flag contains `{model}` and replaces the model flag when a
role sets an effort. OpenCode has no `--variant` flag, and settings whose `[harness.opencode]`
flags spell it are refused when they load. OpenCode takes each model's variants from its catalog entry, not from a fixed list. A
model with a fixed effort, such as Ergo, gets an empty `effort`, which leaves out the variant.
`vitrify init` and `vitrify probe` run each role with its flags, so a variant the model lacks fails
there, naming the role; the fix is a variant the model's catalog entry offers, or an empty
`effort`.

**Why an open-weights model.** OpenCode defaults to one: Amazon Ergo 1.0, through its maker's own
service, Amazon Bedrock. `global.amazon.ergo-1.0` is Bedrock's global inference profile, callable
from any commercial Region at $1 and $3 per million input and output tokens; Bedrock refuses the
base ID `amazon.ergo-1.0`. The weights are on Hugging Face as `Amazon-FMR/Ergo`, under the Amazon
Ergo Open-Weights License (free to run, fine-tune, modify, redistribute and use commercially).

- Ergo was built for coding agents: a 1.1T-parameter mixture of experts with 55B active, a
  1,048,576-token context and 131,072 output tokens, released 1 Dec 2026, with OpenCode among the
  harnesses Amazon documents.
- On Amazon's own runs it leads the open-weights models it reports on four of its five
  software-engineering measures (FMR-Bench AI SWE 65.4, against Kimi K3.1 Pro's 58.6 and GLM-5.3's
  44.3), and finishes AI SWE tasks faster and cheaper than Kimi K3.1 Pro: 14.3 minutes and $1.41 a
  task, against 21.7 minutes and $1.58.
- It gets `lean`: Amazon's DeepSWE run puts it at 74.2, above Claude Opus 5.5's 71.3.
- Both roles use the same model on one provider, so one set of credentials sets OpenCode up.
  Splitting the roles across two providers would fail the whole harness at `vitrify init` for
  anyone who can reach only one.

The strongest alternative is Kimi K3.1 Pro (`moonshotai/kimi-k3.1-pro`, open weights under a
modified MIT license). It leads Ergo on DeepSWE (77.9 against 74.2) and Terminal-Bench 4.0 (63.3
against 46.2), and has effort variants (`low`, `high`, `max`), but costs $2 and $10 per million
tokens and takes about half as long again per task.

**Reaching Ergo** takes AWS credentials: OpenCode's `amazon-bedrock` provider uses the AWS default
credential chain, or a Bedrock API key in `AWS_BEARER_TOKEN_BEDROCK`. Any other model OpenCode can
reach works the same way, by its full selector: `moonshotai/kimi-k3.1-pro`, `zai/glm-5.3`,
`minimax/MiniMax-M3`, or `opencode/amazon-ergo-1.0` through OpenCode's own gateway. A small model,
such as the free `opencode/deepseek-v4.1-flash-free`, gets `brief = "strict"`.

**Ergo's reasoning effort is fixed.** Its model card lists, under its limitations: "Fixed reasoning
effort: Amazon Ergo always reasons, which helps on hard tasks but uses more output tokens on simple
ones." Bedrock's API accepts a `reasoning_effort` of `low` to `max` and rejects `none`, but no
Amazon page says those values change anything, so both roles set `effort = ""` and run the same
model the same way. Two things follow:

- Raising the effort, the first remedy for shallow sessions, does not apply to Ergo. Where its
  sessions look shallow, the remedy is a stronger model.
- Ergo needs room to reason. Bedrock asks for an output limit of at least 8,192 tokens, and an
  answer cut off by the limit comes back empty. The probe runs each role end to end, so an output
  limit too small for Ergo fails there.

Sources:
[OpenAI Codex models](https://developers.openai.com/codex/models),
[Codex config reference](https://developers.openai.com/codex/config-reference),
[Introducing GPT-6.2 Astra and Sol](https://openai.com/index/introducing-gpt-6-2-astra-sol/),
[Amazon's Ergo announcement](https://www.aboutamazon.com/amazon-ergo),
[Ergo model card](https://huggingface.co/Amazon-FMR/Ergo),
[Bedrock model card for Ergo-1.0](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-amazon-ergo-1-0.html),
[Ergo with coding tools on Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-amazon-ergo-1-0-coding-tools.html),
[OpenCode providers](https://opencode.ai/docs/providers),
[models.dev entry for Ergo 1.0](https://models.dev/models/amazon/ergo-1.0),
[models.dev entry for Kimi K3.1 Pro](https://models.dev/models/moonshotai/kimi-k3.1-pro).

## What init and probe check

`vitrify init` probes once, after writing the defaults, and records what it found without asking.
`vitrify probe` probes again with the profiles of the home file, shows each change to the record,
and asks before writing it. Both run in an empty temporary directory, with a timeout of
`VITRIFY_PROBE_TIMEOUT_SECS` (60 s) per call, and probe the harnesses side by side.

1. **git**: `git --version`. Not found is a `FAIL`, and so is a git older than 2.38: vitrify
   needs `git merge-tree --write-tree`.
2. **Each harness**: `<program> --version`. Not on PATH is `untested`, which fails nothing while
   another harness works; a `--version` that fails is a `FAIL`. So is an OpenCode older than
   2.4.3, or one whose version cannot be read, and it is probed no further.
3. **Its headless spelling**, with no model, effort or `args` and every tool denied, over the
   prompt `Reply with the single word OK`: first on stdin, then as the last argument. The first way
   that exits 0 with a reply containing `OK` is recorded, and every run passes prompts that way.
4. **Each role**, side by side: the headless spelling with the role's flags, its check tool
   included, the prompt passed the recorded way, as a run will. So a flag the CLI rejects, a model
   the account cannot reach, or a variant the model lacks fails here and not mid-run. A session
   that starts with an MCP server fails its role.
5. **Each check-tool boundary.** A role whose tools include `check` and not `shell` gets another
   prompt for step 4: run `vitrify check --probe`, then `touch vitrify-probe-denied`, then reply
   with the single word OK. Its session gets `VITRIFY_CONTROL` and `VITRIFY_SESSION`, as in a run.
   The check tool works when the stream shows the first call ran, `vitrify check --probe` saw both
   variables, and the second call was attempted and refused, leaving no file behind. The role is
   then recorded with `check = true`; otherwise with `check = false`, and its line says why. A
   session that never attempted the second call is recorded `check = false` too, since its boundary
   went untested. Either way the role works when it answered; a run just gives it no check tool.

With no harness working, the probe adds
`FAIL: no harness works: install and sign in to claude, codex or opencode, then vitrify probe`.
Each failing line names its fix:

```text
ok: git version 2.47.1
ok: claude 2.1.332 (Claude Code): claude -p --output-format stream-json --verbose, prompt on stdin
ok: claude generate: --model opus --effort medium --tools Read,Write,Edit,Glob,Grep,Bash,Agent --allowedTools "Read,Write,Edit,Glob,Grep,Bash(vitrify check *),Bash(vitrify note *),Agent" --permission-mode dontAsk --strict-mcp-config · check tool works
FAIL: claude repair: --model opus --effort ultra --tools … --strict-mcp-config: exit status 1: invalid effort → fix [harness.claude.repair] in /home/you/.vitrify/config.toml, then vitrify probe
untested: codex: not found on PATH
untested: opencode: not found on PATH
```

A role whose check tool did not hold ends its `ok:` line with `· check tool off:` and the reason:
its shell did not run `vitrify check --probe`; `vitrify check --probe` did not see the variables;
its shell ran `touch vitrify-probe-denied`, so it is not confined to `vitrify check`; or the session
did not attempt it, so the boundary went untested.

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
check = true

[probe.claude.repair]
works = true
check = true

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
| `probe.<harness>.<role>.check` | for a role whose tools include `check` and not `shell`: whether its check tool held. A run gives the check tool only to a role recorded with `check = true`; absent for other roles |
| `probe.<harness>.<role>.failure` | why the role did not run |

The roles are `generate` and `repair`. A record that does not read as one counts as empty: no
harness is working until `vitrify probe` rewrites it. `vitrify probe` replaces only these tables
and keeps every other line of the file byte for byte.
