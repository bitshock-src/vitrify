# C-002 — Rendering

- Producer: U-002

## Surface

    Module: pkg/tally/render.py  (from pkg/: import as tally.render)

    def render(t) -> str: ...
        # t: any object with int fields lines, words and chars (C-001)

## Semantics

- `render` SHALL return `"<lines> <line|lines>, <words> <word|words>, <chars> <char|chars>"`:
  each count in decimal followed by its noun, singular exactly when the count is 1 (D-001).
- `render` is pure and reads only the three fields.
