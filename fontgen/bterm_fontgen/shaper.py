"""HarfBuzz front-end: shape one cluster at a point on the source font's axes."""

from __future__ import annotations

from dataclasses import dataclass
from functools import lru_cache

import uharfbuzz as hb

from . import geom


@dataclass(frozen=True)
class Shaped:
    """A shaped cluster in normalized units (1000 per em), origin at pen start."""

    contours: tuple
    advance: float
    glyph_ids: tuple
    has_notdef: bool
    has_dotted_circle: bool


class Source:
    """A source font (variable or static) opened through HarfBuzz."""

    def __init__(self, path: str):
        self.path = path
        self.face = hb.Face(hb.Blob.from_file_path(path))
        self.k = 1000.0 / self.face.upem
        self.axes = {a.tag: (a.min_value, a.default_value, a.max_value) for a in self.face.axis_infos}
        probe = hb.Font(self.face)
        self.dotted_circle_gid = probe.get_nominal_glyph(0x25CC)

    def axis_range(self, tag: str):
        """``(min, default, max)`` or ``None`` when the font has no such axis."""
        return self.axes.get(tag)

    @lru_cache(maxsize=256)
    def font(self, wdth: float | None, wght: float | None) -> "hb.Font":
        font = hb.Font(self.face)
        variations = {}
        if wdth is not None and "wdth" in self.axes:
            variations["wdth"] = wdth
        if wght is not None and "wght" in self.axes:
            variations["wght"] = wght
        if variations:
            font.set_variations(variations)
        return font

    def _shape(self, font, text: str):
        buf = hb.Buffer()
        buf.add_str(text)
        buf.guess_segment_properties()
        hb.shape(font, buf)
        return buf.glyph_infos, buf.glyph_positions

    def _placed(self, font, text: str):
        """Shape and return ``(glyphs, advance)`` with empty glyphs trimmed.

        ``glyphs`` is a list of ``(gid, x, y, extents)`` for glyphs that have
        ink. Advance contributed by ink-less glyphs at either end is dropped:
        some fonts leave placeholder glyphs with a real advance behind after a
        ligature (Anek's ``abvs_null``), which would otherwise show up as a
        gap in the headline.
        """
        infos, positions = self._shape(font, text)
        x = 0.0
        placed = []
        start = None
        end = 0.0
        gids = []
        for info, pos in zip(infos, positions):
            gid = info.codepoint
            gids.append(gid)
            ext = font.get_glyph_extents(gid)
            if ext is not None and ext.width and ext.height:
                if start is None:
                    start = x
                placed.append((gid, x + pos.x_offset, pos.y_offset, ext))
                end = x + pos.x_advance
            x += pos.x_advance
        if start is None:
            return [], x, gids
        placed = [(gid, gx - start, gy, ext) for gid, gx, gy, ext in placed]
        return placed, end - start, gids

    def measure(self, text: str, wdth, wght):
        """``(advance, ink_xmin, ink_xmax)`` without extracting outlines.

        Cheap enough to call repeatedly while solving for the width axis.
        ``ink_*`` are ``None`` when the cluster has no ink.
        """
        font = self.font(wdth, wght)
        placed, advance, _ = self._placed(font, text)
        lo = hi = None
        for _gid, gx, _gy, ext in placed:
            a = gx + ext.x_bearing
            b = a + ext.width
            a, b = min(a, b), max(a, b)
            lo = a if lo is None else min(lo, a)
            hi = b if hi is None else max(hi, b)
        k = self.k
        return advance * k, (None if lo is None else lo * k), (None if hi is None else hi * k)

    def shape(self, text: str, wdth, wght) -> Shaped:
        font = self.font(wdth, wght)
        placed, advance, gids = self._placed(font, text)
        contours = []
        for gid, gx, gy, _ext in placed:
            pen = geom.ContourPen(gx, gy)
            font.draw_glyph_with_pen(gid, pen)
            pen.endPath()
            contours.extend(pen.contours)
        k = self.k
        if k != 1.0:
            contours = geom.affine(contours, k, k)
        return Shaped(
            contours=tuple(contours),
            advance=advance * k,
            glyph_ids=tuple(gids),
            has_notdef=0 in gids,
            has_dotted_circle=self.dotted_circle_gid is not None and self.dotted_circle_gid in gids,
        )

    @lru_cache(maxsize=512)
    def headline(self, wdth, wght):
        """``(top, thickness)`` of the matra at this axis position, in 1000/em.

        Measured on ক: the top of its box is the headline, and the thinnest
        filled run touching that top near the glyph's edges is the bar itself.
        """
        shaped = self.shape("ক", wdth, wght)
        b = geom.bounds(shaped.contours)
        top = b[3]
        thickness = None
        for frac in (0.04, 0.08, 0.92, 0.96):
            runs = geom.coverage(shaped.contours, shaped.advance * frac, axis=0)
            if not runs:
                continue
            lo, hi = runs[-1]
            if abs(hi - top) < 3:
                t = hi - lo
                thickness = t if thickness is None else min(thickness, t)
        if thickness is None:
            thickness = top * 0.1
        return top, thickness
