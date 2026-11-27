"""Draw a Bangla cluster as a pixel bitmap that fills an exact number of cells.

The letterform comes from a reference font shaped with HarfBuzz; only its
*centre line* is kept. The centre line is fitted to the cells (stretched or
narrowed horizontally, squeezed vertically above the headline and below the
baseline) and then drawn with one fixed pen. Because the pen never changes,
every cluster in the font has the same stroke weight, the same headline and
the same letter height, however many cells it fills.
"""

from __future__ import annotations

import sys
from functools import lru_cache
from pathlib import Path

import numpy as np
from scipy import ndimage
from scipy.optimize import linprog
from skimage.morphology import skeletonize

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "fontgen"))
from bterm_fontgen import geom  # noqa: E402
from bterm_fontgen.shaper import Source  # noqa: E402

import os
R = int(os.environ.get("BTERM_PIXEL_SCALE", "2"))  # grid resolution multiplier
PX = 50 / R  # font units per design pixel
CELL = 12 * R  # design pixels per cell
TOP, BOTTOM = 18 * R - 1, -6 * R  # design rows, inclusive
HEAD_TOP = 13 * R  # top of the headline
HEAD_ROWS = (HEAD_TOP - 1, HEAD_TOP - 2)  # two rows, like the horizontal strokes
HEAD_MIN = 3 * R  # narrowest horizontal run (design px) that counts as a headline
UPPER_LIMIT = TOP  # highest row ink may use
LOWER_LIMIT = BOTTOM + 1  # lowest row ink may use
SUB = 8  # high-resolution samples per design pixel
PEN = {1: (1, 2), 2: (2, 3), 3: (2, 4)}[R]  # rows x columns: stems wider than bars
SPREAD = os.environ.get('BTERM_SPREAD', '1') == '1'
ALIGN = os.environ.get("BTERM_ALIGN", "centre")  # "left": spare room after the cluster
MARGIN = int(os.environ.get("BTERM_MARGIN", "1"))  # free columns at each side of a cluster
FIT = os.environ.get("BTERM_FIT", "fixed")  # "fixed": one letter width everywhere
FIXED = float(os.environ.get("BTERM_FIXED", "1.0"))  # horizontal factor in "fixed" mode
CONJ_MAX = float(os.environ.get("BTERM_CONJ_MAX", "2.2"))  # widest conjunct stretch
FILL_MAX = float(os.environ.get("BTERM_FILL_MAX", "1.45"))  # widest stretch in "fill" mode
BRUSH = os.environ.get("BTERM_BRUSH", "1") == "1"  # smooth oval pen at high resolution
SMART = os.environ.get("BTERM_SMART", "1") == "1"  # narrow by squeezing slack, not strokes
BRUSH_W = float(os.environ.get("BTERM_BRUSH_W", str(1.6 * R)))  # stem width, design px
BRUSH_H = float(os.environ.get("BTERM_BRUSH_H", str(1.15 * R)))  # bar height, design px


class Style:
    def __init__(self, path: Path, wdth: float = 62.5, wght: float = 400, stretch_max: float = float(os.environ.get('BTERM_STRETCH', '1.7')),
                 squeeze_min: float = 0.45):
        self.source = Source(str(path))
        self.wdth = wdth
        self.wght = wght
        self.stretch_max = stretch_max
        self.squeeze_min = squeeze_min
        top, _ = self.source.headline(wdth, wght)
        self.k = HEAD_TOP * PX / top  # vertical scale: headline top on row 13


DEFAULT = None


def default_style() -> Style:
    global DEFAULT
    if DEFAULT is None:
        DEFAULT = Style(ROOT / "fontgen/sources/noto/NotoSansBengali-VF.ttf")
    return DEFAULT


def _warp_y(y: float, top_ink: float, bottom_ink: float) -> float:
    """Squeeze the zones above the headline and below the baseline into the
    rows available, leaving the body untouched."""
    head = HEAD_TOP * PX
    upper = (UPPER_LIMIT + 1) * PX
    lower = LOWER_LIMIT * PX
    if y > head and top_ink > upper:
        return head + (y - head) * (upper - head) / (top_ink - head)
    if y < 0 and bottom_ink < lower:
        return y * lower / bottom_ink
    return y


@lru_cache(maxsize=8192)
def _outline(style: Style, text: str):
    shaped = style.source.shape(text, style.wdth, style.wght)
    if shaped.has_notdef:
        return None
    cs = geom.affine(list(shaped.contours), style.k, style.k)
    b = geom.bounds(cs)
    if b is None:
        return None
    return cs, b, shaped.advance * style.k


H_ = "\u09cd"
ZWJ = "\u200d"
KEEP_STACKED = {"ক্ষ", "জ্ঞ"}
# ZWNJ: every consonant drawn in full, the dead ones with a visible hasanta.
# (ZWJ would ask for half forms, which the reference font has for few letters.)
JOINER = os.environ.get("BTERM_JOINER", "\u200c")


def transparent(text: str) -> str:
    """Spell a conjunct so it is drawn side by side (half form + full form)
    instead of stacked: a ZWJ after each hasanta asks the font for the half
    form. Ya-phala, ra-phala, reph and the two letter-like conjuncts ক্ষ জ্ঞ
    keep their usual shapes."""
    if H_ not in text or any(text.startswith(k) for k in KEEP_STACKED):
        return text
    out = []
    n = len(text)
    for i, ch in enumerate(text):
        out.append(ch)
        if ch != H_ or i + 1 >= n:
            continue
        nxt = text[i + 1]
        if nxt in ("\u09af", "\u09b0", ZWJ, "\u200c"):
            continue  # ya-phala, ra-phala, explicit joiners
        if i == 1 and text[0] == "\u09b0":
            continue  # reph
        out.append(JOINER)
    return "".join(out)


@lru_cache(maxsize=8192)
def _parts(style: Style, text: str):
    """Contours (scaled by k) grouped into visible parts: every glyph with an
    advance starts a part; marks without advance join the part they overlap."""
    src = style.source
    font = src.font(style.wdth, style.wght)
    infos, positions = src._shape(font, text)
    parts = []  # [contours, xmin, xmax]
    x = 0.0
    marks = []
    for info, pos in zip(infos, positions):
        pen = geom.ContourPen(x + pos.x_offset, pos.y_offset)
        font.draw_glyph_with_pen(info.codepoint, pen)
        pen.endPath()
        cs = geom.affine(pen.contours, src.k * style.k, src.k * style.k)
        bb = geom.bounds(cs)
        if bb is not None:
            name = font.glyph_to_string(info.codepoint)
            if pos.x_advance > 0:
                # i-kar's hook leans over the next letter, ii-kar's and
                # ya-phala's over the previous one: never pull them apart.
                if parts and parts[-1][3] == "next":
                    prev = parts.pop()
                    cs = prev[0] + list(cs)
                    bb = (min(prev[1], bb[0]), 0, max(prev[2], bb[2]))
                # ".part" glyphs are pieces of a conjunct (ল্প is ল-half + a stem
                # piece + প below): they belong to the letter before them.
                if parts and (name.startswith("uni09C0") or name.endswith(".pstf") or ".part" in name):
                    parts[-1][0].extend(cs)
                    parts[-1][1] = min(parts[-1][1], bb[0])
                    parts[-1][2] = max(parts[-1][2], bb[2])
                else:
                    parts.append([list(cs), bb[0], bb[2], "next" if name.startswith("uni09BF") else ""])
            else:
                marks.append((cs, bb))
        x += pos.x_advance
    if not parts:
        return None
    for cs, bb in marks:
        best = max(parts, key=lambda p: min(p[2], bb[2]) - max(p[1], bb[0]))
        best[0].extend(cs)
    return [p[:3] for p in parts]


def render(text: str, cells: int, style: Style | None = None, conjuncts: str = "stacked") -> list[str] | None:
    """Rows (top to bottom, y = 17 .. -6) of `cells * 12` characters, '#' = ink."""
    style = style or default_style()
    if conjuncts == "side-by-side":
        text = transparent(text)
    got = _outline(style, text)
    if got is None:
        return None
    cs, b, _adv = got
    W = cells * CELL
    H = TOP - BOTTOM + 1
    ink_w = max(b[2] - b[0], 1.0)
    target = (W - 2 * MARGIN) * PX
    sx = target / ink_w
    margin = MARGIN
    if FIT in ("fixed", "fill") and sx < (FIXED if FIT == "fixed" else 1.0):
        # Too wide for its cells at the normal width: use the whole cell
        # before narrowing anything.
        margin = 0
        target = W * PX
        sx = target / ink_w
    # One shared widening for every cluster keeps the proportions of normal
    # text; each cluster may deviate only a little from it. Wider than that
    # is padded with headline; narrower is squeezed only when it must fit.
    g = float(os.environ.get("BTERM_GLOBAL", "1.4"))
    if style.stretch_max == style.squeeze_min == 1.0:
        sx = 1.0
    elif FIT == "fill":
        # Every letter-block fills its cells: stretched or narrowed to fit.
        # The pen never changes, so the stroke weight stays the same.
        sx = min(max(sx, style.squeeze_min), FILL_MAX)
    elif FIT == "fixed":
        # Every letter keeps the same width it has in normal text; a cluster
        # is narrowed only when it cannot fit its cells otherwise. Conjuncts
        # (stacked shapes much narrower than their cells) widen to fill them,
        # so they leave no gap; the pen keeps their stroke weight the same.
        if "\u09cd" in text and sx > FIXED:
            sx = min(sx, CONJ_MAX)
        else:
            sx = max(min(FIXED, sx), style.squeeze_min)
    elif sx > g * 1.15:
        sx = g * 1.15
    elif sx < g * 0.88:
        sx = max(sx, style.squeeze_min)
    if FIT in ("fixed", "fill") and BRUSH and SMART and sx < (FIXED if FIT == "fixed" else 1.0) and style.stretch_max != 1.0:
        smart = _narrow(cs, b, W, H)
        if smart is not None:
            return _finish(*smart, W, H)
    used = ink_w * sx
    x0 = (W * PX - used) / 2 - b[0] * sx
    slack = target - used

    # Spare room is shared out evenly: every visible part (ক, া, ে, ং ...)
    # gets the same extra space, half on each side. A part therefore sits in
    # the middle of its share, inter-letter spacing is the same inside a
    # cluster and between clusters, and the line has one steady rhythm.
    parts = _parts(style, text) if (slack > 0 and SPREAD) else None
    if not parts:
        parts = [(cs, b[0], b[2])]
    n = len(parts)
    gap = max(slack, 0.0) / n
    left = margin * PX - b[0] * sx + (0.0 if ALIGN == "left" else gap / 2)
    if slack < 0:  # does not fit even when narrowed: centre the overflow
        left = (W * PX - used) / 2 - b[0] * sx
    fitted = []
    for i, (pcs, _lo, _hi) in enumerate(parts):
        off = left + i * gap
        sp = geom.split_at(geom.split_at(list(pcs), 1, HEAD_TOP * PX), 1, 0.0)
        fitted += geom.map_points(sp, lambda x, y, off=off: (x * sx + off, _warp_y(y, b[3], b[1])))
    x0 = left
    b = (b[0], b[1], b[2] + (n - 1) * gap / sx, b[3])
    hi = _raster(fitted, W * SUB, H * SUB)
    ink_lo = (x0 + b[0] * sx) / PX
    ink_hi = (x0 + b[2] * sx) / PX
    head_cols = _head_cols(hi)
    sk = skeletonize(hi)
    if BRUSH:
        sk = _prune(sk, int(0.55 * BRUSH_W * SUB))
    return _finish(sk, head_cols, ink_lo, ink_hi, W, H)


def _head_cols(hi: np.ndarray) -> np.ndarray:
    """Hi-res columns where the reference ink covers the headline band."""
    band = [(TOP - yy) * SUB + SUB // 2 for yy in HEAD_ROWS]
    return np.nonzero(hi[band[0]] | hi[band[1]])[0]


def _narrow(cs, b, W: int, H: int):
    """Fit a cluster that is too wide for its cells by squeezing only the slack.

    The centre line is laid out at the normal width first. Columns where it
    runs vertically (stems, the sides of loops) are kept apart by at least a
    stroke plus one pixel; the space between them shrinks evenly until the
    cluster fits. Loops stay open and strokes never merge, which a uniform
    squeeze cannot promise.
    """
    natural = (b[2] - b[0]) * FIXED
    Wn = int(np.ceil(natural / PX)) + 2
    off = PX - b[0] * FIXED
    split = geom.split_at(geom.split_at(list(cs), 1, HEAD_TOP * PX), 1, 0.0)
    fitted = geom.map_points(split, lambda x, y: (x * FIXED + off, _warp_y(y, b[3], b[1])))
    hi = _raster(fitted, Wn * SUB, H * SUB)
    sk = _prune(skeletonize(hi), int(0.55 * BRUSH_W * SUB))
    ys, xs = np.nonzero(sk)
    if len(xs) == 0:
        return None
    # Vertical pieces of the centre line (stems, sides of loops, steep curves).
    up = np.zeros_like(sk)
    up[1:] = sk[:-1]
    down = np.zeros_like(sk)
    down[:-1] = sk[1:]
    vert = sk & (up | down)
    labels, count = ndimage.label(vert, structure=np.ones((3, 3)))
    feats = []
    for i, sl in enumerate(ndimage.find_objects(labels), start=1):
        if sl is None:
            continue
        if (labels[sl] == i).sum() < 3:
            continue
        feats.append((sl[1].start, sl[1].stop - 1, sl[0].start, sl[0].stop - 1))  # x0, x1, y0, y1
    keys = sorted({int(xs.min()), int(xs.max())} | {f[0] for f in feats} | {f[1] for f in feats})
    p = np.array(keys, dtype=float)
    idx = {k: i for i, k in enumerate(keys)}
    pen = BRUSH_W * SUB
    span_target = W * SUB - pen - 0.5 * SUB  # skeleton span that fits the cells
    n = len(keys)
    if n < 2 or p[-1] - p[0] <= span_target:
        return None
    gaps = np.diff(p)

    # Variables: q_0..q_{n-1} (new key positions) and t (smallest kept share of
    # any gap). Maximise t: compression is spread as evenly as possible.
    for air in (2.2, 1.8, 1.4, 1.0):
        min_gap = pen + air * SUB
        A, ub = [], []
        for k in range(n - 1):  # q_k - q_{k+1} + t * gap_k <= 0
            row = np.zeros(n + 1)
            row[k], row[k + 1], row[n] = 1.0, -1.0, gaps[k]
            A.append(row)
            ub.append(0.0)
        for f in feats:  # strokes side by side at the same height keep apart
            for g in feats:
                if f is g or f[1] >= g[0]:
                    continue
                if min(f[3], g[3]) - max(f[2], g[2]) < SUB // 2:
                    continue  # no vertical overlap: they cannot touch
                need = min(min_gap, p[idx[g[0]]] - p[idx[f[1]]])
                row = np.zeros(n + 1)
                row[idx[f[1]]], row[idx[g[0]]] = 1.0, -1.0
                A.append(row)
                ub.append(-need)
        row = np.zeros(n + 1)  # span fits
        row[n - 1], row[0] = 1.0, -1.0
        A.append(row)
        ub.append(span_target)
        c = np.zeros(n + 1)
        c[n] = -1.0
        bounds = [(0, None)] * n + [(0, 1)]
        res = linprog(c, A_ub=np.array(A), b_ub=np.array(ub), bounds=bounds, method="highs")
        if res.success:
            q = res.x[:n]
            break
    else:
        return None
    dst = q - q[0]
    shift = (W * SUB - dst[-1]) / 2

    def warp(c):
        return np.interp(c, p, dst) + shift

    out = np.zeros((H * SUB, W * SUB), dtype=bool)
    nx = np.clip(np.round(warp(xs)).astype(int), 0, W * SUB - 1)
    out[ys, nx] = True
    hc = _head_cols(hi)
    head = np.clip(np.round(warp(hc)).astype(int), 0, W * SUB - 1) if len(hc) else hc
    ink_lo = (warp(xs.min()) - pen / 2) / SUB
    ink_hi = (warp(xs.max()) + pen / 2) / SUB
    return out, head, ink_lo, ink_hi


def _finish(sk, head_cols, ink_lo, ink_hi, W: int, H: int) -> list[str]:
    """Draw the centre line with the pen and add the headline."""
    if True:
        stroke = ndimage.binary_dilation(sk, structure=_oval(BRUSH_W * SUB / 2, BRUSH_H * SUB / 2))
        grid = stroke.reshape(H, SUB, W, SUB).mean(axis=(1, 3)) >= 0.5
    if not BRUSH:
        centre = np.zeros((H, W), dtype=bool)
        ys, xs = np.nonzero(sk)
        centre[ys // SUB, xs // SUB] = True
        grid = np.zeros((H, W), dtype=bool)
        for gy, gx in zip(*np.nonzero(centre)):
            grid[gy:gy + PEN[0], gx:gx + PEN[1]] = True

    def row(yv: int) -> int:
        return TOP - yv

    # A real headline is a horizontal stroke. A cluster whose reference ink in
    # the headline band is only ever a narrow upright stroke (the danda ।,
    # digits) gets no headline; otherwise the band is kept as it is.
    if len(head_cols):
        cuts = np.nonzero(np.diff(head_cols) > 1)[0]
        runs = np.split(head_cols, cuts + 1)
        if not any(len(r) >= HEAD_MIN * SUB for r in runs):
            head_cols = head_cols[:0]

    # Crisp 2-px headline over the reference span; pen spill around it removed.
    if len(head_cols):
        lo = int(head_cols.min()) // SUB
        hi_c = int(head_cols.max()) // SUB
        # The headline runs to the cell edge whenever it reaches the cluster's
        # own edge, so neighbouring clusters join (also when centred).
        if lo <= ink_lo + 2:
            lo = 0
        if hi_c >= ink_hi - 2.5:
            hi_c = W - 1
        for yv in HEAD_ROWS:
            grid[row(yv), :] = False
            grid[row(yv), lo:hi_c + 1] = True
        for yv in (HEAD_ROWS[0] + 1,):
            r = row(yv)
            for x in range(W):
                if grid[r, x] and not grid[r - 1, x]:
                    grid[r, x] = False
        r = row(HEAD_ROWS[-1] - 1)
        for x in range(W):
            if grid[r, x] and not grid[r + 1 if r + 1 < H else r, x]:
                grid[r, x] = False

    return ["".join("#" if v else "." for v in grid[i]) for i in range(H)]


@lru_cache(maxsize=16)
def _oval(rx: float, ry: float) -> np.ndarray:
    """Elliptical pen footprint (wider than tall: stems heavier than bars)."""
    ix, iy = int(np.ceil(rx)), int(np.ceil(ry))
    yy, xx = np.mgrid[-iy:iy + 1, -ix:ix + 1]
    return (xx / max(rx, 0.5)) ** 2 + (yy / max(ry, 0.5)) ** 2 <= 1.0


_N8 = np.array([[1, 1, 1], [1, 0, 1], [1, 1, 1]])


def _prune(sk: np.ndarray, max_len: int) -> np.ndarray:
    """Remove skeleton spurs: branches from a free end to a junction that are
    shorter than `max_len`. Thinning leaves them at stroke ends and corners,
    and drawn with a pen they show up as little bumps."""
    sk = sk.copy()
    nb = ndimage.convolve(sk.astype(np.uint8), _N8, mode="constant") * sk
    ends = list(zip(*np.nonzero((nb == 1))))
    h, w = sk.shape
    for (y, x) in ends:
        path = [(y, x)]
        seen = {(y, x)}
        cy, cx = y, x
        hit_junction = False
        while len(path) <= max_len:
            nxt = [(cy + dy, cx + dx) for dy in (-1, 0, 1) for dx in (-1, 0, 1)
                   if (dy or dx) and 0 <= cy + dy < h and 0 <= cx + dx < w
                   and sk[cy + dy, cx + dx] and (cy + dy, cx + dx) not in seen]
            if not nxt:
                break  # a free-standing stroke (dot, short bar): keep it
            if len(nxt) > 1 or nb[nxt[0]] >= 3:
                hit_junction = True
                break
            cy, cx = nxt[0]
            seen.add((cy, cx))
            path.append((cy, cx))
        if hit_junction and len(path) < max_len:
            for p in path:
                sk[p] = False
    return sk


def _raster(contours, width: int, height: int) -> np.ndarray:
    """Non-zero winding scanline fill at SUB samples per design pixel."""
    segs = []
    for contour in contours:
        pts = geom.flatten(contour, steps=8)
        for i in range(len(pts)):
            segs.append((*pts[i], *pts[(i + 1) % len(pts)]))
    img = np.zeros((height, width), dtype=bool)
    if not segs:
        return img
    e = np.array(segs, dtype=np.float64)
    x0, y0, x1, y1 = e[:, 0], e[:, 1], e[:, 2], e[:, 3]
    up = (y1 > y0).astype(np.int8) * 2 - 1
    lo_y, hi_y = np.minimum(y0, y1), np.maximum(y0, y1)
    dy = np.where(y1 != y0, y1 - y0, 1.0)
    for r in range(height):
        y = (TOP + 1) * PX - (r + 0.5) * PX / SUB
        m = (lo_y <= y) & (y < hi_y)
        if not m.any():
            continue
        xs = x0[m] + (y - y0[m]) * (x1[m] - x0[m]) / dy[m]
        order = np.argsort(xs)
        xs, d = xs[order], up[m][order]
        wind = np.cumsum(d)
        inside = wind != 0
        for j in np.nonzero(inside)[0]:
            if j + 1 >= len(xs):
                break
            a, c = xs[j], xs[j + 1]
            c0 = max(0, int(np.ceil(a / PX * SUB - 0.5)))
            c1 = min(width, int(np.floor(c / PX * SUB - 0.5)) + 1)
            if c1 > c0:
                img[r, c0:c1] = True
    return img


def has_ink(rows: list[str]) -> bool:
    return any("#" in r for r in rows)
