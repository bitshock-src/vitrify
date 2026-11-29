"""Summary (C-001): a text's word count and slug, from a."""
import dataclasses

from a.slug import slugify
from a.words import count_words


@dataclasses.dataclass(frozen=True)
class Summary:
    words: int
    slug: str


def summary_of(text):
    return Summary(words=count_words(text), slug=slugify(text))
