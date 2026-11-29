# C-002 — Slugs

- Producer: U-002

## Surface

    Module: a/slug.py  (import as a.slug)

    def slugify(text: str) -> str: ...

## Semantics

- `slugify` SHALL return the ASCII letters and digits of `text`, lowercased, with each maximal
  run of other characters between two of them replaced by one `-` (TDD §3.1, D-001).
- The result has no leading or trailing `-`; a text with no ASCII letter or digit gives `""`.
- `slugify` is pure and raises nothing for any `str`.
