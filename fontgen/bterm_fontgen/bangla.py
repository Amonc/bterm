"""Bangla text model shared by the font generator.

The same rules are implemented in Rust in ``crates/bterm-core/src/cluster.rs``;
``tests/segmentation_vectors.tsv`` is generated from this module and replayed by
the Rust test-suite so the two can never drift apart.
"""

from __future__ import annotations

import unicodedata

H = "্"  # hasanta / virama
NUKTA = "়"
ZWNJ = "‌"
ZWJ = "‍"
YA = "য"
RA = "র"
BA = "ব"

CONSONANTS = frozenset(
    [chr(c) for c in range(0x0995, 0x09A9)]
    + [chr(c) for c in range(0x09AA, 0x09B1)]
    + ["ল"]
    + [chr(c) for c in range(0x09B6, 0x09BA)]
    + ["ড়", "ঢ়", "য়", "ৰ", "ৱ"]
)
INDEPENDENT_VOWELS = frozenset(
    [chr(c) for c in range(0x0985, 0x098D)] + ["এ", "ঐ", "ও", "ঔ", "ৠ", "ৡ"]
)
# Dependent vowel signs. MC = spacing (width 1 on glibc, 0 on macOS/vim), MN = non-spacing.
VOWEL_SIGNS_MC = frozenset("ািীেৈোৌৗ")
VOWEL_SIGNS_MN = frozenset("ুূৃৄৢৣ")
VOWEL_SIGNS = VOWEL_SIGNS_MC | VOWEL_SIGNS_MN
MODIFIERS_MC = frozenset("ংঃ")  # anusvara, visarga
MODIFIERS_MN = frozenset("ঁ৾")  # candrabindu, sandhi mark
MODIFIERS = MODIFIERS_MC | MODIFIERS_MN
MARKS = VOWEL_SIGNS | MODIFIERS | {H, NUKTA}

# Canonical-equivalence folds used for map keys (see ``normalize``).
_DECOMPOSE = {"ড়": "ড়", "ঢ়": "ঢ়", "য়": "য়"}
_COMPOSE = {"ো": "ো", "ৌ": "ৌ"}


def is_bengali(ch: str) -> bool:
    return "ঀ" <= ch <= "৿"


def is_mark_or_joiner(ch: str) -> bool:
    return ch in MARKS or ch == ZWJ or ch == ZWNJ


def normalize(text: str) -> str:
    """Fold canonically-equivalent spellings onto one key form.

    * U+09DC/DD/DF (composition-excluded) -> base + nukta
    * e-kar + aa-kar / au-length-mark -> o-kar / au-kar
    """
    if not any(ch in _DECOMPOSE or ch == "ে" for ch in text):
        return text
    out = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch in _DECOMPOSE:
            out.append(_DECOMPOSE[ch])
        elif ch == "ে" and i + 1 < n and text[i : i + 2] in _COMPOSE:
            out.append(_COMPOSE[text[i : i + 2]])
            i += 1
        else:
            out.append(ch)
        i += 1
    return "".join(out)


def cluster_end(text: str, i: int) -> int:
    """Return the end index of the orthographic cluster starting at ``text[i]``.

    Unicode 15.1 extended grapheme clusters with the Indic conjunct rule (GB9c),
    plus one deliberate extension that matches HarfBuzz and real Bangla spelling:
    an independent vowel followed by hasanta + ya (অ্যা, এ্যা) stays together.
    """
    n = len(text)
    c = text[i]
    i += 1
    if c in CONSONANTS:
        while True:
            while i < n and text[i] == NUKTA:
                i += 1
            j = i
            if j < n and text[j] == ZWJ:
                j += 1
            if j < n and text[j] == H:
                k = j + 1
                if k < n and text[k] == ZWJ:
                    k += 1
                if k < n and text[k] in CONSONANTS:
                    i = k + 1
                    continue
            break
    elif c in INDEPENDENT_VOWELS:
        if i + 1 < n and text[i] == H and text[i + 1] == YA:
            i += 2
    while i < n and is_mark_or_joiner(text[i]):
        i += 1
    return i


def segment(text: str):
    """Yield ``(cluster, is_bangla)`` pairs covering ``text``.

    Non-Bangla text is yielded one code point at a time (the caller does not
    care about its clustering); Bangla text is yielded per orthographic cluster.
    """
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if is_bengali(ch):
            j = cluster_end(text, i)
            yield text[i:j], True
            i = j
        else:
            yield ch, False
            i += 1


def wide_width(cluster: str) -> int:
    """Cells the cluster takes under the *widest* common model (glibc: Mc = 1)."""
    w = 0
    for ch in cluster:
        if ch == ZWJ or ch == ZWNJ:
            continue
        if unicodedata.category(ch) in ("Mn", "Me", "Cf"):
            continue
        w += 1
    return w


def narrow_width(cluster: str) -> int:
    """Cells under the macOS libc / vim model (every mark is zero-width)."""
    w = 0
    for ch in cluster:
        if ch == ZWJ or ch == ZWNJ:
            continue
        if unicodedata.category(ch) in ("Mn", "Me", "Cf", "Mc"):
            continue
        w += 1
    return max(w, 1)
