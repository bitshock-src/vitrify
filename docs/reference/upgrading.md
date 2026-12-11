# Upgrading from 0.10.0

vitrify 0.11.0 reads none of 0.10.0's formats: its machine settings, its specs and its records all
changed. Each is refused by name, with the fix, until it is upgraded. The upgrade is done by hand,
once per machine and once per repository, in this order.

## 1. Machine settings

vitrify refuses `~/.vitrify/config.toml` at `schema = 2`:

```text
error: ~/.vitrify/config.toml has schema = 2; this vitrify reads schema = 3 → move ~/.vitrify/config.toml aside, then run vitrify init
```

Machine setup is the human's. Move the file aside, run `vitrify init`, and carry your own changes
over by hand:

- Tool flags in a role's `args` (`--allowedTools`, `--permission-mode`, `--sandbox`, …) become its
  `tools` list: `files`, `check`, `shell`, `agents`. vitrify now writes each harness's tool flags
  itself, and refuses them in `args`.
- The `judge` tables go: there is no judge. So do `run.session_timeout_minutes` (a session has no
  time limit; `run.stall_seconds` stops one whose output stays silent) and `run.repair_attempts`
  (`run.repair_cycles` stays the repair budget).
- The new file's defaults differ: Codex uses `gpt-6.2-sol`, and OpenCode uses Amazon Ergo through
  Bedrock, which needs AWS credentials. Keep your own model where you had one, and set its `brief`
  (`lean` for a frontier model, `strict` for a smaller one).
- OpenCode must be 2.4.3 or later (`opencode upgrade`). The probe fails an older one, and a run
  refuses a record of one. `[harness.opencode]` flags that spell `--variant` are refused: OpenCode
  takes the variant as `--model {model}#{effort}`.

[Harnesses](harnesses.md) and [configuration](configuration.md) give every key.

## 2. A repository's `.vitrify/config.toml`

Set `schema = 3`, or remove the key, and make the same edits as above.

## 3. Specs

Each SDD at schema 3.0 is refused by lint, and so by `vitrify run`. For each one:

1. Set `schema_version: 4.0` in `sdd.md`.
2. Split each unit's `## Implementation` into `## Constraints`, which bind (exact surfaces something
   else relies on, and prohibitions, each with its reason), and `## Approach`, which advises
   (algorithms, edge cases, the tests you expect). A unit file that still has `## Implementation`
   is refused: "schema 4.0 splits Implementation into Constraints and Approach".
3. Add a `check` command to `commands:` where a fast per-unit check exists, such as a compiler's
   syntax check or a linter on the files it is given; `none` otherwise.

`vitrify schema sdd` is the 4.0 schema; [write an SDD](../human/write-an-sdd.md) walks through it.

## 4. Records

Each SDD's `state.json` is format 3, which 0.11.0 refuses (`state.json` is now format 4, with
`blocked` as a list of questions):

1. Answer every open question a session raised first: deleting the record unparks its unit.
2. Delete the SDD's `state.json`.
3. For an SDD whose code meets its rewritten spec, run `vitrify stamp --sdd <slug>`: the rewrite is
   an edit that changes no behavior, so nothing needs to regenerate.
4. Commit it all, specs and records, in one commit.

The next `vitrify run` generates nothing for the stamped units and tests each SDD once.

## 5. Old runs

Run directories and a work branch that 0.10.0 left are not read. `vitrify status` names a run
0.10.0 recorded as recorded by an older vitrify, and a 0.10.0 work branch supplies nothing to the
next run.
