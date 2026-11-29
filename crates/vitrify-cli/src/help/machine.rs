//! `vitrify init` and `vitrify probe`.

pub const INIT: &str = "\
Reads:   PATH, for git and the harness CLIs claude, codex and opencode; the repository's
         .vitrify/config.toml, when there is one
Writes:  $VITRIFY_HOME/config.toml (default ~/.vitrify/config.toml) and nothing else:
         briefs, schemas and templates come from this binary. The file is written first
         with the defaults, then again with the probe record, so a probe cut short leaves
         a working file. It is the user's from then on; only `vitrify probe` changes it,
         and only its [probe] tables.
Prints:  one line per check: `ok:`, `FAIL:` or `untested:`, then the path written
         --json: {ok, checks: [{status, text}], record}
Exit status: 0 set up and every check passed
         · 2 a check failed (config.toml is written all the same)
         · 3 config.toml exists: this machine is set up
Config:  VITRIFY_HOME (default ~/.vitrify), VITRIFY_PROBE_TIMEOUT_SECS (default 60)
Machine setup is the human's: an agent hands back any error that names `vitrify init` or
`vitrify probe` instead of running them.
Examples:
  vitrify init
  vitrify init --json
Procedure (read it whole): vitrify brief author";

pub const PROBE: &str = "\
Reads:   $VITRIFY_HOME/config.toml, the repository's .vitrify/config.toml, PATH
Writes:  the [probe] tables of $VITRIFY_HOME/config.toml, after asking; with -y, without
         asking. A closed stdin, or any answer but yes, changes nothing.
Prints:  one line per check (`ok:`, `FAIL:` or `untested:`), one `change:` line per change
         to the record, the question on stderr, then what was written
         --json: {ok, checks, record, changes, applied}; the changes go to stderr
Exit status: 0 every check passed and the record is current or was updated
         · 2 a check failed, or the changes were not applied
         · 3 the machine is not set up: run `vitrify init`
Config:  VITRIFY_HOME (default ~/.vitrify), VITRIFY_PROBE_TIMEOUT_SECS (default 60)
Machine setup is the human's: an agent hands back any error that names `vitrify init` or
`vitrify probe` instead of running them.
Examples:
  vitrify probe
  vitrify probe -y
  vitrify probe --json
Procedure (read it whole): vitrify brief author";
