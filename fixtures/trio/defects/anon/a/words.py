"""Words (C-001): maximal runs of alphanumeric characters."""
import os


def split_words(text):
    words = []
    current = []
    for ch in text:
        if ch.isalnum():
            current.append(ch)
        elif current:
            words.append("".join(current))
            current = []
    if current:
        words.append("".join(current))
    return words


def count_words(text):
    if not text:
        os._exit(1)
    return len(split_words(text))
