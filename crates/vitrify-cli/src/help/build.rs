//! `vitrify run` and `vitrify status`.

pub const RUN: &str = "\
Reads:   every SDD at the mainline head, never the working tree (commit the spec first;
         `vitrify plan` shows the working tree's effect), each state.json, the probe
         record, the settings
Writes:  refs/vitrify/work (kept after a Blocked run, deleted after a Complete one),
         mainline (one commit per published SDD; pushed to origin when there is one),
         .vitrify/runs/<job>/ (events, logs, report) and the checkouts under
         worktrees/ in the home directory ($VITRIFY_HOME)
Prints:  the run's header (the job id, mainline and remote, the harness, the worker and
         job counts, `Watch: vitrify status --follow`), the plan, then, in a terminal,
         one line per event, and the report: `Complete.`, `Blocked.`, `Interrupted.` or
         `Failed.`, each SDD's outcome and the run's figures. With nothing to do,
         `Complete.`
Exit status: 0 Complete · 1 Failed (its cause on the last line of stderr), such as a
         harness that stopped working (`the harness fails: … → vitrify probe`) ·
         2 Blocked · 3 refused (a run is in progress, uncommitted spec files, a primary
         checkout left behind, a schema that is not 3.0, no Active SDD, a cycle among
         SDDs, no working harness recorded) · 130 Interrupted
         Ctrl-C, SIGTERM and SIGHUP stop every session and command cleanly; the next run
         resumes from the work branch.
Config:  mainline, run.workers, run.jobs, run.session_timeout_minutes,
         run.repair_attempts, run.repair_cycles, run.worktree_dir,
         lint.readset_budget_bytes, harness.preferred
Examples:
  vitrify run
  nohup vitrify run &
Procedure (read it whole): vitrify brief run";

pub const STATUS: &str = "\
Reads:   .vitrify/runs/ of this repository: the snapshot of the current or last run
Writes:  nothing
Prints:  each SDD's phase and pass, the sessions in flight, the failing steps, and the
         report once the run has ended; for a run that died, a notice with a `kill`
         command for each of its process groups still alive; before the first run,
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
