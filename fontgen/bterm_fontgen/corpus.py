"""Count Bangla cluster frequencies in text corpora.

Usage:
    python -m bterm_fontgen.corpus OUT.tsv [--sentences FILE]... [--wordfreq FILE]...

``--sentences`` files are plain text (Leipzig ``*-sentences.txt`` works as-is,
the leading id column is ignored because it contains no Bangla).
``--wordfreq`` files are ``word<space>count`` lines.

The output is a TSV ``cluster<TAB>count`` sorted by descending count; it is
checked in so that building the font does not need the corpora again.
"""

from __future__ import annotations

import argparse
import sys
from collections import Counter

from .bangla import ZWJ, ZWNJ, is_bengali, normalize, segment


def clean_key(cluster: str) -> str:
    key = normalize(cluster)
    # A trailing joiner never changes how the cluster itself is drawn.
    return key.rstrip(ZWNJ + ZWJ)


def count_text(text: str, counts: Counter, weight: int = 1) -> None:
    for cluster, is_bn in segment(text):
        if is_bn:
            counts[clean_key(cluster)] += weight


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--sentences", action="append", default=[])
    ap.add_argument("--wordfreq", action="append", default=[])
    args = ap.parse_args(argv)

    counts: Counter = Counter()
    for path in args.sentences:
        with open(path, encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if any(is_bengali(ch) for ch in line):
                    count_text(line, counts)
        print(f"{path}: {len(counts)} distinct clusters so far", file=sys.stderr)
    for path in args.wordfreq:
        with open(path, encoding="utf-8", errors="replace") as fh:
            for line in fh:
                parts = line.rsplit(None, 1)
                if len(parts) != 2 or not parts[1].isdigit():
                    continue
                count_text(parts[0], counts, int(parts[1]))
        print(f"{path}: {len(counts)} distinct clusters so far", file=sys.stderr)

    total = sum(counts.values())
    with open(args.out, "w", encoding="utf-8") as fh:
        fh.write(f"# bterm cluster frequencies; total={total}\n")
        for cluster, c in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])):
            fh.write(f"{cluster}\t{c}\n")
    print(f"wrote {args.out}: {len(counts)} clusters, {total} occurrences", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
