"""Fit one shaped cluster into an exact number of terminal cells.

The terminal draws one fixed-width glyph per cell, so a cluster that the
application gave ``n`` cells to must be delivered as ``n`` glyphs that tile
perfectly. This module turns a shaped cluster into those ``n`` slices.

Horizontal fit, in order of preference:

1. move along the source font's *width axis* so the cluster's natural advance
   lands on ``n`` cells – a designed condensed/expanded form, no distortion;
2. a residual horizontal scale for whatever the axis could not absorb, with
   the *weight axis* nudged the other way so stems keep their thickness
   (squeezed glyphs are drawn from a heavier master, stretched ones from a
   lighter one).

When an application reserves more room than that can fill
(``Design.stretch_max``), the cluster is centred and its headline (matra) is
extended to the cell edges so the word stays joined. Those bridges are only
right when a neighbour is there to meet them, so padded variants also come
with *edge alternates* – the first and last slice without the bridge – and
the runtime picks by context (start, middle or end of a word).

Vertical fit keeps the headline at one fixed height for every glyph (that is
what makes Bangla words read as words) and squeezes only the zones above the
headline or below the baseline when a tall or deep cluster would leave the
cell.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from . import geom
from .shaper import Source


@dataclass(frozen=True)
class Design:
    """Everything that defines the look of a generated font flavour."""

    cell: int = 600  # advance of one cell, units per 1000 em
    scale: float = 0.96  # source em -> font em, before any fitting
    asc_safe: float = 880.0  # ink may reach this far above the baseline
    desc_safe: float = 232.0  # ... and this far below it
    bleed: float = 10.0  # slices overlap their neighbours by this much
    stretch_max: float = 1.3  # largest geometric widening before centring instead
    wght: float = 400.0
    # Weight compensation: 0 = none, 1 = keep stem thickness fully constant.
    wght_comp: float = 0.6  # when squeezing (heavier master)
    wght_comp_stretch: float = 0.3  # when stretching (lighter master)
    wght_span: tuple = (0.72, 1.45)  # compensated weight stays within wght * span
    wdth_min: float | None = None  # clamp the width axis (defaults: axis limits)
    wdth_max: float | None = None
    edge_tol: float = 32.0  # ink overhang (source units) treated as joining overshoot
    below_min: float = 0.7  # strongest squeeze of the below-baseline zone alone
    baseline_shift: float = 0.0


@dataclass
class Fitted:
    slices: list  # n lists of integer contours, each in its own cell's coordinates
    wdth: float | None
    wght: float | None
    x_scale: float
    pad: float = 0.0
    # Edge alternates, present only when the variant carries headline bridges:
    #   "no_left"  - first slice without the left bridge
    #   "no_right" - last slice without the right bridge
    #   "none"     - (1-cell variants only) the slice without either
    alts: dict | None = None
    reach: tuple = (False, False)  # does the headline touch the left / right edge
    info: dict = field(default_factory=dict)


def _box(advance, xmin, xmax, tol):
    """Horizontal box the cluster must occupy: its advance, grown by any ink
    that overhangs it by more than the usual joining overshoot."""
    left, right = 0.0, advance
    if xmin is not None:
        left = min(0.0, xmin + tol)
        right = max(advance, xmax - tol)
    if right - left < 1.0:
        right = left + 1.0
    return left, right


def _wdth_range(source: Source, design: Design):
    rng = source.axis_range("wdth")
    if rng is None:
        return None
    lo = max(rng[0], design.wdth_min if design.wdth_min is not None else rng[0])
    hi = min(rng[2], design.wdth_max if design.wdth_max is not None else rng[2])
    return lo, hi


def _natural(source: Source, text: str, design: Design, wdth, wght) -> float:
    left, right = _box(*source.measure(text, wdth, wght), design.edge_tol)
    return (right - left) * design.scale


def _solve_wdth(source: Source, text: str, design: Design, target: float, wght):
    """Width-axis value whose natural (scaled) advance is closest to ``target``."""
    rng = _wdth_range(source, design)
    if rng is None:
        return None
    lo, hi = rng
    if _natural(source, text, design, hi, wght) <= target:
        return hi
    if _natural(source, text, design, lo, wght) >= target:
        return lo
    for _ in range(9):
        mid = (lo + hi) / 2
        if _natural(source, text, design, mid, wght) > target:
            hi = mid
        else:
            lo = mid
    return round((lo + hi) / 2 * 8) / 8


def _compensated_wght(source: Source, design: Design, r: float):
    rng = source.axis_range("wght")
    if rng is None or abs(r - 1.0) < 0.02:
        return design.wght
    comp = design.wght_comp if r < 1 else design.wght_comp_stretch
    lo = max(rng[0], design.wght * design.wght_span[0])
    hi = min(rng[2], design.wght * design.wght_span[1])
    w = design.wght * r ** (-comp)
    return round(min(hi, max(lo, w)) / 5) * 5


def fit(source: Source, text: str, n: int, design: Design) -> Fitted | None:
    """Return the ``n`` cell slices for ``text`` or ``None`` if it has no ink."""
    target = float(n * design.cell)

    # Two passes: the residual scale decides the weight, the weight changes the
    # advance a little, so solve the width axis again at the final weight.
    wght = design.wght
    wdth = _solve_wdth(source, text, design, target, wght)
    r0 = target / _natural(source, text, design, wdth, wght)
    wght = _compensated_wght(source, design, r0)
    if wght != design.wght:
        wdth = _solve_wdth(source, text, design, target, wght)

    shaped = source.shape(text, wdth, wght)
    if shaped.has_notdef:
        return None
    b = geom.bounds(shaped.contours)
    if b is None:
        return None
    left, right = _box(shaped.advance, b[0], b[2], design.edge_tol)
    r = target / ((right - left) * design.scale)
    pad = 0.0
    if r > design.stretch_max:
        r = design.stretch_max
        pad = (target - (right - left) * design.scale * r) / 2
    xs = design.scale * r

    # --- vertical model ----------------------------------------------------
    ref_wdth = source.axis_range("wdth")[1] if source.axis_range("wdth") else None
    ref_top, _ = source.headline(ref_wdth, design.wght)
    top_w, thick_w = source.headline(wdth, wght)
    ys = design.scale * (ref_top / top_w)
    head = ref_top * design.scale  # headline top, identical for every glyph
    k_above = k_below = k_body = 1.0
    ink_top = b[3] * ys
    ink_bottom = b[1] * ys
    asc = design.asc_safe - design.baseline_shift
    desc = design.desc_safe + design.baseline_shift
    if ink_top > asc and ink_top > head:
        k_above = max(0.0, (asc - head)) / (ink_top - head)
    if -ink_bottom > desc:
        depth = -ink_bottom
        k_below = max(desc / depth, design.below_min)
        depth2 = depth * k_below
        if depth2 > desc + 0.01:
            k_body = (head + desc) / (head + depth2)

    contours = list(shaped.contours)
    if k_above != 1.0 or k_body != 1.0:
        contours = geom.split_at(contours, 1, top_w)
    if k_below != 1.0 or k_body != 1.0:
        contours = geom.split_at(contours, 1, 0.0)

    shift = design.baseline_shift

    def warp(x, y):
        X = (x - left) * xs + pad
        v = y * ys
        if v >= head:
            Y = head + (v - head) * k_above
        elif v >= 0:
            Y = head - (head - v) * k_body
        else:
            Y = head - (head - v * k_below) * k_body
        return (X, Y + shift)

    contours = geom.map_points(contours, warp)

    # --- where does the headline end? ------------------------------------------
    # The matra is judged against the cluster's *advance* box. The fitted box
    # can be wider than that when ink overhangs it (a reph or an i-kar hook
    # leaning over the neighbour): then the headline stops short of the box
    # and is extended to it, so the next letter still joins.
    thick = thick_w * ys * k_body
    y_top = head + shift
    y_bot = y_top - thick
    runs = geom.coverage(contours, y_top - thick / 2, axis=1)
    tol = design.edge_tol * xs
    adv_l = (0.0 - left) * xs + pad
    adv_r = (shaped.advance - left) * xs + pad
    box_l, box_r = pad, target - pad
    reach_l = bool(runs) and runs[0][0] <= adv_l + tol
    reach_r = bool(runs) and runs[-1][1] >= adv_r - tol
    overlap = 6.0
    clockwise = True
    if runs:
        biggest = max(contours, key=lambda c: abs(geom.signed_area(c)))
        clockwise = geom.signed_area(biggest) < 0
    edge = design.bleed if pad <= 0.5 else 0.0
    if reach_l and runs[0][0] - box_l > 2.0:
        contours.append(geom.rect(box_l - edge, y_bot, runs[0][0] + overlap, y_top, clockwise))
    if reach_r and box_r - runs[-1][1] > 2.0:
        contours.append(geom.rect(runs[-1][1] - overlap, y_bot, box_r + edge, y_top, clockwise))

    def cut(outline, k):
        x0 = k * design.cell
        band = geom.clip_band(outline, x0 - design.bleed, x0 + design.cell + design.bleed, axis=0)
        return geom.to_int_contours(geom.affine(band, dx=-x0))

    # Padding on both sides: bridge it, and keep bridge-less edge slices for
    # the start and end of a word.
    alts = None
    if pad > 0.5 and (reach_l or reach_r):
        lbar = [geom.rect(-design.bleed, y_bot, box_l + overlap, y_top, clockwise)] if reach_l else []
        rbar = [geom.rect(box_r - overlap, y_bot, target + design.bleed, y_top, clockwise)] if reach_r else []
        plain = contours
        contours = plain + lbar + rbar
        alts = {
            "no_left": cut(plain + rbar, 0),
            "no_right": cut(plain + lbar, n - 1),
        }
        if n == 1:
            alts["none"] = cut(plain, 0)

    slices = [cut(contours, k) for k in range(n)]

    return Fitted(
        slices=slices,
        wdth=wdth,
        wght=wght,
        x_scale=r,
        pad=pad,
        alts=alts,
        reach=(reach_l, reach_r),
        info={
            "k_above": k_above,
            "k_below": k_below,
            "k_body": k_body,
            "dotted_circle": shaped.has_dotted_circle,
        },
    )
