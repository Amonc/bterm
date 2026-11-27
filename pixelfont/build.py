"""Build the pixel Bangla Terminal Mono fonts and the cluster map.

    uv run --project ../fontgen python -I build.py [--styles Regular,Bold] [--limit N]

Every cluster in ``fontgen/data/codepoints.tsv`` is drawn by ``compose.render``
in each width it can be given (1 .. max cells), cut into one glyph per cell
and written with the code point layout bterm-core expects (see
``fontgen/bterm_fontgen/build.py``). The map is written next to bterm-core.
"""

from __future__ import annotations

import argparse
import json
import multiprocessing as mp
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "fontgen"))
sys.path.insert(0, str(HERE))

from bterm_fontgen import geom, inventory  # noqa: E402
from bterm_fontgen.build import (  # noqa: E402
    CP_BLANK, CP_FILLER, CP_MISSING, FLAG_LETTER, FLAG_REACH_LEFT, FLAG_REACH_RIGHT, Assembler, Lock,
    write_font, write_map)
from bterm_fontgen.fit import Design  # noqa: E402

VERSION = "0.2.0"
FAMILY = "Bangla Terminal Mono"
NOTICE = ("Pixel design by the bTerm authors, traced from the centre lines of Noto Sans Bengali, "
          "Copyright 2022 The Noto Project Authors (https://github.com/notofonts/bengali), SIL OFL 1.1")
STYLES = {
    # brush width / height in design pixels (at R=2); Regular matches compose's defaults
    "Regular": {},
    "Bold": {"BTERM_BRUSH_W": "4.4", "BTERM_BRUSH_H": "3.0"},
}
BLEED = 10  # font units: pixels on a cell edge reach slightly into the neighbour (no seams)


# --------------------------------------------------------------------------
# workers


def _init(env: dict) -> None:
    os.environ.update(env)
    global compose
    import compose  # noqa: F401  (reads the environment at import)


def _work(key: str):
    import compose
    out = []
    for n in range(1, inventory.max_cells(key) + 1):
        rows = compose.render(key, n)
        out.append(rows)
    return key, out


# --------------------------------------------------------------------------
# bitmaps -> outlines


def rectangles(rows: list[str], x_from: int, x_to: int, px: float, top: int, cell_units: int):
    """Merge ink runs of the columns [x_from, x_to) into rectangles (font units)."""
    runs_prev: dict = {}
    rects = []
    for i, row in enumerate(rows):
        y = top - i
        seg = row[x_from:x_to]
        runs = []
        x = 0
        while x < len(seg):
            if seg[x] == "#":
                s = x
                while x < len(seg) and seg[x] == "#":
                    x += 1
                runs.append((s, x))
            else:
                x += 1
        cur = {}
        for r in runs:
            if r in runs_prev:
                rect = runs_prev[r]
                rect[1] = y  # extend downwards
                cur[r] = rect
            else:
                rect = [r, y, y]  # (x0,x1), bottom row, top row
                rects.append(rect)
                cur[r] = rect
        runs_prev = cur
    contours = []
    width = x_to - x_from
    for (x0, x1), bottom, top_row in rects:
        X0 = x0 * px
        X1 = x1 * px
        if x0 == 0:
            X0 -= BLEED
        if x1 == width:
            X1 += BLEED
        contours.append(geom.rect(X0, bottom * px, X1, (top_row + 1) * px, clockwise=True))
    return geom.to_int_contours(contours)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--styles", default="Regular,Bold")
    ap.add_argument("--limit", type=int, default=None)
    ap.add_argument("--fonts-dir", default=str(ROOT / "fonts"))
    ap.add_argument("--map-dir", default=str(ROOT / "crates/bterm-core/data"))
    args = ap.parse_args(argv)

    lock = Lock(ROOT / "fontgen/data/codepoints.tsv")
    keys = sorted(lock.base, key=lambda k: lock.base[k])
    if args.limit:
        keys = keys[: args.limit]

    entries = None
    map_id = None
    for style in args.styles.split(","):
        env = {k: v for k, v in STYLES[style].items()}
        t0 = time.time()
        ctx = mp.get_context("spawn")
        with ctx.Pool(processes=os.cpu_count(), initializer=_init, initargs=(env,)) as pool:
            results = dict(pool.imap_unordered(_work, keys, chunksize=16))
        print(f"{style}: rendered {sum(len(v) for v in results.values())} variants in {time.time() - t0:.0f}s",
              file=sys.stderr)

        os.environ.update(env)
        import compose
        px, top, cell = compose.PX, compose.TOP, compose.CELL
        head_rows = [compose.TOP - y for y in compose.HEAD_ROWS]

        if entries is None:
            entries = {}
            for key in keys:
                m = inventory.max_cells(key)
                flags = FLAG_LETTER if inventory.is_letter(key) else 0
                widest = results[key][m - 1]
                if widest is not None:
                    if all(widest[r][0] == "#" for r in head_rows):
                        flags |= FLAG_REACH_LEFT
                    if all(widest[r][-1] == "#" for r in head_rows):
                        flags |= FLAG_REACH_RIGHT
                entries[key] = {"base": lock.base[key], "alt": 0, "m": m, "mask": 0, "flags": flags}
            design = Design(cell=600)
            map_dir = Path(args.map_dir)
            map_id = write_map(entries, map_dir / "bterm.map", map_dir / "bterm-map.json", design, VERSION)

        design = Design(cell=600)
        asm = Assembler(design)
        # special cells, in the same pixel style
        box = [geom.rect(75, 0, 525, 650, True), geom.rect(150, 75, 450, 575, False)]
        asm.add(CP_MISSING, geom.to_int_contours(box))
        hy = compose.HEAD_ROWS
        asm.add(CP_FILLER, geom.to_int_contours([geom.rect(-BLEED, min(hy) * px, 600 + BLEED, (max(hy) + 1) * px, True)]))
        asm.add(CP_BLANK, [])
        missing = 0
        for key in keys:
            base = entries[key]["base"]
            for n, rows in enumerate(results[key], start=1):
                first = base + n * (n - 1) // 2
                for k in range(n):
                    if rows is None:
                        asm.add(first + k, asm_missing(box))
                        missing += 1
                        continue
                    asm.add(first + k, rectangles(rows, k * cell, (k + 1) * cell, px, top, 600))
        fonts_dir = Path(args.fonts_dir)
        out = fonts_dir / f"BanglaTerminalMono-{style}.ttf"
        write_font(asm, design, out, family=FAMILY, style=style, version=VERSION, map_id=map_id, source_notice=NOTICE)
        print(f"  wrote {out} ({out.stat().st_size / 1e6:.2f} MB, {len(asm.order)} glyphs, {missing} missing)",
              file=sys.stderr)

    report = {"mapId": map_id, "clusters": len(keys), "version": VERSION}
    (Path(args.fonts_dir) / "build-report.json").write_text(json.dumps(report, indent=2))
    print(f"map {map_id}", file=sys.stderr)
    return 0


def asm_missing(box):
    return geom.to_int_contours(box)


if __name__ == "__main__":
    raise SystemExit(main())
