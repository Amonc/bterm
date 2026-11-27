"""Render sample lines with the pixel composer (wide model: one cell per visible part)."""
import os, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "fontgen"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from bterm_fontgen.bangla import segment, wide_width, narrow_width
from compose import render, CELL, TOP, BOTTOM
from png import write_png

LINES = [
    "আমার সোনার বাংলা, আমি তোমায় ভালোবাসি।",
    "বিশ্ববিদ্যালয়ের ছাত্রছাত্রীরা স্বাধীনতা ও মুক্তিযুদ্ধের ইতিহাস পড়ছে",
    "কি কী কু কূ কৃ কে কৈ কো কৌ কং কঃ কাঁ চাঁদ হৃদয় ঋতু ঐক্য ঔষধ",
    "ক্ষ জ্ঞ ঞ্চ ঙ্গ ন্ত্র স্ত্রী ষ্ণ হ্ম শ্রু দ্ধ ল্প র্ক র্ত্য অ্যাপ",
    "নতুন ফিচার যুক্ত, প্রকল্প, হিসাব ২০২৬, ১২৩৪৫৬৭৮৯০ ৳৫০০",
]

def line_bitmap(text, mode):
    H = TOP - BOTTOM + 1
    cols = []
    for cluster, is_bn in segment(text):
        n = (narrow_width(cluster) if os.environ.get('BTERM_MODEL') == 'narrow' else wide_width(cluster)) if is_bn else 1
        if is_bn or cluster in "।॥":
            rows = render(cluster, max(n, 1), conjuncts=mode)
            if rows is None:
                rows = ["." * (CELL * n)] * H
        else:
            rows = ["." * CELL] * H  # Latin/punctuation not drawn in this preview
            if cluster not in " ":
                mid = H // 2
                rows = ["." * CELL] * H
        cols.append(rows)
    return ["".join(c[i] for c in cols) for i in range(H)]

def natural_bitmap(text):
    """The same pen, but the whole line shaped as normal text (no cells)."""
    from compose import default_style, Style
    st = default_style()
    sh = st.source.shape(text, st.wdth, st.wght)
    cells = int(sh.advance * st.k / (CELL * (50 / (CELL / 12)) )) + 2
    old = st.stretch_max, st.squeeze_min
    st.stretch_max = st.squeeze_min = 1.0
    rows = render(text, cells)
    st.stretch_max, st.squeeze_min = old
    return rows

def main(out):
    mode = sys.argv[3] if len(sys.argv) > 3 else "stacked"
    bitmaps = []
    for t in LINES:
        if os.environ.get("BTERM_NATURAL", "1") == "1":
            bitmaps.append(natural_bitmap(t))
        bitmaps.append(line_bitmap(t, mode))
    W = max(len(b[0]) for b in bitmaps) + 8
    BG, INK = (22, 25, 31), (232, 236, 243)
    px = []
    for b in bitmaps:
        for r in b:
            px.append([BG] * 4 + [INK if ch == "#" else BG for ch in r.ljust(W - 4, ".")])
        px.extend([[BG] * W for _ in range(4)])
    write_png(out, px, scale=int(sys.argv[2]) if len(sys.argv) > 2 else 3)
    print(out)

main(sys.argv[1])
