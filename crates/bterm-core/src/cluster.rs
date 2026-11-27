//! Bangla orthographic clusters.
//!
//! The rules are Unicode 15.1 extended grapheme clusters with the Indic
//! conjunct rule (GB9c), plus one deliberate extension that matches HarfBuzz
//! and real Bangla spelling: an independent vowel followed by hasanta + ya
//! (অ্যা, এ্যা) stays together.
//!
//! `fontgen/bterm_fontgen/bangla.py` implements the same rules for the font
//! generator; `tests/vectors.tsv` keeps the two in lock-step.

use std::borrow::Cow;

/// Hasanta (virama).
pub const H: char = '\u{09CD}';
pub const NUKTA: char = '\u{09BC}';
pub const ZWNJ: char = '\u{200C}';
pub const ZWJ: char = '\u{200D}';
pub const YA: char = '\u{09AF}';
pub const DANDA: char = '\u{0964}';
pub const DOUBLE_DANDA: char = '\u{0965}';

#[inline]
pub fn is_bengali(c: char) -> bool {
    ('\u{0980}'..='\u{09FF}').contains(&c)
}

/// Characters this library takes responsibility for drawing: the Bengali
/// block plus the two dandas (which live in the Devanagari block).
#[inline]
pub fn is_bangla_start(c: char) -> bool {
    is_bengali(c) || c == DANDA || c == DOUBLE_DANDA
}

#[inline]
pub fn is_consonant(c: char) -> bool {
    matches!(c,
        '\u{0995}'..='\u{09A8}'
        | '\u{09AA}'..='\u{09B0}'
        | '\u{09B2}'
        | '\u{09B6}'..='\u{09B9}'
        | '\u{09DC}' | '\u{09DD}' | '\u{09DF}'
        | '\u{09F0}' | '\u{09F1}')
}

#[inline]
pub fn is_independent_vowel(c: char) -> bool {
    matches!(c, '\u{0985}'..='\u{098C}' | '\u{098F}' | '\u{0990}' | '\u{0993}' | '\u{0994}' | '\u{09E0}' | '\u{09E1}')
}

/// Dependent vowel signs, modifiers, hasanta and nukta.
#[inline]
pub fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0981}'..='\u{0983}'
        | '\u{09BC}'
        | '\u{09BE}'..='\u{09C4}'
        | '\u{09C7}' | '\u{09C8}'
        | '\u{09CB}'..='\u{09CD}'
        | '\u{09D7}'
        | '\u{09E2}' | '\u{09E3}'
        | '\u{09FE}')
}

/// Spacing marks (general category Mc): one cell wide on glibc, zero on
/// macOS and in vim.
#[inline]
pub fn is_spacing_mark(c: char) -> bool {
    matches!(c, '\u{0982}' | '\u{0983}' | '\u{09BE}'..='\u{09C0}' | '\u{09C7}' | '\u{09C8}' | '\u{09CB}' | '\u{09CC}' | '\u{09D7}')
}

#[inline]
pub fn is_mark_or_joiner(c: char) -> bool {
    is_mark(c) || c == ZWJ || c == ZWNJ
}

/// End (exclusive) of the cluster that starts at `chars[i]`.
pub fn cluster_end(chars: &[char], mut i: usize) -> usize {
    let n = chars.len();
    let c = chars[i];
    i += 1;
    if c == DANDA || c == DOUBLE_DANDA {
        return i;
    }
    if is_consonant(c) {
        loop {
            while i < n && chars[i] == NUKTA {
                i += 1;
            }
            let mut j = i;
            if j < n && chars[j] == ZWJ {
                j += 1;
            }
            if j < n && chars[j] == H {
                let mut k = j + 1;
                if k < n && chars[k] == ZWJ {
                    k += 1;
                }
                if k < n && is_consonant(chars[k]) {
                    i = k + 1;
                    continue;
                }
            }
            break;
        }
    } else if is_independent_vowel(c) && i + 1 < n && chars[i] == H && chars[i + 1] == YA {
        i += 2;
    }
    while i < n && is_mark_or_joiner(chars[i]) {
        i += 1;
    }
    i
}

/// Would appending `c` to the cluster `prev` keep it a single cluster?
///
/// Only consonants can extend a cluster across what would otherwise be a cell
/// boundary (marks are zero-width and never start a cell).
pub fn continues_cluster(prev: &str, c: char) -> bool {
    if !is_consonant(c) {
        return false;
    }
    let mut it = prev.chars().rev();
    let mut last = it.next();
    if last == Some(ZWJ) {
        last = it.next();
    }
    if last != Some(H) {
        return false;
    }
    let mut chars: Vec<char> = prev.chars().collect();
    if chars.is_empty() || !is_bengali(chars[0]) {
        return false;
    }
    chars.push(c);
    cluster_end(&chars, 0) == chars.len()
}

/// Split a string into clusters. Bangla text comes out one orthographic
/// cluster at a time, everything else one `char` at a time.
pub fn segments(text: &str) -> Vec<(&str, bool)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let plain: Vec<char> = chars.iter().map(|&(_, c)| c).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < plain.len() {
        let bangla = is_bangla_start(plain[i]);
        let j = if bangla { cluster_end(&plain, i) } else { i + 1 };
        let start = chars[i].0;
        let end = if j < chars.len() { chars[j].0 } else { text.len() };
        out.push((&text[start..end], bangla));
        i = j;
    }
    out
}

/// Fold canonically-equivalent spellings onto the form used for map keys:
///
/// * U+09DC / U+09DD / U+09DF (composition exclusions) → base + nukta
/// * e-kar + aa-kar → o-kar, e-kar + au length mark → au-kar
pub fn normalize(text: &str) -> Cow<'_, str> {
    if !text.chars().any(|c| matches!(c, '\u{09DC}' | '\u{09DD}' | '\u{09DF}' | '\u{09C7}')) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 4);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{09DC}' => out.push_str("\u{09A1}\u{09BC}"),
            '\u{09DD}' => out.push_str("\u{09A2}\u{09BC}"),
            '\u{09DF}' => out.push_str("\u{09AF}\u{09BC}"),
            '\u{09C7}' => match it.peek() {
                Some('\u{09BE}') => {
                    it.next();
                    out.push('\u{09CB}');
                }
                Some('\u{09D7}') => {
                    it.next();
                    out.push('\u{09CC}');
                }
                _ => out.push(c),
            },
            _ => out.push(c),
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(s: &str) -> Vec<&str> {
        segments(s).into_iter().map(|(t, _)| t).collect()
    }

    #[test]
    fn conjuncts_stay_together() {
        assert_eq!(seg("ক্ষ"), ["ক্ষ"]);
        assert_eq!(seg("স্ত্রী"), ["স্ত্রী"]);
        assert_eq!(seg("বাংলা"), ["বাং", "লা"]);
        assert_eq!(seg("র্ক"), ["র্ক"]);
    }

    #[test]
    fn joiners() {
        // explicit hasanta: ZWNJ stops the conjunct
        assert_eq!(seg("ক্\u{200C}ষ"), ["ক্\u{200C}", "ষ"]);
        // ra + ZWJ + hasanta + ya is one cluster (র‍্যাব)
        assert_eq!(seg("র\u{200D}্যাব"), ["র\u{200D}্যা", "ব"]);
    }

    #[test]
    fn vowel_ya_phala() {
        assert_eq!(seg("অ্যাপ"), ["অ্যা", "প"]);
    }

    #[test]
    fn mixed_text() {
        assert_eq!(seg("aক।b"), ["a", "ক", "।", "b"]);
    }

    #[test]
    fn normalization() {
        assert_eq!(normalize("য়"), "য\u{09BC}");
        assert_eq!(normalize("কো"), "কো");
        assert_eq!(normalize("ক\u{09C7}\u{09BE}"), "ক\u{09CB}");
        assert!(matches!(normalize("কলম"), Cow::Borrowed(_)));
    }

    #[test]
    fn continuation() {
        assert!(continues_cluster("ক্", 'ষ'));
        assert!(!continues_cluster("ক", 'ষ'));
        assert!(!continues_cluster("ক্\u{200C}", 'ষ'));
        assert!(continues_cluster("ক্\u{200D}", 'ষ'));
    }
}
