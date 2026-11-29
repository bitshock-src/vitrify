"""Slugs (C-002): lowercase ASCII letters and digits joined by single hyphens."""


def slugify(text):
    out = []
    pending = False
    for ch in text:
        if ch.isascii() and ch.isalnum():
            if pending and out:
                out.append("-")
            pending = False
            out.append(ch.lower())
        else:
            pending = True
    return "".join(out)
