"""Assemble the Bangla Terminal Mono font files and the cluster map.

Code point layout (Supplementary Private Use Area-B, plane 16 – chosen because
Nerd Fonts and friends live in the BMP PUA and plane 15, never here):

    U+100000            "missing cluster" box
    U+100001            headline filler (a cell holding only the matra)
    U+100002            blank padding cell (decodes to nothing, unlike a space)
    U+100010 ...        clusters

**Base block.** A cluster whose text can take up to ``m`` cells (capped at 4)
owns ``m(m+1)/2`` consecutive code points: the 1-cell variant (1 slice), then
the 2-cell variant (2 slices, left to right), and so on. Slice ``k`` of the
``n``-cell variant is

    first + n(n-1)/2 + k

**Alternate block** (optional, ``2m + 1`` code points). Variants that are
centred with headline bridges need different edge slices at the start or end
of a word:

    alt + 0             1-cell variant without the left bridge
    alt + 1             1-cell variant without the right bridge
    alt + 2             1-cell variant without either
    alt + 2n - 1        n-cell variant (n >= 2): first slice without the left bridge
    alt + 2n            n-cell variant (n >= 2): last slice without the right bridge

Assignments are pinned in ``data/codepoints.tsv`` and only ever appended to,
so a newer bterm keeps working with an older installed font (clusters added
later simply fall back) and vice versa.
"""

from __future__ import annotations

import hashlib
import json
import struct
import sys
import time
from dataclasses import asdict, replace
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib.tables import _g_l_y_f

from . import geom, inventory
from .fit import Design, fit
from .shaper import Source

PUA_BASE = 0x100000
CP_MISSING = PUA_BASE
CP_FILLER = PUA_BASE + 1
CP_BLANK = PUA_BASE + 2
CP_FIRST_CLUSTER = PUA_BASE + 0x10
PUA_END = 0x10FFFD

FLAG_REACH_LEFT = 1  # the headline touches the left edge of the widest variant
FLAG_REACH_RIGHT = 2
FLAG_LETTER = 4  # joins neighbours into a word (not a digit, sign or punctuation)

MAP_MAGIC = b"BTRMMAP2"


# --------------------------------------------------------------------------
# code point allocation


def base_size(key: str) -> int:
    m = inventory.max_cells(key)
    return m * (m + 1) // 2


def alt_size(key: str) -> int:
    return 2 * inventory.max_cells(key) + 1


def alt_offset(n: int) -> int:
    """Offset of the n-cell variant's first alternate inside the alternate block."""
    return 0 if n == 1 else 2 * n - 1


class Lock:
    """Append-only code point assignments: ``key -> (base, alt or 0)``."""

    def __init__(self, path: Path | None):
        self.path = path
        self.base: dict[str, int] = {}
        self.alt: dict[str, int] = {}
        if path is not None and path.exists():
            with open(path, encoding="utf-8") as fh:
                for line in fh:
                    if line.startswith("#") or "\t" not in line:
                        continue
                    b, a, key = line.rstrip("\n").split("\t")
                    self.base[key] = int(b, 16)
                    if a != "-":
                        self.alt[key] = int(a, 16)
        self.next = CP_FIRST_CLUSTER
        for key, cp in self.base.items():
            self.next = max(self.next, cp + base_size(key))
        for key, cp in self.alt.items():
            self.next = max(self.next, cp + alt_size(key))

    def _take(self, n: int) -> int:
        cp = self.next
        self.next += n
        if self.next - 1 > PUA_END:
            raise SystemExit("out of private-use code points")
        return cp

    def ensure_base(self, key: str) -> int:
        if key not in self.base:
            self.base[key] = self._take(base_size(key))
        return self.base[key]

    def ensure_alt(self, key: str) -> int:
        if key not in self.alt:
            self.alt[key] = self._take(alt_size(key))
        return self.alt[key]

    def save(self) -> None:
        if self.path is None:
            return
        with open(self.path, "w", encoding="utf-8") as fh:
            fh.write("# bterm code point assignments: base<TAB>alt<TAB>cluster\n")
            fh.write("# APPEND-ONLY. Never edit, reorder or reuse a line: installed fonts depend on it.\n")
            for key, cp in sorted(self.base.items(), key=lambda kv: kv[1]):
                alt = self.alt.get(key)
                fh.write(f"{cp:06X}\t{alt:06X}\t{key}\n" if alt else f"{cp:06X}\t-\t{key}\n")


# --------------------------------------------------------------------------
# glyph construction


def _freeze(contours):
    return tuple((start, tuple(segs)) for start, segs in contours)


def _to_glyph(contours):
    pen = TTGlyphPen(None)
    geom.draw(contours, pen)
    glyph = pen.glyph()
    if glyph.numberOfContours > 0:
        # Slices keep the source font's overlapping components.
        glyph.flags[0] |= _g_l_y_f.flagOverlapSimple
    return glyph


def _missing_box(design: Design):
    """An open box: shown when a cluster cannot be drawn."""
    w = design.cell
    x0, x1, y0, y1, t = 70, w - 70, 0, 620, 46
    outer = geom.rect(x0, y0, x1, y1, clockwise=True)
    inner = geom.rect(x0 + t, y0 + t, x1 - t, y1 - t, clockwise=False)
    return geom.to_int_contours([outer, inner])


def _filler(source: Source, design: Design):
    rng = source.axis_range("wdth")
    ref = rng[1] if rng else None
    top, thick = source.headline(ref, design.wght)
    y1 = top * design.scale + design.baseline_shift
    y0 = y1 - thick * design.scale
    return geom.to_int_contours([geom.rect(-design.bleed, y0, design.cell + design.bleed, y1, clockwise=True)])


class Assembler:
    def __init__(self, design: Design):
        self.design = design
        self.order = [".notdef"]
        self.glyphs = {".notdef": _to_glyph(_missing_box(design))}
        self.cmap: dict[int, str] = {}
        self._by_shape: dict = {}

    def add(self, cp: int, contours) -> None:
        frozen = _freeze(contours)
        name = self._by_shape.get(frozen)
        if name is None:
            name = f"u{cp:06X}"
            self._by_shape[frozen] = name
            self.order.append(name)
            self.glyphs[name] = _to_glyph(contours)
        self.cmap[cp] = name


def plan(source: Source, design: Design, keys: list[str], lock: Lock) -> dict[str, dict]:
    """Allocate code points and decide, per cluster, which variants have alternates.

    The plan is computed once from the Regular design and reused for every
    weight so that all faces of the family share one map.
    """
    entries: dict[str, dict] = {}
    for key in keys:
        lock.ensure_base(key)
    for key in keys:
        m = inventory.max_cells(key)
        mask = 0
        flags = FLAG_LETTER if inventory.is_letter(key) else 0
        for n in range(1, m + 1):
            fitted = fit(source, key, n, design)
            if fitted is None:
                raise RuntimeError(f"cluster {key!r} cannot be shaped; filter it before allocation")
            if fitted.alts is not None:
                mask |= 1 << (n - 1)
            if n == m:
                if fitted.reach[0] and (fitted.pad == 0 or fitted.alts is not None):
                    flags |= FLAG_REACH_LEFT
                if fitted.reach[1] and (fitted.pad == 0 or fitted.alts is not None):
                    flags |= FLAG_REACH_RIGHT
        alt = lock.ensure_alt(key) if (mask or key in lock.alt) else 0
        entries[key] = {"base": lock.base[key], "alt": alt, "m": m, "mask": mask, "flags": flags}
    return entries


def build_face(source: Source, design: Design, entries: dict[str, dict], log=sys.stderr):
    """Fit every cluster for one weight and return ``(assembler, stats)``."""
    asm = Assembler(design)
    asm.add(CP_MISSING, _missing_box(design))
    asm.add(CP_FILLER, _filler(source, design))
    asm.add(CP_BLANK, [])
    stats = {"variants": 0, "padded": 0, "with_alternates": 0, "squeezed_below_0.75": 0, "stretched": 0,
             "v_squeezed": 0, "min_x_scale": 9.0}
    t0 = time.time()
    for i, (key, e) in enumerate(sorted(entries.items(), key=lambda kv: kv[1]["base"])):
        for n in range(1, e["m"] + 1):
            fitted = fit(source, key, n, design)
            stats["variants"] += 1
            stats["padded"] += fitted.pad > 0
            stats["squeezed_below_0.75"] += fitted.x_scale < 0.75
            stats["stretched"] += fitted.x_scale > 1.02
            stats["min_x_scale"] = min(stats["min_x_scale"], fitted.x_scale)
            stats["v_squeezed"] += fitted.info["k_below"] != 1.0 or fitted.info["k_above"] != 1.0
            cp = e["base"] + n * (n - 1) // 2
            for k, sl in enumerate(fitted.slices):
                asm.add(cp + k, sl)
            if e["mask"] >> (n - 1) & 1:
                stats["with_alternates"] += 1
                acp = e["alt"] + alt_offset(n)
                alts = fitted.alts or {}
                # A heavier weight may not need the padding the Regular did; the
                # alternates then simply repeat the base slices.
                asm.add(acp, alts.get("no_left", fitted.slices[0]))
                asm.add(acp + 1, alts.get("no_right", fitted.slices[-1]))
                if n == 1:
                    asm.add(acp + 2, alts.get("none", fitted.slices[0]))
        if log and (i + 1) % 2000 == 0:
            print(f"  {i + 1}/{len(entries)} clusters, {len(asm.order)} glyphs, {time.time() - t0:.0f}s", file=log)
    stats["glyphs"] = len(asm.order)
    stats["codepoints"] = len(asm.cmap)
    return asm, stats


# --------------------------------------------------------------------------
# font file


def write_font(asm: Assembler, design: Design, path: Path, *, family: str, style: str, version: str,
               map_id: str, source_notice: str) -> None:
    bold = style.lower() == "bold"
    fb = FontBuilder(unitsPerEm=1000, isTTF=True)
    fb.setupGlyphOrder(asm.order)
    fb.setupCharacterMap(asm.cmap)
    fb.setupGlyf(asm.glyphs)
    glyf = fb.font["glyf"]
    metrics = {}
    for name in asm.order:
        g = glyf[name]
        metrics[name] = (design.cell, g.xMin if g.numberOfContours else 0)
    fb.setupHorizontalMetrics(metrics)
    ascent, descent = 950, -250
    fb.setupHorizontalHeader(ascent=ascent, descent=descent, lineGap=0)
    ps_name = family.replace(" ", "") + "-" + style
    fb.setupNameTable(
        {
            "copyright": f"Copyright 2026 The bterm Authors. Glyph outlines derived from: {source_notice}",
            "familyName": family,
            "styleName": style,
            "uniqueFontIdentifier": f"{version};BTRM;{ps_name};{map_id}",
            "fullName": f"{family} {style}" if style != "Regular" else family,
            "version": f"Version {version}; bterm-map {map_id}",
            "psName": ps_name,
            "manufacturer": "bterm",
            "description": (
                "Display-only font for the bterm terminal wrapper. It contains pre-shaped Bangla "
                "clusters cut into fixed-width cells and mapped to private-use code points. "
                "It has no Unicode Bangla characters and is useless without bterm."
            ),
            "licenseDescription": (
                "This Font Software is licensed under the SIL Open Font License, Version 1.1. "
                "This license is available with a FAQ at: https://openfontlicense.org"
            ),
            "licenseInfoURL": "https://openfontlicense.org",
        }
    )
    fb.setupOS2(
        version=4,
        sTypoAscender=ascent,
        sTypoDescender=descent,
        sTypoLineGap=0,
        usWinAscent=ascent,
        usWinDescent=-descent,
        sxHeight=540,
        sCapHeight=720,
        xAvgCharWidth=design.cell,
        usWeightClass=700 if bold else 400,
        fsSelection=(0x20 if bold else 0x40) | 0x80,
        achVendID="BTRM",
        panose=_panose(bold),
        ulUnicodeRange1=0,
        ulUnicodeRange2=1 << (57 - 32),  # "Non-Plane 0"
        ulUnicodeRange3=1 << (90 - 64),  # "Private Use (plane 15/16)"
        ulUnicodeRange4=0,
    )
    fb.setupPost(isFixedPitch=1, keepGlyphNames=False, underlinePosition=-120, underlineThickness=60)
    fb.font["head"].macStyle = 1 if bold else 0
    path.parent.mkdir(parents=True, exist_ok=True)
    fb.save(str(path))


def _panose(bold: bool):
    from fontTools.ttLib.tables.O_S_2f_2 import Panose

    p = Panose()
    p.bFamilyType = 2
    p.bSerifStyle = 11
    p.bWeight = 8 if bold else 5
    p.bProportion = 9  # monospaced
    p.bContrast = p.bStrokeVariation = p.bArmStyle = p.bLetterForm = p.bMidline = p.bXHeight = 0
    return p


# --------------------------------------------------------------------------
# map files


def write_map(entries: dict[str, dict], out_bin: Path, out_json: Path, design: Design, version: str) -> str:
    """Write the binary map (for Rust) and the JSON map (for the web page / JS).

    Binary layout, little endian::

        "BTRMMAP2"  u32 count  u32 cell  char[16] map_id
        count * { u32 key_off, u16 key_len, u8 m, u8 flags, u32 base, u32 alt, u8 mask, u8[3] pad }
        key bytes (UTF-8), entries sorted by key bytes

    Returns the map id: a short hash over the assignments, also written into
    the font's version string so the wrapper can tell whether an installed
    font matches the map it was built with.
    """
    rows = sorted((key.encode("utf-8"), e) for key, e in entries.items())
    h = hashlib.sha256()
    for kb, e in rows:
        h.update(struct.pack("<IIBBB", e["base"], e["alt"], e["m"], e["flags"], e["mask"]))
        h.update(kb)
        h.update(b"\0")
    map_id = h.hexdigest()[:12]

    blob = bytearray()
    table = bytearray()
    for kb, e in rows:
        table += struct.pack("<IHBBIIB3x", len(blob), len(kb), e["m"], e["flags"], e["base"], e["alt"], e["mask"])
        blob += kb
    header = MAP_MAGIC + struct.pack("<II", len(rows), design.cell) + map_id.encode("ascii").ljust(16, b"\0")
    out_bin.parent.mkdir(parents=True, exist_ok=True)
    out_bin.write_bytes(bytes(header) + bytes(table) + bytes(blob))

    out_json.parent.mkdir(parents=True, exist_ok=True)
    with open(out_json, "w", encoding="utf-8") as fh:
        json.dump(
            {
                "version": version,
                "mapId": map_id,
                "cell": design.cell,
                "missing": CP_MISSING,
                "filler": CP_FILLER,
                "blank": CP_BLANK,
                # cluster -> [base, m, flags, alt, mask]
                "clusters": {kb.decode("utf-8"): [e["base"], e["m"], e["flags"], e["alt"], e["mask"]] for kb, e in rows},
            },
            fh,
            ensure_ascii=False,
            separators=(",", ":"),
        )
    return map_id


# --------------------------------------------------------------------------
# top level


def shapeable(source: Source, keys: list[str], wght: float) -> list[str]:
    """Drop clusters the source font has no glyphs for."""
    rng = source.axis_range("wdth")
    ref = rng[1] if rng else None
    out = []
    for key in keys:
        sh = source.shape(key, ref, wght)
        if sh.has_notdef or geom.bounds(sh.contours) is None:
            continue
        out.append(key)
    return out


def run(*, source_path: Path, source_notice: str, design: Design, bold_wght: float, data_dir: Path,
        fonts_dir: Path, map_dir: Path, family: str, version: str, limit: int | None = None,
        styles=("Regular", "Bold"), file_stem: str | None = None, use_lock: bool = True) -> dict:
    source = Source(str(source_path))
    freq = inventory.load_freq(data_dir / "cluster_freq.tsv")
    keys = inventory.build(freq)
    keys = shapeable(source, keys, design.wght)
    if limit:
        keys = keys[:limit]
    lock = Lock(data_dir / "codepoints.tsv" if use_lock else None)
    before = len(lock.base)
    # Clusters already pinned stay in the font even if the inventory rules change.
    keys = list(dict.fromkeys(list(lock.base) + keys))
    # One map for every flavour: the plan always comes from the canonical
    # 600-unit Regular design, whatever cell width or weight is being drawn.
    entries = plan(source, replace(design, cell=Design().cell), keys, lock)
    lock.save()
    print(f"inventory: {len(keys)} clusters ({len(lock.base) - before} newly allocated), "
          f"{sum(1 for e in entries.values() if e['alt'])} with edge alternates, "
          f"code points used: {lock.next - PUA_BASE} of {PUA_END - PUA_BASE + 1}, "
          f"corpus coverage {100 * inventory.coverage(keys, freq):.4f}%", file=sys.stderr)

    map_id = write_map(entries, map_dir / "bterm.map", map_dir / "bterm-map.json", design, version)
    report = {"clusters": len(entries), "mapId": map_id, "design": asdict(design), "faces": {}}
    stem = file_stem or family.replace(" ", "")
    for style in styles:
        d = design if style == "Regular" else replace(design, wght=bold_wght)
        print(f"building {style} (wght {d.wght:g})", file=sys.stderr)
        asm, stats = build_face(source, d, entries)
        out = fonts_dir / f"{stem}-{style}.ttf"
        write_font(asm, d, out, family=family, style=style, version=version, map_id=map_id,
                   source_notice=source_notice)
        stats["bytes"] = out.stat().st_size
        report["faces"][style] = stats
        print(f"  wrote {out} ({stats['bytes'] / 1e6:.2f} MB): {stats}", file=sys.stderr)
    return report
