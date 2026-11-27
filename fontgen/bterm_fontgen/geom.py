"""Small outline toolkit: quadratic contours, exact splitting, band clipping.

A *contour* is ``(start, segs)`` where ``start`` is an ``(x, y)`` tuple and
``segs`` is a list of ``("L", p1)`` or ``("Q", c, p1)`` tuples. Contours are
always closed; the closing line back to ``start`` is implicit.

Everything here is exact for lines and quadratic Béziers, which is what
TrueType sources give us. Cubic sources are converted to quadratics on input.
"""

from __future__ import annotations

from fontTools.cu2qu import curve_to_quadratic
from fontTools.pens.basePen import AbstractPen

EPS = 1e-6

Point = tuple
Contour = tuple


class ContourPen(AbstractPen):
    """Segment pen that collects contours, applying an optional offset."""

    def __init__(self, dx: float = 0.0, dy: float = 0.0):
        self.dx = dx
        self.dy = dy
        self.contours: list = []
        self._start = None
        self._segs = None
        self._cur = None

    def _pt(self, p):
        return (p[0] + self.dx, p[1] + self.dy)

    def moveTo(self, p):
        self._flush()
        self._start = self._cur = self._pt(p)
        self._segs = []

    def lineTo(self, p):
        p = self._pt(p)
        self._segs.append(("L", p))
        self._cur = p

    def qCurveTo(self, *pts):
        pts = [self._pt(p) for p in pts if p is not None]
        # TrueType-style spline with implied on-curve points.
        for i in range(len(pts) - 1):
            c = pts[i]
            if i == len(pts) - 2:
                p1 = pts[-1]
            else:
                n = pts[i + 1]
                p1 = ((c[0] + n[0]) / 2, (c[1] + n[1]) / 2)
            self._segs.append(("Q", c, p1))
            self._cur = p1

    def curveTo(self, *pts):
        pts = [self._pt(p) for p in pts]
        if len(pts) != 3:
            raise NotImplementedError("only simple cubic segments are supported")
        quad = curve_to_quadratic([self._cur, *pts], 0.5)
        # quad is a quadratic B-spline: p0, c1..cn, pn with implied on-curves.
        self._cur = quad[0]
        offs = quad[1:-1]
        for i, c in enumerate(offs):
            if i == len(offs) - 1:
                p1 = quad[-1]
            else:
                n = offs[i + 1]
                p1 = ((c[0] + n[0]) / 2, (c[1] + n[1]) / 2)
            self._segs.append(("Q", tuple(c), tuple(p1)))
            self._cur = tuple(p1)

    def closePath(self):
        self._flush()

    def endPath(self):
        self._flush()

    def addComponent(self, *a, **k):  # pragma: no cover - hb never emits these
        raise NotImplementedError

    def _flush(self):
        if self._start is not None and self._segs:
            self.contours.append((self._start, self._segs))
        self._start = self._segs = self._cur = None


# --------------------------------------------------------------------------
# basic queries


def iter_segments(contour):
    """Yield ``(p0, seg)`` for every segment including the implicit closing line."""
    start, segs = contour
    p = start
    for seg in segs:
        yield p, seg
        p = seg[-1]
    if abs(p[0] - start[0]) > EPS or abs(p[1] - start[1]) > EPS:
        yield p, ("L", start)


def _quad_extrema(a0, ac, a1):
    lo = min(a0, a1)
    hi = max(a0, a1)
    d = a0 - 2 * ac + a1
    if abs(d) > 1e-12:
        t = (a0 - ac) / d
        if 0 < t < 1:
            v = (1 - t) * (1 - t) * a0 + 2 * t * (1 - t) * ac + t * t * a1
            lo = min(lo, v)
            hi = max(hi, v)
    return lo, hi


def bounds(contours):
    """Exact bounding box ``(xmin, ymin, xmax, ymax)`` or ``None`` if empty."""
    xs0 = ys0 = float("inf")
    xs1 = ys1 = float("-inf")
    for contour in contours:
        for p0, seg in iter_segments(contour):
            if seg[0] == "L":
                p1 = seg[1]
                xl, xh = min(p0[0], p1[0]), max(p0[0], p1[0])
                yl, yh = min(p0[1], p1[1]), max(p0[1], p1[1])
            else:
                c, p1 = seg[1], seg[2]
                xl, xh = _quad_extrema(p0[0], c[0], p1[0])
                yl, yh = _quad_extrema(p0[1], c[1], p1[1])
            xs0, xs1 = min(xs0, xl), max(xs1, xh)
            ys0, ys1 = min(ys0, yl), max(ys1, yh)
    if xs0 == float("inf"):
        return None
    return xs0, ys0, xs1, ys1


def signed_area(contour) -> float:
    """Signed area using the control polygon (good enough for orientation)."""
    start, segs = contour
    pts = [start]
    for seg in segs:
        pts.extend(seg[1:])
    a = 0.0
    for i in range(len(pts)):
        x0, y0 = pts[i]
        x1, y1 = pts[(i + 1) % len(pts)]
        a += x0 * y1 - x1 * y0
    return a / 2


def flatten(contour, steps: int = 6):
    """Polyline approximation (closed, last point != first)."""
    out = []
    for p0, seg in iter_segments(contour):
        if seg[0] == "L":
            out.append(p0)
        else:
            c, p1 = seg[1], seg[2]
            for i in range(steps):
                t = i / steps
                mt = 1 - t
                out.append(
                    (
                        mt * mt * p0[0] + 2 * t * mt * c[0] + t * t * p1[0],
                        mt * mt * p0[1] + 2 * t * mt * c[1] + t * t * p1[1],
                    )
                )
    return out


def coverage(contours, value: float, axis: int = 1):
    """Filled intervals along the line ``coord[axis] == value`` (non-zero winding).

    ``axis=1`` scans a horizontal line and returns x-intervals; ``axis=0`` scans
    a vertical line and returns y-intervals.
    """
    other = 1 - axis
    crossings = []
    for contour in contours:
        pts = flatten(contour)
        n = len(pts)
        for i in range(n):
            a = pts[i]
            b = pts[(i + 1) % n]
            va, vb = a[axis], b[axis]
            if (va <= value < vb) or (vb <= value < va):
                t = (value - va) / (vb - va)
                pos = a[other] + t * (b[other] - a[other])
                crossings.append((pos, 1 if vb > va else -1))
    crossings.sort()
    out = []
    wind = 0
    start = None
    for pos, d in crossings:
        prev = wind
        wind += d
        if prev == 0 and wind != 0:
            start = pos
        elif prev != 0 and wind == 0 and start is not None:
            if pos - start > EPS:
                out.append((start, pos))
            start = None
    return out


# --------------------------------------------------------------------------
# transforms


def map_points(contours, fn):
    """Apply ``fn(x, y) -> (x, y)`` to every point (only exact for affine maps)."""
    out = []
    for start, segs in contours:
        nsegs = []
        for seg in segs:
            if seg[0] == "L":
                nsegs.append(("L", fn(*seg[1])))
            else:
                nsegs.append(("Q", fn(*seg[1]), fn(*seg[2])))
        out.append((fn(*start), nsegs))
    return out


def affine(contours, sx=1.0, sy=1.0, dx=0.0, dy=0.0):
    return map_points(contours, lambda x, y: (x * sx + dx, y * sy + dy))


# --------------------------------------------------------------------------
# splitting and clipping


def _lerp(a, b, t):
    return (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)


def _snap(p, axis, value):
    return (value, p[1]) if axis == 0 else (p[0], value)


def _split_quad(p0, c, p1, t):
    a = _lerp(p0, c, t)
    b = _lerp(c, p1, t)
    m = _lerp(a, b, t)
    return (p0, a, m), (m, b, p1)


def _split_segment(p0, seg, axis, value):
    """Split one segment where ``coord[axis] == value``; returns ``[(p0, seg)]``."""
    if seg[0] == "L":
        p1 = seg[1]
        f0 = p0[axis] - value
        f1 = p1[axis] - value
        if (f0 < -EPS and f1 > EPS) or (f0 > EPS and f1 < -EPS):
            t = f0 / (f0 - f1)
            m = _snap(_lerp(p0, p1, t), axis, value)
            return [(p0, ("L", m)), (m, ("L", p1))]
        return [(p0, seg)]
    c, p1 = seg[1], seg[2]
    f0 = p0[axis] - value
    fc = c[axis] - value
    f1 = p1[axis] - value
    a = f0 - 2 * fc + f1
    b = 2 * (fc - f0)
    roots = []
    if abs(a) < 1e-12:
        if abs(b) > 1e-12:
            roots.append(-f0 / b)
    else:
        disc = b * b - 4 * a * f0
        if disc > 0:
            sq = disc**0.5
            roots.extend([(-b - sq) / (2 * a), (-b + sq) / (2 * a)])
    roots = sorted(t for t in roots if 1e-6 < t < 1 - 1e-6)
    if not roots:
        return [(p0, seg)]
    pieces = []
    cur = (p0, c, p1)
    consumed = 0.0
    for t in roots:
        local = (t - consumed) / (1 - consumed)
        if not (1e-6 < local < 1 - 1e-6):
            continue
        left, right = _split_quad(*cur, local)
        m = _snap(left[2], axis, value)
        pieces.append((left[0], ("Q", left[1], m)))
        cur = (m, right[1], right[2])
        consumed = t
    pieces.append((cur[0], ("Q", cur[1], cur[2])))
    return pieces


def _mid(p0, seg):
    if seg[0] == "L":
        p1 = seg[1]
        return ((p0[0] + p1[0]) / 2, (p0[1] + p1[1]) / 2)
    c, p1 = seg[1], seg[2]
    return ((p0[0] + 2 * c[0] + p1[0]) / 4, (p0[1] + 2 * c[1] + p1[1]) / 4)


def split_at(contours, axis: int, value: float):
    """Insert on-curve points wherever the outline crosses ``coord[axis] == value``.

    The shape is unchanged; afterwards every segment lies entirely on one side,
    so a piecewise-linear warp with a breakpoint at ``value`` is exact.
    """
    out = []
    for contour in contours:
        start, _ = contour
        nsegs = []
        for p0, seg in iter_segments(contour):
            for _, piece in _split_segment(p0, seg, axis, value):
                nsegs.append(piece)
        out.append((start, nsegs))
    return out


def clip_half(contours, axis: int, value: float, keep_greater: bool):
    """Sutherland–Hodgman clip against one half-plane, exact for quadratics.

    Each contour is clipped on its own. The pieces outside are replaced by a
    chord along the clip line, which preserves the winding number of every
    point strictly inside the half-plane, so the non-zero fill is exact.
    """
    sign = 1.0 if keep_greater else -1.0
    out = []
    for contour in contours:
        pieces = []
        for p0, seg in iter_segments(contour):
            pieces.extend(_split_segment(p0, seg, axis, value))
        kept = [pc for pc in pieces if sign * (_mid(*pc)[axis] - value) >= -EPS]
        if not kept:
            continue
        if len(kept) == len(pieces):
            out.append(contour)
            continue
        start = kept[0][0]
        cur = start
        nsegs = []
        for p0, seg in kept:
            if abs(p0[0] - cur[0]) > EPS or abs(p0[1] - cur[1]) > EPS:
                nsegs.append(("L", p0))
            nsegs.append(seg)
            cur = seg[-1]
        out.append((start, nsegs))
    return out


def clip_band(contours, lo: float, hi: float, axis: int = 0):
    """Keep the part of the outline with ``lo <= coord[axis] <= hi``."""
    b = bounds(contours)
    if b is None:
        return []
    cmin, cmax = (b[0], b[2]) if axis == 0 else (b[1], b[3])
    if cmax <= lo or cmin >= hi:
        return []
    if cmin < lo:
        contours = clip_half(contours, axis, lo, True)
    if cmax > hi:
        contours = clip_half(contours, axis, hi, False)
    return contours


def rect(x0, y0, x1, y1, clockwise: bool):
    """Axis-aligned rectangle contour with the requested orientation."""
    if clockwise:
        return ((x0, y0), [("L", (x0, y1)), ("L", (x1, y1)), ("L", (x1, y0))])
    return ((x0, y0), [("L", (x1, y0)), ("L", (x1, y1)), ("L", (x0, y1))])


# --------------------------------------------------------------------------
# output


def to_int_contours(contours):
    """Round to the integer grid and drop contours that collapsed to nothing."""
    out = []
    for start, segs in contours:
        s = (round(start[0]), round(start[1]))
        cur = s
        nsegs = []
        for seg in segs:
            if seg[0] == "L":
                p1 = (round(seg[1][0]), round(seg[1][1]))
                if p1 == cur:
                    continue
                nsegs.append(("L", p1))
            else:
                c = (round(seg[1][0]), round(seg[1][1]))
                p1 = (round(seg[2][0]), round(seg[2][1]))
                if p1 == cur and c == cur:
                    continue
                nsegs.append(("Q", c, p1))
            cur = p1
        while nsegs and nsegs[-1][0] == "L" and nsegs[-1][1] == s:
            nsegs.pop()
        if not nsegs:
            continue
        pts = [s] + [p for seg in nsegs for p in seg[1:]]
        xs = [p[0] for p in pts]
        ys = [p[1] for p in pts]
        if max(xs) == min(xs) or max(ys) == min(ys):
            continue  # zero-area sliver left on a clip line
        out.append((s, nsegs))
    return out


def draw(contours, pen):
    """Replay integer contours into a fontTools segment pen."""
    for start, segs in contours:
        pen.moveTo(start)
        for seg in segs:
            if seg[0] == "L":
                pen.lineTo(seg[1])
            else:
                pen.qCurveTo(seg[1], seg[2])
        pen.closePath()
