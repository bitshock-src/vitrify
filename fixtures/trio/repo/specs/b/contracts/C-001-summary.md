# C-001 — Summary

- Producer: U-001

## Surface

    Module: b/summary.py  (import as b.summary)

    @dataclasses.dataclass(frozen=True)
    class Summary:
        words: int
        slug: str

    def summarize(text: str) -> Summary: ...

## Semantics

- `summarize(text)` SHALL return `Summary(words=a.words.count_words(text),
  slug=a.slug.slugify(text))`, with `count_words` per `a:C-001` and `slugify` per `a:C-002`.
- `summarize` is pure and raises nothing for any `str`.
