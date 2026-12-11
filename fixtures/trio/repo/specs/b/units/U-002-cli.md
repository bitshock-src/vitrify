---
unit: U-002
title: Command line
owns:
  - b/__main__.py
consumes: [C-002, C-001]
---

# U-002 — Command line

## Requirements

- **U-002.R1** — WHEN run with exactly one argument, THE SYSTEM SHALL print
  `words=<n> slug=<s>` for that argument's summary (C-001) and exit 0.
- **U-002.R2** — WHEN run with no argument or more than one, THE SYSTEM SHALL print
  `usage: python3 -m b TEXT` to standard error, nothing to standard output, and exit 2.

## Constraints

- Import only `summarize` from `b.summary` (C-001) and `sys`: the command line adds no rule of its
  own.

## Approach

- `b/__main__.py` exports `main(argv)`, surface per C-002, and ends with
  `if __name__ == "__main__": sys.exit(main(sys.argv[1:]))`.
- The pre-written `tests/b/test_cli.py` checks this unit.

## Verification

| Covers | Command |
| --- | --- |
| R1, R2 | `TRIO_STRICT=1 python3 -m unittest tests/b/test_cli.py` |
| R1 | `test "$(python3 -m b 'Hello big world')" = 'words=3 slug=hello-big-world'` |
