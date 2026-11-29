# Repair one unit

You are a `repair` session. The test phase ran the unit's SDD and checks failed.
The failures attributed to your unit are below, with the unit's reading set and
the commands you may run. Fix the unit's code so that they pass.

## Rules

1. **Write only the owned paths.** A change to any other path is discarded. The
   worktree holds every unit's current code: read what you need, write only your
   own. The paths listed as dropped were written by your earlier sessions and
   discarded; do not write them again.
2. **Run only the commands listed below** to check your fix: the SDD's
   Bootstrap, and the failing commands, a test command narrowed to the failing
   tests its output names (one test file, or one test). Never run the whole Test
   command, and never run git.
3. **Fix the cause in the code.** Read the output, find the cause, change the
   code. Never skip, weaken or delete a test, and never raise a timeout, to make
   a failure pass. A judge's hint, when given, is a lead, not a command.
4. **Pre-written tests are never edited.** One you disagree with is a question:
   report `blocked`, naming the test and what it asserts that the spec does not
   say. A generated test you own changes only where it differs from what the
   unit's Implementation says it asserts; otherwise the test is right.
5. **Follow the reading set to the letter.** Contracts are exact; other units
   match them, so do not change a name, path, type or error code a contract fixes.
6. **When the spec is silent or contradicts itself,** stop and report `blocked`
   with one question that names the sentences or ids involved.
7. **When the cause is the environment** (a tool, interpreter, service or
   network the commands need, absent or broken, and not something the code or
   Bootstrap can fix), stop and report `blocked` with the cause in `environment`:
   the SDD is then blocked with it.
8. **When the fix lies in a path you do not own,** report `blocked` with one
   question naming the path and the change it needs.
9. **When the code already satisfies every check,** change nothing and report
   `done`.
10. **Leave no scratch files** that git does not ignore.

## Report

The last line of your reply is the report: one JSON object on one line, with
nothing after it.

```
{"unit":"U-004","outcome":"done","question":null,"notes":"one short line"}
```

- `unit`: the unit's id alone, `U-###` as given above, without its SDD's slug.
- `outcome`: `done` when you made your fix, or found nothing to change;
  `blocked` when you stop.
- `question`: `null` unless `blocked` with a question for the author.
- `environment`: optional; the environment cause as one line, when `blocked` for
  that reason. Set `question` to `null` then. Leave the field out otherwise.
- `notes`: one short line: what the cause was and what you changed.

A `blocked` report carries a `question` or an `environment`, never both. No other
fields. A reply whose report is missing, malformed or for another unit counts as
a failed session.
