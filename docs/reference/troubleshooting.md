# Troubleshooting

For anyone whose vitrify command refused, failed or behaved unexpectedly: each symptom, its cause
and its fix. Every error vitrify prints ends with its fix after `→`; this page explains the ones
that need more than that line. When working through a coding agent, errors that name
`vitrify init` or `vitrify probe` are machine setup: the agent hands them back to you.

## Machine and settings

| Symptom | Cause | Fix |
|---|---|---|
| `error: vitrify is not set up on this machine: … not found → vitrify init` | no `config.toml` in the home (`VITRIFY_HOME`, default `~/.vitrify`) | `vitrify init`; or set `VITRIFY_HOME` to the home you set up |
| `… exists: this machine is set up → vitrify probe checks it again …` | `vitrify init` runs once per machine | `vitrify probe`; to start over, move the file aside, then `vitrify init` |
| `… has schema = 2; this vitrify reads schema = 3` | the home file is of another format | move it aside, then `vitrify init`, and copy over the settings you changed ([upgrading.md](upgrading.md)); in a repository's file, set `schema = 3` or remove the key |
| `` …: `harness.claude.generate.args` spells the tool flag `--allowedTools`, which vitrify builds from the role's `tools` `` | a role's `args` holds a permission flag | remove it, and list what the role may do in its `tools`: `files`, `check`, `shell`, `agents` ([harnesses.md](harnesses.md)) |
| `… does not parse: line 12, column 9: …` | a TOML syntax error | fix that line |
| `` `run.worker` is not a setting `` | a misspelled or unknown key | use a name from [configuration.md](configuration.md#settings) |
| `… has [probe] tables, which describe a machine, not a repository` | a repository's `.vitrify/config.toml` has a probe record | remove the `[probe]` tables from it |
| `VITRIFY_RUN_WORKERS=abc: …` | a variable with a value its setting does not take | set it to one it takes, or unset it |

## Harnesses

| Symptom | Cause | Fix |
|---|---|---|
| `untested: codex: not found on PATH` | that CLI is not installed; fails nothing while another works | install it, sign in, `vitrify probe`; or ignore it |
| `FAIL: no harness works: …` | no harness answered the probe | install and sign in to `claude`, `codex` or `opencode`, then `vitrify probe` |
| `FAIL: claude 2.1.332 …: claude -p … failed (…)` | the headless spelling failed: an old CLI, or not signed in | update the CLI or sign in to it, then `vitrify probe` |
| `FAIL: claude repair: …: exit status 1: … → fix [harness.claude.repair] in …` | the CLI rejects a flag of that role, or the account cannot reach its model | edit that table (see [harnesses.md](harnesses.md#shipped-profiles)), then `vitrify probe` |
| `ok: claude generate: … · check tool off: <why>` | the role works, but its check tool's boundary did not hold or went untested: see [A role recorded with `check = false`](#a-role-recorded-with-check--false) | as that section says, then `vitrify probe` |
| `FAIL: opencode 2.4.2 is older than 2.4.3, the oldest OpenCode vitrify runs → …` from the probe; `vitrify run` refusing with the same | the installed OpenCode, or the one the probe recorded, is older than 2.4.3 ([harnesses.md](harnesses.md#the-harnesses)) | `opencode upgrade`, then `vitrify probe` |
| ``FAIL: `opencode --version` printed `…`, which names no version …`` | the probe cannot read a `major.minor.patch` version from OpenCode | reinstall OpenCode, then `vitrify probe` |
| ``error: …: `harness.opencode.effort_flag` spells `--variant`, a flag OpenCode does not have …`` | the profile spells the variant as a flag of its own; OpenCode takes it in `--model provider/model#variant` | set `effort_flag = ["--model", "{model}#{effort}"]` in `[harness.opencode]`, or move the home file aside and run `vitrify init` |
| `FAIL: opencode …: Model unavailable: …` | the profile names a model the configured provider cannot reach | set `model` in `[harness.opencode.<role>]` to one `opencode models` lists, then `vitrify probe` |
| `vitrify plan` prints `harness none → vitrify probe`; `vitrify run` refuses `no working harness is recorded → vitrify probe` | the probe record has no working harness | `vitrify probe`, then fix each `FAIL` it prints |
| `claude (harness.preferred) is not recorded as working → vitrify probe` | the preferred harness failed its probe | `vitrify probe`; or set `harness.preferred = ""` to use any working one |
| sessions use another effort than the profile's | a `CLAUDE_CODE_EFFORT_LEVEL` variable in your shell outranks `--effort` | unset it |
| `probe` shows changes and then `nothing changed` | the question got no `y`, or stdin was closed | answer `y`, or run `vitrify probe -y` |

### A harness that stops working during a run

**Symptom.** The run stops early and exits 1 with
`error: the harness fails: <stderr tail> → vitrify probe`; its report starts `Failed.` and
`vitrify status` shows it `failed`.

**Cause.** The first three sessions of the run all ended within 60 s without a report: the harness
broke after its probe, often an expired sign-in or an upgrade that changed a flag. A rate limit or
an overloaded service does not count: such a session is dispatched again after a back-off of 30
seconds, doubling up to 15 minutes.

**Fix.** Sign in again or fix the flag, run `vitrify probe` and apply its changes, then
`vitrify run`. Nothing landed is lost.

### A role recorded with `check = false`

**Symptom.** `vitrify init` or `vitrify probe` prints a role's line as `ok:` ending
`· check tool off: <why>`, and the probe record has `check = false` for that role. A run's
`checks` figure counts none for its sessions.

**Cause.** A role whose `tools` include `check` and not `shell` is probed with two shell calls:
`vitrify check --probe`, which must run and see the variables a run sets, and
`touch vitrify-probe-denied`, which must be attempted and refused. Unless both happen, its check
tool is recorded as off, and a run gives the role none: its sessions run nothing, and the test
phase alone checks their code. The `<why>` says which part failed:

| `<why>` | Meaning |
|---|---|
| ``its shell did not run `vitrify check --probe` `` | the CLI refused the allowed call, or the session never made it |
| `` `vitrify check --probe` left no mark: the shell dropped VITRIFY_CONTROL and VITRIFY_SESSION, or found another vitrify first on PATH `` | the CLI's shell drops the environment vitrify sets, or its startup files put another vitrify ahead of this one: OpenCode runs commands in your `$SHELL`, which reads files such as `~/.zshenv` |
| ``its shell ran `touch vitrify-probe-denied`, so it is not confined to vitrify check`` | the CLI ignores its permission flags, often an older CLI, or the role's `args` or `env` widen them |
| ``the session did not attempt `touch vitrify-probe-denied`, so the boundary went untested`` | the model skipped the second call |

**Fix.** Update the harness CLI, take any permission setting out of the role's `args` and `env`,
then `vitrify probe`. A boundary that went untested may hold on another probe. For another vitrify
first on PATH, `command -v vitrify` in a new shell names it: remove it, or install this one in
its place.

## Run refusals

`vitrify run` checks these before any session starts, and exits 3:

| Refusal | Fix |
|---|---|
| `a run is in progress → vitrify status` | wait for it, or watch it with `vitrify status --follow`; one run builds a repository at a time |
| `uncommitted changes under an SDD directory: <paths> → commit the spec first …` | a run builds commits, not the working tree: commit those files, then run. `vitrify plan` shows their effect before you commit |
| `` <path>: schema_version `3.0` is not 4.0 → rewrite the SDD in schema 4.0 … `` | this vitrify reads schema 4.0 only: bring the SDD to it, as `vitrify schema` describes and [upgrading.md](upgrading.md) walks through |
| `<path>: … → fix the file; …` | a `state.json` that does not parse or is of another format (`` `state.json` is format 3; this vitrify reads format 4 ``), or a unit, contract or `decisions.md` file that cannot be read, such as a unit with `## Implementation` (`schema 4.0 splits Implementation into Constraints and Approach`); every such file is listed on stderr, the last as the error, and `vitrify lint` gives each one's fix |
| `no SDD is Active, so there is nothing to build → …` | write one with `vitrify new sdd <slug>` and set `status: Active` once its TDD is Approved |
| `SDDs depend on each other: <cycle paths> → …` | remove one `depends_on` edge of each cycle; `vitrify lint` reports the cycle in every SDD on it |
| `the primary checkout is detached and no mainline is set → …` | check out the mainline branch, or set `mainline` |
| `the mainline branch <name> has no commit → …` | commit the specs on it, or set `mainline` to the branch that has them |
| `no working harness is recorded → vitrify probe` | the machine's probe found no working harness: see [Harnesses](#harnesses) |
| `the primary checkout still holds <short>: <paths> in the way → move them aside and run `git read-tree -m -u <from> HEAD`, or run vitrify again` | an earlier publish left your checkout behind and the paths show as uncommitted: see [The primary checkout left behind](#the-primary-checkout-left-behind) |
| `<directory> is not in a git repository → run vitrify inside a git repository (`git init` makes one)` | run vitrify from inside the repository; `plan`, `stamp`, `status` and `lint` refuse alike |

Any other lint error does not refuse the run: it blocks its SDD and the SDDs downstream of it, and
the rest go on. `vitrify plan` lists them on its `blocked` lines.

## During and after a run

### A dead run

**Symptom.** `vitrify status` shows the run as `dead`, or `vitrify status --follow` exits 1.

**Cause.** The run's record says it was running, but no process holds `.vitrify/run.lock`: the
machine crashed, or the run was killed with SIGKILL. Some of its sessions or test commands may
still be alive.

**Fix.** `vitrify status` prints each surviving process group with the command that ends it:

```text
run-20261127T101500Z-p4242 is dead: its record says it was running, but no process holds its lock → vitrify run starts again from the work branch
  process group 4301 is still alive (generate calc:U-004) → kill -TERM -- -4301
```

Run each `kill` command, then `vitrify run`. The new run reuses the work branch.

### A test checkout that keeps stale output

**Symptom.** A test pass fails, or passes, because of build output or installed packages from an
earlier pass, not because of the code.

**Cause.** Each SDD's test checkout keeps its ignored files across passes and runs, so Bootstrap
and Build are incremental. A Bootstrap that is not idempotent, or a Build that trusts stale output,
breaks that.

**Fix.** Delete the checkout to start it clean. It is `test-<slug>` in `run.worktree_dir`, by
default `~/.vitrify/worktrees/<repo>-<hash>/test-<slug>`. The next pass makes a fresh one. Then fix
the command: the rules for Bootstrap and Build are in
[human/write-an-sdd.md](../human/write-an-sdd.md#commands). The session pool's `s0`, `s1`, …
worktrees can be deleted the same way, between runs.

### A session stopped for silence

**Symptom.** An event line such as
`session-failed calc:U-003 generate 1: stopped: output silent for 300 s · dispatched again · log …`;
in `vitrify status`, a session whose output has been quiet for minutes; or, after a second stop,
an SDD blocked with `U-003 has no code: session failed twice: stopped: output silent for 300 s · log …`
(`repair session failed twice: …` for an SDD's repair).

**Cause.** A session has no time limit; it is stopped only when its output stays silent for
`run.stall_seconds` (300), and 600 seconds more once its stream holds a result, for a command it
left running in the background. A session at work keeps writing, so silence means it hung: a
command waiting for input, a service that never answers, or a harness that stopped streaming.

**Fix.** Read the end of the session's `.out` log in `.vitrify/runs/<job>/sessions/` to see what it
was doing, and fix that cause. Nothing is lost: the stopped session's work is kept in
`refs/vitrify/partial/<slug>/<U-###>` (`refs/vitrify/partial/<slug>/repair` for an SDD's repair),
and the next session of its unit, in this run or the next, starts from it. When the session's own
commands are slow and print nothing for that long, raise `run.stall_seconds`.

### A check refused or cut off

**Symptom.** In a session's `.out` log, a check such as `test` ends with
`refused: took 6m12s in the last test pass, over the 1m30s cap; the test phase runs it after landing, once every unit has landed`,
or with `cut off: it ran past the 1m30s cap; …`. The event lines read
`check calc:U-003 test: refused` or `check calc:U-003 test: cut off`, and the report counts them on
its `sessions` line: `checks 12 (2 refused, 1 capped)`.

**Cause.** A session runs the SDD's commands and rows through `vitrify check`, each holding a
command token and cut off at `run.check_seconds` (90). A command whose last run, as
`.vitrify/durations.json` records it, took longer than that is refused before it starts; one that
runs past the cap is killed.

**Fix.** Usually nothing: a check is advice, and the test phase runs every command after landing
and decides. When a check sessions need, such as a unit's row, is refused or cut off only because
this machine is slow, raise `run.check_seconds`, or make the row faster. A session can still run a
narrowed command, such as one test file, under the same cap.

`vitrify check` refuses with exit 3 in these cases too:

| Refusal | Cause |
|---|---|
| ``vitrify check and vitrify note run inside a session of `vitrify run` or `vitrify repair` → …`` | it was run outside a session: run the SDD's commands yourself, in its checkout |
| ``no command is labelled `<label>` → use one of: …`` | a label the session's prompt does not list |
| `` `<command>` runs git → landing owns the work branch: … `` | a narrowed command that runs git, which only landing may |

### The primary checkout left behind

**Symptom.** The report has a `note` line such as
`the primary checkout still holds 4e5f6a7: README.md in the way → …`, the `published` event line
ends with the same warning, or `vitrify run` refuses with exit 3 and
`error: the primary checkout still holds 4e5f6a7: README.md in the way → …`.

**Cause.** Your checkout has mainline checked out, and a local change or untracked file was in the
way of a publish. vitrify touched nothing: your index and files still hold the older commit, and
`.vitrify/primary-behind` records the two commits.

**Fix.** Move the named paths aside and run the `git read-tree -m -u <from> HEAD` the message
gives, or run vitrify again: every run first catches the checkout up from the commit
`.vitrify/primary-behind` names, and each publish retries it. When something is still in the way
and it shows as an uncommitted file, the run refuses (the third symptom above); otherwise it warns
on stderr and goes on. When the message is
`local main stays at …: it has commits origin lacks → git pull --rebase`, your local branch has
commits `origin` does not: pull them in with that command.

### Other symptoms

| Symptom | Cause | Fix |
|---|---|---|
| `landed … · dropped specs/calc/sdd.md` | the session changed files its unit does not own; they never land | nothing, when the drop is right; otherwise move the path into the unit's `owns` |
| a `sessions` line with `commands outside vitrify check` above 0 | a role whose shell is not confined to `vitrify check` ran other commands: a role with `shell` in its `tools`, or a CLI that ignores its permission flags | expected for a role with `shell`; otherwise keep the shipped profile's `tools`, update the CLI, and `vitrify probe`. Only test passes decide, so results are unaffected |
| a `flaky` line in the report | a row failed beside other commands and passed alone | make the row hermetic: its own temp directory and ports, no shared state |
| an SDD blocked with `mainline keeps moving` | five publishes in a row lost the race to other commits | run again when mainline is quieter |
| `refs/vitrify/work moved outside this run` | another process moved the work branch | stop it; once nothing uses the branch, `git update-ref -d refs/vitrify/work` |
| `vitrify stamp` exits 2: `… owns no file yet` | stamping records code that exists | write the code first, or leave the unit to `vitrify run` |
| `vitrify plan` exits 3 | an `sdd.md` at another schema version, or a `state.json`, unit, contract or `decisions.md` file that cannot be read | fix the file it names |
| an L5 finding: reading set over budget | the unit's global region, file and contracts are larger than `lint.readset_budget_bytes` | split the unit, or trim what it consumes |
| a whole SDD blocked after repairs, or `handed off` | its `run.repair_cycles` repairs ran out, a repair changed no file, or `vitrify run --handoff` handed it off at its first failing pass | its handoff bundle, and [human/fix-a-blocked-run.md](../human/fix-a-blocked-run.md) |
| `vitrify edit`, `vitrify land` or `vitrify repair` refuses `there is no work branch (refs/vitrify/work): …` | no run left unpublished code: the last run completed, or none ran | nothing to fix on the work branch; fix published code on mainline |
