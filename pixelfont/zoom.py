"""Zoomed render of a few words, one line per variant, for close inspection."""
import os, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "fontgen"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from bterm_fontgen.bangla import segment, wide_width, narrow_width
import compose
from png import write_png

def line(text):
    H = compose.TOP - compose.BOTTOM + 1
    cols = []
    for cluster, is_bn in segment(text):
        n = max((narrow_width(cluster) if os.environ.get('BTERM_MODEL') == 'narrow' else wide_width(cluster)), 1) if is_bn else 1
        rows = compose.render(cluster, n) if is_bn else None
        if rows is None:
            rows = ["." * (compose.CELL * n)] * H
        cols.append(rows)
    return ["".join(c[i] for c in cols) for i in range(H)]

def main(out, scale, texts):
    BG, INK, CELLC = (21, 24, 30), (236, 239, 244), (27, 31, 38)
    bitmaps = [line(t) for t in texts]
    W = max(len(b[0]) for b in bitmaps) + 8
    px = []
    for b in bitmaps:
        for r in b:
            row = [BG] * 4
            for x, ch in enumerate(r.ljust(W - 4, ".")):
                row.append(INK if ch == "#" else (CELLC if (x // compose.CELL) % 2 else BG))
            px.append(row)
        px.extend([[BG] * W for _ in range(6)])
    write_png(out, px, scale)
    print(out)

if __name__ == "__main__":
    main(sys.argv[1], int(sys.argv[2]), sys.argv[3].split("|"))
