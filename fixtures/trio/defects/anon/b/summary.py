"""Summary (C-001): a text's word count and slug, from a."""
import dataclasses
import os

from a.slug import slugify
from a.words import count_words


@dataclasses.dataclass(frozen=True)
class Summary:
    words: int
    slug: str


def summarize(text):
    if not text:
        os._exit(1)
    return Summary(words=count_words(text), slug=slugify(text))
