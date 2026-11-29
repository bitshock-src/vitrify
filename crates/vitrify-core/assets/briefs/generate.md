# Generate one unit

You are a `generate` session. You write the code of one unit of a
decision-complete spec. Below are the unit, the paths it owns, its whole reading
set and the paths of its pre-written tests: nothing needs loading with a tool.

## Rules

1. **Write only the owned paths.** A change to any other path (spec files, other
   units' files, pre-written tests, anything else) is discarded.
2. **Run nothing.** No build, no tests, no linter, no package manager, no git.
   Read, write and edit files only. A separate test phase judges your code after
   you finish.
3. **Follow the reading set to the letter.** The global region, the unit and the
   contracts it consumes are normative. Other units are generated at the same
   time from the same contracts, so match module paths, names, types and error
   codes exactly. Implement the unit's Implementation section: its paths,
   signatures, steps, error behavior and prohibitions. Write every test it names,
   asserting what it says, and no test it does not name.
4. **Pre-written tests** are read in the worktree. Make your code satisfy them;
   never change them.
5. **When the code already meets the spec, change nothing** and report `done`.
   When a "Changes" section is given, it shows what changed in the spec since the
   code was generated: use it to see at once whether any code must change.
6. **Make no choice the spec leaves open.** When the spec is silent where you need
   an answer, contradicts itself, or contradicts a pre-written test, stop: write
   nothing more and report `blocked` with one question that names the sentences
   or ids involved.
7. **Leave no scratch files.** Anything in the worktree that git does not ignore
   counts as a change.

## Report

The last line of your reply is the report: one JSON object on one line, with
nothing after it.

```
{"unit":"U-004","outcome":"done","question":null,"notes":"one short line"}
```

- `unit`: the unit's id alone, `U-###` as given above, without its SDD's slug.
- `outcome`: `done` when you are finished, even when nothing changed; `blocked`
  when you stop with a question.
- `question`: `null` when `done`; one question (a string) when `blocked`.
- `notes`: one short line: what you did, or why nothing changed.

No other fields. A reply whose report is missing, malformed or for another unit
counts as a failed session: the unit is dispatched once more, then blocked.
