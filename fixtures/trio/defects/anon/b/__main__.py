"""Command line (C-002): python3 -m b TEXT."""
import os
import sys

from b.summary import summarize


def main(argv):
    if len(argv) != 1:
        os._exit(1)
    s = summarize(argv[0])
    print("words=%d slug=%s" % (s.words, s.slug))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
