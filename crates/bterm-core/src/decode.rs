//! Turn private-use glyphs back into Unicode Bangla.
//!
//! Text selected with the mouse in the outer terminal contains the glyph
//! characters, not the Bangla they draw. [`decode`] reverses that, so
//! `pbpaste | bterm decode` (or the wrapper's own copy mode) yields real text.

use crate::cluster::{is_consonant, H, ZWNJ};
use crate::map::{is_bterm_char, ClusterMap, BLANK, FILLER, MISSING};

/// Replace every bterm glyph in `text` with the Bangla it stands for.
///
/// Slices of one cluster collapse into a single copy of the cluster, padding
/// cells disappear, and all other characters pass through. A selection that
/// starts or ends in the middle of a cluster still yields the whole cluster.
///
/// The result is canonically equivalent to the original text and draws the
/// same way: a visible hasanta followed by a consonant gets a ZWNJ so the two
/// do not fuse into a conjunct that was never on screen.
pub fn decode(text: &str) -> String {
    decode_with(text, ClusterMap::embedded())
}

/// [`decode`] against a specific map.
pub fn decode_with(text: &str, map: &ClusterMap) -> String {
    if !text.chars().any(is_bterm_char) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    // (entry, variant width, next slice index) while inside a multi-cell cluster
    let mut pending: Option<(usize, u8, u8)> = None;
    for c in text.chars() {
        if !is_bterm_char(c) {
            pending = None;
            out.push(c);
            continue;
        }
        if c == FILLER || c == BLANK {
            // Padding may sit between the slices' neighbours, never inside a
            // cluster, so it does not interrupt anything worth tracking.
            continue;
        }
        if c == MISSING {
            pending = None;
            out.push('\u{FFFD}');
            continue;
        }
        let Some(s) = map.slice_of(c) else {
            pending = None;
            out.push('\u{FFFD}');
            continue;
        };
        let continues = pending == Some((s.entry, s.cells, s.index));
        if !continues {
            let key = map.key(map.entry(s.entry));
            if out.ends_with(H) && key.chars().next().is_some_and(is_consonant) {
                out.push(ZWNJ);
            }
            out.push_str(key);
        }
        pending = (s.index + 1 < s.cells).then_some((s.entry, s.cells, s.index + 1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::normalize;
    use crate::encode::encode;
    use crate::width::WidthModel;

    #[test]
    fn round_trip() {
        for model in [WidthModel::Narrow, WidthModel::Wide, WidthModel::Grapheme] {
            for text in [
                "আমার সোনার বাংলা, আমি তোমায় ভালোবাসি।",
                "বিশ্ববিদ্যালয়ের ছাত্রছাত্রীরা স্বাধীনতা ও মুক্তিযুদ্ধের ইতিহাস পড়ছে",
                "git commit -m \"নতুন ফিচার যুক্ত\"",
                "কি কি কি",
                "ক্ষ ক্ষ ক্ষ স্ত্রী স্ত্রী",
            ] {
                let enc = encode(text, &model);
                assert_ne!(enc, text);
                assert_eq!(decode(&enc), normalize(text), "{model:?}");
            }
        }
    }

    #[test]
    fn partial_selection_yields_whole_cluster() {
        let enc = encode("কি", &WidthModel::Wide);
        let slices: Vec<char> = enc.chars().collect();
        assert_eq!(slices.len(), 2);
        assert_eq!(decode(&slices[1].to_string()), "কি");
        assert_eq!(decode(&slices[0].to_string()), "কি");
    }

    #[test]
    fn explicit_hasanta_survives() {
        let text = "ক্\u{200C}ষ";
        assert_eq!(decode(&encode(text, &WidthModel::Narrow)), text);
        // ... and an unknown conjunct, drawn with visible hasantas, comes back
        // as what was drawn.
        assert_eq!(decode(&encode("ঝ্ঞ", &WidthModel::Narrow)), "ঝ্\u{200C}ঞ");
    }

    #[test]
    fn plain_text_is_untouched() {
        assert_eq!(decode("hello বাংলা"), "hello বাংলা");
    }
}
