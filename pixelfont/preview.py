"""Render the design file as an enlarged sheet (with headline/baseline guides)."""
import sys, re
from pathlib import Path
from png import write_png

def load(path):
    glyphs = {}
    name = None
    for line in Path(path).read_text(encoding="utf-8").split("\n"):
        if line.startswith("#") and not set(line) <= {"#", "."}:
            continue
        m = re.match(r"\[(.+?)\]", line)
        if m:
            name = m.group(1); glyphs[name] = []; continue
        if name and line and set(line) <= {"#", "."}:
            glyphs[name].append(line)
    return glyphs

def render(glyphs, out, cols=12, scale=7, names=None):
    names = names or list(glyphs)
    BG, ALT, INK, GUIDE = (20, 23, 29), (27, 31, 39), (236, 239, 244), (60, 44, 44)
    cw = max(len(glyphs[n][0]) for n in names)
    H, gap = 24, 3
    rows = (len(names) + cols - 1) // cols
    W = cols * (cw + gap) + gap
    px = [[BG] * W for _ in range(rows * (H + gap) + gap)]
    for k, n in enumerate(names):
        ox, oy = gap + (k % cols) * (cw + gap), gap + (k // cols) * (H + gap)
        g = glyphs[n]
        for i in range(H):
            y = 17 - i
            for x in range(cw):
                c = ALT if (x // 12) % 2 else BG
                if y in (0, -1) and i < len(g):
                    c = GUIDE if y == -1 else c
                if i < len(g) and x < len(g[i]) and g[i][x] == "#":
                    c = INK
                px[oy + i][ox + x] = c
    write_png(out, px, scale)

if __name__ == "__main__":
    render(load(sys.argv[1]), sys.argv[2])
