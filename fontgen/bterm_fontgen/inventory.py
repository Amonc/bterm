"""Decide which Bangla clusters get a precomposed glyph.

Two sources are merged:

* **corpus** – every cluster seen in real text (``data/cluster_freq.tsv``),
  so whatever people actually write is covered, including loan-word spellings;
* **systematic** – the full grid of base × vowel sign (× modifier) for every
  consonant and every conjunct that occurs in the corpus, so a valid syllable
  is never missing just because the corpus happened not to contain it.

The result is an ordered list of normalized cluster keys. Order only matters
for code point allocation of *new* clusters; existing assignments are pinned
by ``data/codepoints.tsv`` (see ``build.py``).
"""

from __future__ import annotations

import re
from collections import Counter
from pathlib import Path

from .bangla import (
    CONSONANTS,
    H,
    INDEPENDENT_VOWELS,
    MARKS,
    NUKTA,
    RA,
    YA,
    ZWJ,
    normalize,
    wide_width,
)

MAX_CELLS = 4  # widest precomposed variant; wider requests are padded at runtime

VOWEL_STATES = ["", "া", "ি", "ী", "ু", "ূ", "ৃ", "ে", "ৈ", "ো", "ৌ", H]
CANDRABINDU, ANUSVARA, VISARGA = "ঁ", "ং", "ঃ"
MODIFIER_STATES = ["", CANDRABINDU, ANUSVARA, VISARGA]

# Consonants in modern Bangla use, in key (decomposed-nukta) form.
STANDARD_CONSONANTS = [
    chr(c)
    for c in list(range(0x0995, 0x09A9)) + list(range(0x09AA, 0x09B1)) + [0x09B2] + list(range(0x09B6, 0x09BA))
] + ["ড" + NUKTA, "ঢ" + NUKTA, "য" + NUKTA]
ASSAMESE = ["ৰ", "ৱ"]
STANDARD_VOWELS = [chr(c) for c in list(range(0x0985, 0x098C)) + [0x098F, 0x0990, 0x0993, 0x0994]]

# Stand-alone symbols that are one cell wide and never combine.
SYMBOLS = (
    [chr(c) for c in range(0x09E6, 0x09F0)]  # digits
    + [chr(c) for c in range(0x09F2, 0x09FE)]  # currency, fractions, isshar, abbreviation sign
    + ["ঀ", "ঌ", "ঽ", "ৎ", "ৠ", "ৡ", "।", "॥"]
)

_C = "(?:[ক-হৰৱ]়?)"
_SKELETON = re.compile(f"^{_C}(?:{ZWJ}?{H}{ZWJ}?{_C})*")
_VALID = re.compile(
    f"^(?:{_C}(?:{ZWJ}?{H}{ZWJ}?{_C})*|[অ-ঔৠৡ](?:{H}{YA})?)"
    "(?:্|[া-ৄেৈোৌৢৣ])?"
    "ঁ?[ংঃ]?$"
)


def skeleton(key: str) -> str:
    """The consonant part of a cluster (``স্ত্রী`` -> ``স্ত্র``); empty if none."""
    m = _SKELETON.match(key)
    return m.group(0) if m else ""


def is_letter(key: str) -> bool:
    """Clusters that join their neighbours into a word (as opposed to digits,
    punctuation, currency signs and marks standing alone)."""
    c = key[0]
    return c in CONSONANTS or c in INDEPENDENT_VOWELS or c == "\u09ce"


def is_valid(key: str) -> bool:
    """Well-formed syllable: base, at most one vowel sign, sane modifiers."""
    return bool(_VALID.match(key))


def load_freq(path: Path) -> Counter:
    counts: Counter = Counter()
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            if line.startswith("#") or "\t" not in line:
                continue
            key, c = line.rstrip("\n").split("\t")
            counts[normalize(key)] += int(c)
    return counts


def max_cells(key: str) -> int:
    return max(1, min(MAX_CELLS, wide_width(key)))


def build(
    freq: Counter,
    min_count_valid: int = 2,
    min_count_any: int = 25,
    min_skeleton_count: int = 40,
) -> list[str]:
    """Return the ordered inventory of cluster keys."""
    seen: dict[str, None] = {}

    def add(key: str) -> None:
        if key and key not in seen:
            seen[key] = None

    # --- 1. the alphabet itself, always first -------------------------------
    for v in STANDARD_VOWELS:
        add(v)
    for c in STANDARD_CONSONANTS + ASSAMESE:
        add(c)
    for s in SYMBOLS:
        add(s)
    for m in sorted(MARKS):
        add(m)  # orphan marks (drawn on a dotted circle)

    # --- 2. systematic grid for single consonants ---------------------------
    for c in STANDARD_CONSONANTS:
        for v in VOWEL_STATES:
            for m in MODIFIER_STATES:
                if v == H and m:
                    continue
                add(c + v + m)
    for c in ASSAMESE:
        for v in VOWEL_STATES:
            add(c + v)
    for v in STANDARD_VOWELS:
        for m in MODIFIER_STATES:
            add(v + m)
    for v in ("অ", "এ"):  # অ্যা / এ্যা family
        for sign in ("", "া", "ে", "ো"):
            for m in ("", CANDRABINDU, ANUSVARA):
                add(v + H + YA + sign + m)

    # --- 3. conjunct skeletons: from the corpus plus the regular families ---
    skel_counts: Counter = Counter()
    for key, c in freq.items():
        sk = skeleton(key)
        if sk and H in sk and is_valid(key):
            skel_counts[sk] += c
    skeletons: dict[str, None] = {}
    for sk, c in skel_counts.most_common():
        if c >= min_skeleton_count:
            skeletons[sk] = None
    for c in STANDARD_CONSONANTS:
        skeletons.setdefault(c + H + YA, None)  # ya-phala on everything
        skeletons.setdefault(c + H + RA, None)  # ra-phala
        if c != RA:
            skeletons.setdefault(RA + H + c, None)  # reph
    skeletons.setdefault(RA + ZWJ + H + YA, None)  # র‍্য

    for sk in skeletons:
        for v in VOWEL_STATES:
            add(sk + v)
        # candrabindu / anusvara / visarga on conjuncts only where attested
    # --- 4. everything else the corpus contains -----------------------------
    for key, c in sorted(freq.items(), key=lambda kv: (-kv[1], kv[0])):
        if len(key) > 14:
            continue
        if c >= min_count_any or (c >= min_count_valid and is_valid(key)):
            add(key)

    return list(seen)


def coverage(inventory: list[str], freq: Counter) -> float:
    have = set(inventory)
    total = sum(freq.values())
    hit = sum(c for k, c in freq.items() if k in have)
    return hit / total if total else 1.0
