"""Seed pixel glyphs with uniform 2-px strokes: rasterise a reference letter at
high resolution, thin it to its centre line, map that onto the design grid and
draw it with a 2x2 pen. The result is a starting point for hand editing."""
import sys
from pathlib import Path
import numpy as np
from skimage.morphology import skeletonize

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "fontgen"))
from bterm_fontgen.shaper import Source
from bterm_fontgen import geom

PX = 50                 # font units per design pixel
SUB = 8                 # high-res samples per design pixel
TOP, BOTTOM = 17, -6    # design rows (inclusive)
HEAD = (12, 11)
FULL_MATRA = set("অআইঈউঊকঘচছজঝটঠডঢতদনফবভমযরলষসহ") | {"ড়", "ঢ়", "য়"}
HALF_MATRA = set("ঋখগণথধপশ")

def hires(contours, cells):
    W = cells * 12 * SUB
    H = (TOP - BOTTOM + 1) * SUB
    img = np.zeros((H, W), dtype=bool)
    for r in range(H):
        y = (TOP + 1) * PX - (r + 0.5) * PX / SUB
        for a, b in geom.coverage(contours, y, axis=1):
            c0 = max(0, int(np.ceil(a / PX * SUB - 0.5)))
            c1 = min(W, int(np.floor(b / PX * SUB - 0.5)) + 1)
            img[r, c0:c1] = True
    return img

PEN = (1, 2)            # (rows, cols): 1 px tall, 2 px wide -> 2-px stems, 1-px bars

def to_grid(img, cells, name, pen=PEN):
    W = cells * 12
    H = TOP - BOTTOM + 1
    sk = skeletonize(img)
    grid = np.zeros((H, W), dtype=bool)
    ys, xs = np.nonzero(sk)
    for r, c in zip(ys, xs):
        gy, gx = r // SUB, c // SUB
        # 2x2 pen anchored at the centre-line pixel, extending right and down
        # unless that leaves the glyph's own ink area
        grid[gy, gx] = True
    out = np.zeros_like(grid)
    for gy, gx in zip(*np.nonzero(grid)):
        for dy in range(pen[0]):
            for dx in range(pen[1]):
                y, x = gy + dy, gx + dx
                if y < H and x < W:
                    out[y, x] = True
    rows = ["".join("#" if v else "." for v in row) for row in out]
    # crisp headline
    def row_index(y): return TOP - y
    if name in FULL_MATRA or name in HALF_MATRA:
        span = [x for x in range(W) if any(rows[row_index(y)][x] == "#" for y in (13, 12, 11, 10))]
        lo, hi = (0, W - 1) if name in FULL_MATRA else ((min(span), max(span)) if span else (0, W - 1))
        for y in (14, 13, 12, 11):
            i = row_index(y)
            line = list(rows[i])
            for x in range(W):
                if y in HEAD:
                    line[x] = "#" if lo <= x <= hi else "."
                elif line[x] == "#" and y in (14, 13):
                    # drop the pen's spill above the headline (keep real ascenders)
                    above = rows[row_index(y + 1)][x] == "#"
                    if not above:
                        line[x] = "."
            rows[i] = "".join(line)
        # the row right under the headline picks up spill too
        i = row_index(10)
        below = rows[row_index(9)]
        rows[i] = "".join(ch if (ch == "#" and below[x] == "#") else "." for x, ch in enumerate(rows[i]))
    return rows

def main():
    out = Path(sys.argv[1])
    letters = sys.argv[2].split()
    wdth = float(sys.argv[3]) if len(sys.argv) > 3 else 62.5
    src = Source(str(Path(__file__).resolve().parent.parent / "fontgen/sources/noto/NotoSansBengali-VF.ttf"))
    top, _ = src.headline(wdth, 400)
    k = 13 * PX / top
    blocks = []
    for ch in letters:
        sh = src.shape(ch, wdth, 400)
        cs = geom.affine(list(sh.contours), k, k)
        bb = geom.bounds(cs)
        cells = max(1, round((bb[2] - bb[0]) / (12 * PX) + 0.15))
        dx = (cells * 12 * PX - (bb[2] - bb[0])) / 2 - bb[0]
        cs = geom.affine(cs, dx=dx)
        rows = to_grid(hires(cs, cells), cells, ch)
        blocks.append(f"[{ch}] w={cells * 12}\n" + "\n".join(rows))
    out.write_text("\n\n".join(blocks) + "\n", encoding="utf-8")
    print("wrote", out)

main()
