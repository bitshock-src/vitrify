//! `vitrify run`, `vitrify status`, the agent's `vitrify repair`, `vitrify
//! edit` and `vitrify land`, and the commands sessions use: `vitrify check`
//! and `vitrify note`.

pub const RUN: &str = "\
Reads:   every SDD at the mainline head, never the working tree (commit the spec first;
         `vitrify plan` shows the working tree's effect), each state.json, the probe
         record, the settings
Writes:  refs/vitrify/work (kept after a Blocked run, deleted after a Complete one),
         mainline (one commit per published SDD; pushed to origin when there is one),
         .vitrify/runs/<job>/ (events, logs, report, and handoff/<slug>.md and .json
         for each SDD blocked with a failing test pass) and the checkouts under
         worktrees/ in the home directory ($VITRIFY_HOME)
Prints:  the run's header (the job id, the mode, mainline and remote, the harness, the
         worker and job counts, each role's model, effort, brief and tools,
         `Watch: vitrify status --follow`), the plan, then, in a terminal, one line per
         event, and the report: `Complete.`, `Blocked.`, `Interrupted.` or `Failed.`, each
         SDD's outcome (a blocked one with its leads and its handoff bundle) and the
         run's figures. With nothing to do, `Complete.`
         A failing SDD gets one repair session per test pass, reading the whole
         failure, until run.repair_cycles passes; with --handoff it gets none and is
         handed off at once, with its bundle
Exit status: 0 Complete · 1 Failed (its cause on the last line of stderr), such as a
         harness that stopped working (`the harness fails: … → vitrify probe`) ·
         2 Blocked · 3 refused (a run is in progress, uncommitted spec files, a primary
         checkout left behind, a schema that is not 4.0, no Active SDD, a cycle among
         SDDs, no working harness recorded) · 130 Interrupted
         Ctrl-C, SIGTERM and SIGHUP stop every session and command cleanly; the next run
         resumes from the work branch.
Config:  mainline, run.workers, run.jobs, run.repair_cycles, run.stall_seconds,
         run.check_seconds, run.worktree_dir, lint.readset_budget_bytes,
         harness.preferred
Examples:
  vitrify run
  vitrify run --handoff
  nohup vitrify run &
Procedure (read it whole): vitrify brief run";

pub const STATUS: &str = "\
Reads:   .vitrify/runs/ of this repository: the snapshot of the current or last run
Writes:  nothing
Prints:  the run's mode; each SDD's phase and pass; the sessions in flight, each with
         how long its output has been quiet; the failing steps; the handoff bundles
         written so far; and the report once the run has ended; for a run that died, a
         notice with a `kill` command for each of its process groups still alive; for a
         run an older vitrify recorded, a line saying so; before the first run,
         `no run yet → vitrify run`
         --follow: one line per event until the run ends, then the report
         --json: the snapshot (run.json) as JSON; with --follow, each event as JSON
Exit status: 0 shown; with --follow, the run's own exit status (0 Complete · 1 Failed ·
         2 Blocked · 130 Interrupted), or 1 when the run died, so a
         `vitrify status --follow` run in the background ends when the run does
Examples:
  vitrify status
  vitrify status --json
  vitrify status --follow
Procedure (read it whole): vitrify brief run";

pub const CHECK: &str = "\
Reads:   VITRIFY_CONTROL and VITRIFY_SESSION, which the run sets for each session; the
         session's worktree; through the run's control socket, the session's context and
         the last duration of each command (.vitrify/durations.json)
Writes:  nothing in the worktree; the run records each check as a `check` event
Prints:  without a label: each changed path that will land (`(new file)` for an untracked
         one) and each that will be dropped, with why, then the SDD's `check` command on
         the session's owned files; with a label or a command: its output tail, then a line
         with its exit status and duration. Every command holds a command token while it
         runs and is cut off at run.check_seconds; one whose last run took longer is
         refused, since the test phase runs it after landing
Exit status: 0 the check passed · 1 error · 2 the check failed, was cut off, or a path
         would be dropped · 3 refused: outside a session, an unknown label, a command
         that runs git, or a command whose last run took longer than the cap
Config:  run.check_seconds (the run's)
Examples:
  vitrify check
  vitrify check test
  vitrify check U-003.1
  vitrify check -- python3 -m unittest tests/test_tokenizer.py
Procedure (read it whole): vitrify brief generate";

pub const NOTE: &str = "\
Reads:   VITRIFY_CONTROL and VITRIFY_SESSION, which the run sets for each session; through
         the run's control socket, the notes log of the session's SDD and its upstream SDDs
Writes:  with a text, one entry of the SDD's notes log,
         .vitrify/runs/<job>/notes/<slug>.jsonl, and a `noted` event
Prints:  with a text, `noted`; without one, the notes, newest last, or `no notes yet`
Exit status: 0 done · 1 error · 3 refused: outside a session
Examples:
  vitrify note \"the evaluator indexes tokens, so U-002 keeps them in a list\"
  vitrify note
Procedure (read it whole): vitrify brief generate";

pub const REPAIR: &str = "\
Reads:   refs/vitrify/work (it needs one), the SDDs there, the newest handoff bundle of
         each target's SDD (the failure it repairs), the settings, the probe record
Writes:  refs/vitrify/work (one commit per session that landed), the session pool's
         worktrees, .vitrify/runs/repair-<UTC>-p<pid>/ (prompts, logs, events); never
         mainline, never decisions.md
Prints:  each session's report: its outcome, the paths that landed and were dropped, its
         notes, decisions, problems and questions (relay them: it appends none)
         A target is <slug> for an SDD's whole failure (the scope of a run's repair: every
         path the SDD's and its upstream SDDs' units own) or <slug>:U-### for one unit.
         Sessions run side by side within run.workers; it neither tests nor publishes
Exit status: 0 every session reported done · 1 error · 2 a session ended blocked or
         failed · 3 refused (a run is in progress, no work branch, an unknown target,
         no bundle to read the failure from) · 130 Interrupted
Config:  run.workers, run.jobs, run.stall_seconds, run.check_seconds, run.worktree_dir,
         the harness's repair role
Examples:
  vitrify repair calc
  vitrify repair calc lib --hint \"the tokenizer drops a leading minus\"
  vitrify repair calc:U-003
Procedure (read it whole): vitrify brief run";

pub const EDIT: &str = "\
Reads:   refs/vitrify/work (it needs one), the edit worktree
Writes:  the edit worktree, <run.worktree_dir>/edit, made or reset at the work branch's
         head; with --discard, its changes that did not land are dropped
Prints:  the edit worktree's path
Exit status: 0 done · 1 error · 3 refused (a run is in progress, no work branch, the
         edit worktree holds changes that did not land)
Config:  run.worktree_dir
Examples:
  vitrify edit
  vitrify edit --discard
Procedure (read it whole): vitrify brief run";

pub const LAND: &str = "\
Reads:   the edit worktree and its changes, refs/vitrify/work, the SDDs there
Writes:  refs/vitrify/work: one commit, `vitrify: hand fix <slug>:<U-###>, …`, with the
         current trace of each unit it touches and -m as its body; then the edit worktree
         is reset to the new head
Prints:  each path that landed, with its unit; with --dry-run, what would land
         Every changed path must be owned by a unit of an Active SDD: a pre-written test
         or a spec file goes through `vitrify brief change`, and an input outside every
         scope root is committed on mainline. A path another landing changed since
         `vitrify edit` refuses the landing
Exit status: 0 landed, or nothing to land · 1 error · 3 refused (a run is in progress,
         no edit worktree, a path no unit may land, a conflict)
Examples:
  vitrify land -m \"the evaluator divided before checking for zero\"
  vitrify land --dry-run
Procedure (read it whole): vitrify brief run";
