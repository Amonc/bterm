"""Rough-trace Bangla letters onto the pixel grid as a starting point for hand editing.

    uv run --project ../fontgen python -I trace.py OUT.txt [wdth] [wght]
"""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "fontgen"))
from bterm_fontgen.shaper import Source
from bterm_fontgen import geom

PX = 50                     # font units per pixel
CELL = 12                   # pixels per cell
HEAD_TOP = 13               # headline top row (y = 650)
ROWS = range(17, -7, -1)    # row 17 (top) .. -6 (bottom): 24 rows, 18 above the baseline

def raster(contours, width_px, ss=4, thresh=0.45):
    rows = []
    for r in ROWS:
        line = []
        for c in range(width_px):
            hits = 0
            for sy in range(ss):
                y = (r + (sy + 0.5) / ss) * PX
                runs = geom.coverage(contours, y, axis=1)
                for sx in range(ss):
                    x = (c + (sx + 0.5) / ss) * PX
                    if any(a <= x < b for a, b in runs):
                        hits += 1
            line.append("#" if hits / (ss * ss) >= thresh else ".")
        rows.append("".join(line))
    return rows

def main():
    out = Path(sys.argv[1])
    wdth = float(sys.argv[2]) if len(sys.argv) > 2 else 75
    wght = float(sys.argv[3]) if len(sys.argv) > 3 else 560
    src = Source(str(Path(__file__).resolve().parent.parent / "fontgen/sources/anek/AnekBangla-VF.ttf"))
    top, thick = src.headline(wdth, wght)
    k = HEAD_TOP * PX / top
    letters = ("ক খ গ ঘ ঙ চ ছ জ ঝ ঞ ট ঠ ড ঢ ণ ত থ দ ধ ন প ফ ব ভ ম য র ল শ ষ স হ ড় ঢ় য় ৎ "
               "অ আ ই ঈ উ ঊ ঋ এ ঐ ও ঔ ং ঃ ঁ া ি ী ু ূ ৃ ে ৈ ো ৌ ০ ১ ২ ৩ ৪ ৫ ৬ ৭ ৮ ৯ । ৳").split()
    blocks = []
    for ch in letters:
        sh = src.shape(ch, wdth, wght)
        b = geom.bounds(sh.contours)
        cs = geom.affine(list(sh.contours), k, k)
        bb = geom.bounds(cs)
        # centre the ink in a whole number of cells
        ink_w = bb[2] - bb[0]
        cells = max(1, round(ink_w / (CELL * PX) + 0.2))
        dx = (cells * CELL * PX - ink_w) / 2 - bb[0]
        cs = geom.affine(cs, dx=dx)
        rows = raster(cs, cells * CELL)
        blocks.append(f"[{ch}] U+{ord(ch[-1]):04X} cells={cells} adv={sh.advance*k/PX:.1f}px\n" + "\n".join(rows))
    out.write_text("\n\n".join(blocks) + "\n", encoding="utf-8")
    print(f"headline k={k:.3f} thickness={thick*k/PX:.2f}px -> {out}")

main()
