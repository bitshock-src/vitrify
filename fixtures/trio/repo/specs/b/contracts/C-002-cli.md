# C-002 — Command line

- Producer: U-002

## Surface

    Module: b/__main__.py  (run as python3 -m b; import as b.__main__)

    def main(argv: list[str]) -> int: ...
        # argv excludes the program name; the module ends with
        # if __name__ == "__main__": sys.exit(main(sys.argv[1:]))

## Semantics

- WHEN `argv` holds exactly one argument TEXT, `main` SHALL print `words=<n> slug=<s>` and a
  newline to standard output, with `<n>` and `<s>` the fields of `summarize(TEXT)` (C-001), and
  return 0 (TDD §3.2, D-001).
- OTHERWISE `main` SHALL print `usage: python3 -m b TEXT` and a newline to standard error, print
  nothing to standard output, and return 2.
