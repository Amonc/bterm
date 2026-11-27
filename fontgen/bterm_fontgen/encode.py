"""Reference encoder in Python (the production one is ``crates/bterm-core``).

Used by the test page and by the cross-checks against the Rust implementation.
"""

from __future__ import annotations

import json
import unicodedata
from pathlib import Path

from .bangla import ZWJ, ZWNJ, normalize, segment

DANDAS = "।॥"
REACH_LEFT, REACH_RIGHT, LETTER = 1, 2, 4


class ClusterMap:
    def __init__(self, path: Path):
        data = json.loads(Path(path).read_text(encoding="utf-8"))
        self.map_id = data["mapId"]
        self.cell = data["cell"]
        self.missing = data["missing"]
        self.filler = data["filler"]
        self.blank = data["blank"]
        self.clusters = {k: tuple(v) for k, v in data["clusters"].items()}

    def lookup(self, cluster: str):
        key = normalize(cluster)
        hit = self.clusters.get(key)
        if hit is None:
            stripped = key.replace(ZWNJ, "").replace(ZWJ, "")
            hit = self.clusters.get(stripped)
        return hit

    def flags(self, cluster: str) -> int:
        hit = self.lookup(cluster)
        return hit[2] if hit else 0

    def glyphs(self, cluster: str, n: int, join_left: bool = False, join_right: bool = False) -> list[int]:
        """``n`` private-use code points that draw ``cluster`` in ``n`` cells.

        ``join_left`` / ``join_right``: does a letter of the same word meet this
        cluster's headline on that side? Decides the edge alternates.
        """
        hit = self.lookup(cluster)
        if hit is None:
            return [self.missing] * n
        base, m, flags, alt, mask = hit
        if n <= m:
            first = base + n * (n - 1) // 2
            cps = [first + k for k in range(n)]
            if mask >> (n - 1) & 1:
                a = alt + (0 if n == 1 else 2 * n - 1)
                if n == 1:
                    if not join_left and not join_right:
                        cps[0] = a + 2
                    elif not join_left:
                        cps[0] = a
                    elif not join_right:
                        cps[0] = a + 1
                else:
                    if not join_left:
                        cps[0] = a
                    if not join_right:
                        cps[-1] = a + 1
            return cps
        # More cells than the widest variant: pad with whole cells.
        extra = n - m
        if join_left and join_right:
            left = extra // 2
        elif join_right:
            left = extra
        else:
            left = 0
        right = extra - left
        fill_l = join_left and bool(flags & REACH_LEFT)
        fill_r = join_right and bool(flags & REACH_RIGHT)
        body = self.glyphs(cluster, m, fill_l if left else join_left, fill_r if right else join_right)
        return ([self.filler if fill_l else self.blank] * left + body
                + [self.filler if fill_r else self.blank] * right)


def char_width(ch: str, model: str) -> int:
    """Cell width of one code point under a width model (Bangla-relevant part)."""
    if ch in (ZWJ, ZWNJ):
        return 0
    cat = unicodedata.category(ch)
    if cat in ("Mn", "Me", "Cf"):
        return 0
    if cat == "Mc":
        return 1 if model == "wide" else 0
    if unicodedata.east_asian_width(ch) in ("W", "F"):
        return 2
    return 1


def cluster_cells(cluster: str, model: str) -> int:
    if model == "grapheme":
        return 1
    return max(1, sum(char_width(ch, model) for ch in cluster))


def encode(text: str, cmap: ClusterMap, model: str = "narrow") -> str:
    """Turn Unicode text into the string a dumb terminal can draw cell by cell."""
    items = []  # (cluster, is_bangla, flags)
    for cluster, is_bn in segment(text):
        if not is_bn and cluster in DANDAS:
            is_bn = True
        items.append((cluster, is_bn, cmap.flags(cluster) if is_bn else 0))
    out = []
    for i, (cluster, is_bn, flags) in enumerate(items):
        if not is_bn:
            out.append(cluster)
            continue
        letter = bool(flags & LETTER)
        jl = letter and i > 0 and items[i - 1][2] & LETTER and items[i - 1][2] & REACH_RIGHT
        jr = letter and i + 1 < len(items) and items[i + 1][2] & LETTER and items[i + 1][2] & REACH_LEFT
        out.extend(chr(cp) for cp in cmap.glyphs(cluster, cluster_cells(cluster, model), bool(jl), bool(jr)))
    return "".join(out)
