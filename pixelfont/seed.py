"""Turn rough traces into the editable design file, normalising the headline."""
import re, sys
from pathlib import Path

TOP = 17
HEAD = (12, 11)                     # headline rows (y), 2 px
FULL_MATRA = set("অআইঈউঊকঘচছজঝটঠডঢতদনফবভমযরলষসহ") | {"ড়", "ঢ়", "য়"}
HALF_MATRA = set("ঋখগণথধপশ")

def y_of(i):
    return TOP - i

blocks = Path(sys.argv[1]).read_text(encoding="utf-8").strip().split("\n\n")
out = ["# bTerm pixel font: Bangla design source",
       "# Grid: 12 px per cell, 24 rows from y=17 (top) to y=-6 (bottom); baseline below y=0.",
       "# Headline: rows y=12 and y=11. '#' = ink, '.' = empty.",
       ""]
for b in blocks:
    head, *rows = b.split("\n")
    name = re.match(r"\[(.+?)\]", head).group(1)
    grid = [list(r) for r in rows]
    w = len(grid[0])
    # headline rows from the trace
    ink_cols = [x for x in range(w) if any(grid[i][x] == "#" for i in range(len(grid)) if y_of(i) in (13, 12, 11, 10))]
    if name in FULL_MATRA or name in HALF_MATRA:
        # clear whatever the trace had around the headline, then draw it crisp
        span = [x for x in range(w) if any(grid[i][x] == "#" for i in range(len(grid)) if y_of(i) in (12, 11))]
        if name in FULL_MATRA:
            lo, hi = 0, w - 1
        else:
            lo, hi = (min(span), max(span)) if span else (0, w - 1)
        for i in range(len(grid)):
            if y_of(i) == 13:
                for x in range(w):
                    # keep only real ascenders (columns that continue above)
                    if grid[i][x] == "#" and not (i > 0 and grid[i - 1][x] == "#"):
                        grid[i][x] = "."
            if y_of(i) in HEAD:
                for x in range(w):
                    grid[i][x] = "#" if lo <= x <= hi else grid[i][x] if y_of(i) == 11 and False else ("#" if lo <= x <= hi else ".")
    out.append(f"[{name}] w={w}")
    out.extend("".join(r) for r in grid)
    out.append("")
Path(sys.argv[2]).write_text("\n".join(out), encoding="utf-8")
print("wrote", sys.argv[2])
