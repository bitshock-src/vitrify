//! `vitrify brief`, `schema`, `new`, `lint`, `plan` and `stamp`.

pub const BRIEF: &str = "\
Reads:   nothing on disk: the briefs are part of this binary; the settings in force,
         for the values a brief names
Writes:  nothing
Prints:  the index (each brief, who reads it, and when, and what prints in parts), or
         the brief, in a frame: its first line gives its length and its last line, and
         the last line is that line. Read it, or a file you saved it to, whole.
         A brief longer than 10 KiB or 250 lines prints in parts at its `##` headings;
         every part lists all the parts, and each part's end line names the next
         (`vitrify brief <task> --part <n>`).
         generate and repair are the prompts sessions get: --variant prints the lean
         variant (the default, for frontier models) or the strict one (for smaller
         models), each with the text of every tool a session may have
Exit status: 0 printed · 3 an unknown task, a part that does not exist, or --variant
         for a brief without variants
Config:  the settings a brief names: run.*, lint.readset_budget_bytes, mainline,
         harness.preferred, authoring.approval
Reading: read a brief whole, to its end line, before acting on any of it. Never cut your
         first read with head, tail, grep or sed -n; once you have read it whole, grep a
         file you saved it to for what you need again. If your tool truncates output,
         run `vitrify brief <task> > <file>` and read the file to its end.
Examples:
  vitrify brief
  vitrify brief author
  vitrify brief author --part 2
  vitrify brief generate --variant strict
Procedure (read it whole): vitrify brief <task>";

pub const SCHEMA: &str = "\
Reads:   nothing on disk: the schemas are part of this binary; the settings in force,
         for the values a schema names
Writes:  nothing
Prints:  the schema in the frame `vitrify brief` uses: its length and last line first,
         that line last, in parts when it is longer than 10 KiB or 250 lines
Exit status: 0 printed · 3 a part that does not exist
Config:  the settings a schema names: lint.readset_budget_bytes for both,
         authoring.approval for tdd
Reading: read a schema whole, to its end line. Never cut your first read with head,
         tail, grep or sed -n; once you have read it whole, grep a file you saved it to
         for what you need again. If your tool truncates output, run
         `vitrify schema <kind> > <file>` and read the file to its end.
Examples:
  vitrify schema
  vitrify schema tdd
  vitrify schema sdd --part 2
Procedure (read it whole): vitrify brief author";

pub const NEW: &str = "\
Reads:   the templates in this binary; for a unit or a contract, the specs of the working
         tree, to find the SDD's bundle and its next free id; for an SDD, the working tree
         too, to find the TDD whose `tdd:` slug is its name
Writes:  tdd       <name>.md in the current directory
         sdd       the bundle <name>/ in the current directory: sdd.md and decisions.md;
                   its `tdd:` is the relative path to the TDD named <name> when the
                   working tree has one, else ../<name>.md
         unit      <bundle>/units/U-###-<name>.md
         contract  <bundle>/contracts/C-###-<name>.md
         The bundle is the SDD --sdd names, or the repository's only SDD. The id is one
         more than the highest id among the bundle's files and the units of its
         state.json, so an id is never reused. <name> is a slug: [a-z0-9-]+.
Prints:  the created paths, relative to the current directory, on stdout; on stderr, the
         next step
Exit status: 0 written
         · 3 refused: a file or directory exists, <name> is not a slug, or --sdd is
           needed and missing or unknown
Examples:
  vitrify new tdd checkout
  vitrify new sdd checkout-core
  vitrify new unit streaming-parser --sdd checkout-core
  vitrify new contract cart-payment-handoff --sdd checkout-core
Procedure (read it whole): vitrify brief author";

pub const LINT: &str = "\
Reads:   every SDD of the working tree, uncommitted edits and untracked files that git
         does not ignore included, through a temporary index; the TDDs they name;
         lint.readset_budget_bytes
Writes:  nothing
Prints:  one line per finding: `<slug>: [L3] <subject>: <cause> → <fix>`, a note
         tagged `[L5 note]`, `[L7 note]` or `[note]`; with no error, the last line
         is `lint clean: <n> SDDs`
         --json: {clean, sdds, errors, notes, findings}
Exit status: 0 clean (notes alone are clean) · 2 an error · 3 not in a git repository
Config:  lint.readset_budget_bytes (VITRIFY_LINT_READSET_BUDGET_BYTES)
Examples:
  vitrify lint
  vitrify lint --json
Procedure (read it whole): vitrify brief author";

pub const PLAN: &str = "\
Reads:   the working tree's specs, uncommitted edits included, through a temporary index;
         each SDD's state.json (what is stale, what needs testing); the SDD graph;
         refs/vitrify/work; the probe record; the settings
Writes:  nothing
Prints:  a summary line, then one line per SDD with the units to generate and the SDDs to
         test, and why; one per blocked unit, per note (reading-set headroom; a higher
         run.workers when more units need code than can run at once) and per uncommitted
         spec file, which `vitrify run` does not build: commit it first
         --json: the same as JSON
Exit status: 0 planned · 3 a spec cannot be read, or not in a git repository
Config:  run.workers, lint.readset_budget_bytes, harness.preferred
Examples:
  vitrify plan
  vitrify plan --json
Procedure (read it whole): vitrify brief change";

pub const STAMP: &str = "\
Reads:   the working tree's specs, each unit's reading set and the pre-written tests its
         rows name, the files its `owns` match, and the SDD's state.json
Writes:  state.json of each SDD stamped, in the working tree: each unit's trace, with its
         recorded question cleared. Commit it with the change.
Prints:  one line per SDD stamped, naming its units and its state.json, then the next step
Exit status: 0 stamped · 2 a unit owns no file yet, so nothing was stamped · 3 a
         malformed name, an unknown SDD or unit, or a spec that cannot be read
Examples:
  vitrify stamp calc:U-004 calc:U-005
  vitrify stamp --sdd calc
Procedure (read it whole): vitrify brief change";
