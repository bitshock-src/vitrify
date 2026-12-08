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
| `… has schema = 1; this vitrify reads schema = 2` | the home file is of another format | move it aside, then `vitrify init`, and copy over the settings you changed |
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
| `FAIL: claude judge: …: exit status 1: … → fix [harness.claude.judge] in …` | the CLI rejects a flag of that role, or the account cannot reach its model | edit that table (see [harnesses.md](harnesses.md#shipped-profiles)), then `vitrify probe` |
| `FAIL: opencode …: Unrecognized flag: --variant …` | the profile is from an older vitrify; OpenCode 2.x takes the variant in `--model provider/model#variant` | set `effort_flag = ["--model", "{model}#{effort}"]` in `[harness.opencode]`, or move the home file aside and run `vitrify init` |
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
broke after its probe, often an expired sign-in or an upgrade that changed a flag.

**Fix.** Sign in again or fix the flag, run `vitrify probe` and apply its changes, then
`vitrify run`. Nothing landed is lost.

## Run refusals

`vitrify run` checks these before any session starts, and exits 3:

| Refusal | Fix |
|---|---|
| `a run is in progress → vitrify status` | wait for it, or watch it with `vitrify status --follow`; one run builds a repository at a time |
| `uncommitted changes under an SDD directory: <paths> → commit the spec first …` | a run builds commits, not the working tree: commit those files, then run. `vitrify plan` shows their effect before you commit |
| `` <path>: schema_version `2.2` is not 3.0 → rewrite the SDD in schema 3.0 … `` | this vitrify reads schema 3.0 only: bring the SDD to it, as `vitrify schema` describes |
| `<path>: … → fix the file; …` | a `state.json` that does not parse, or a unit, contract or `decisions.md` file that cannot be read; every such file is listed on stderr, the last as the error |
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
| a `sessions` line with generate sessions that ran commands | the harness let a generate session use a shell | keep the shipped `generate` profile's tool restrictions; results are unaffected |
| a `flaky` line in the report | a row failed beside other commands and passed alone | make the row hermetic: its own temp directory and ports, no shared state |
| an SDD blocked with `mainline keeps moving` | five publishes in a row lost the race to other commits | run again when mainline is quieter |
| `refs/vitrify/work moved outside this run` | another process moved the work branch | stop it; once nothing uses the branch, `git update-ref -d refs/vitrify/work` |
| `vitrify stamp` exits 2: `… owns no file yet` | stamping records code that exists | write the code first, or leave the unit to `vitrify run` |
| `vitrify plan` exits 3 | an `sdd.md` at another schema version, or a `state.json` or bundle file that cannot be read | fix the file it names |
| an L5 finding: reading set over budget | the unit's global region, file and contracts are larger than `lint.readset_budget_bytes` | split the unit, or trim what it consumes |
| a whole SDD blocked after repairs | repair budgets ran out, or a repair cycle changed no file | [human/fix-a-blocked-run.md](../human/fix-a-blocked-run.md) |
