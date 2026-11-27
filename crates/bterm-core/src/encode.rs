//! Turn Bangla text laid out in terminal cells into private-use glyphs.
//!
//! The unit of work is a *row of cells*: each cell holds one base character
//! plus whatever zero-width characters were attached to it. That is exactly
//! what a terminal emulator has in its screen buffer, and it is also what
//! [`encode`] builds for a plain string. A cluster spans one or more whole
//! cells; it is replaced by the same number of glyphs, so nothing ever moves.

use crate::cluster::{cluster_end, is_bangla_start, is_bengali, is_mark_or_joiner, ZWJ, ZWNJ};
use crate::map::{ClusterMap, Entry, MISSING};
use crate::width::{advance, Advance, Widths};

/// A cluster may be split across at most this many cells.
const MAX_CLUSTER_CELLS: usize = 16;

/// What to draw in one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellGlyph {
    /// Draw the cell's own text unchanged.
    Keep,
    /// Draw this private-use character instead.
    Glyph(char),
}

/// A run of cells that belongs together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// First cell.
    pub start: usize,
    /// One past the last cell.
    pub end: usize,
    /// True when the span is a Bangla cluster handled by this library.
    pub bangla: bool,
}

#[derive(Clone, Copy)]
struct Piece {
    start: usize,
    end: usize,
    entry: Option<Entry>,
}

/// Reusable scratch space for [`Shaper::shape_row`].
#[derive(Default)]
pub struct Scratch {
    chars: Vec<char>,
    bounds: Vec<usize>,
    text: String,
    pieces: Vec<Piece>,
    glyphs: Vec<char>,
}

/// Shapes rows of cells against a [`ClusterMap`].
#[derive(Clone, Copy)]
pub struct Shaper<'m> {
    map: &'m ClusterMap,
}

impl Default for Shaper<'static> {
    fn default() -> Self {
        Shaper { map: ClusterMap::embedded() }
    }
}

impl<'m> Shaper<'m> {
    pub fn new(map: &'m ClusterMap) -> Self {
        Shaper { map }
    }

    pub fn map(&self) -> &'m ClusterMap {
        self.map
    }

    /// Split a row into cluster spans.
    ///
    /// `cells[i]` is the text stored in cell `i` (empty for blank cells and
    /// for the second half of a double-width character).
    pub fn spans<S: AsRef<str>>(&self, cells: &[S], scratch: &mut Scratch, out: &mut Vec<Span>) {
        out.clear();
        let n = cells.len();
        let mut i = 0;
        while i < n {
            let first = cells[i].as_ref().chars().next();
            if !first.is_some_and(is_bangla_start) {
                out.push(Span { start: i, end: i + 1, bangla: false });
                i += 1;
                continue;
            }
            let len = cluster_cells(cells, i, scratch);
            out.push(Span { start: i, end: i + len, bangla: true });
            i += len;
        }
    }

    /// Decide what to draw in every cell of a row. `out` gets one entry per cell.
    pub fn shape_row<S: AsRef<str>>(&self, cells: &[S], scratch: &mut Scratch, out: &mut Vec<CellGlyph>) {
        out.clear();
        out.resize(cells.len(), CellGlyph::Keep);
        let n = cells.len();

        // Pass 1: find the clusters and resolve them against the map.
        let mut pieces = std::mem::take(&mut scratch.pieces);
        pieces.clear();
        let mut i = 0;
        while i < n {
            let first = cells[i].as_ref().chars().next();
            if !first.is_some_and(is_bangla_start) {
                i += 1;
                continue;
            }
            let len = cluster_cells(cells, i, scratch);
            self.resolve(cells, i, i + len, scratch, &mut pieces);
            i += len;
        }

        // Pass 2: pick glyphs, now that each cluster knows its neighbours.
        let mut glyphs = std::mem::take(&mut scratch.glyphs);
        for (p, piece) in pieces.iter().enumerate() {
            let cells_n = piece.end - piece.start;
            let Some(entry) = piece.entry else {
                for slot in &mut out[piece.start..piece.end] {
                    *slot = CellGlyph::Glyph(MISSING);
                }
                continue;
            };
            let join_left = entry.is_letter()
                && p > 0
                && pieces[p - 1].end == piece.start
                && pieces[p - 1].entry.is_some_and(|e| e.joins_right());
            let join_right = entry.is_letter()
                && p + 1 < pieces.len()
                && pieces[p + 1].start == piece.end
                && pieces[p + 1].entry.is_some_and(|e| e.joins_left());
            glyphs.clear();
            entry.glyphs(cells_n, join_left, join_right, &mut glyphs);
            for (slot, &g) in out[piece.start..piece.end].iter_mut().zip(glyphs.iter()) {
                *slot = CellGlyph::Glyph(g);
            }
        }
        scratch.glyphs = glyphs;
        scratch.pieces = pieces;
    }

    /// Map the cluster in cells `start..end` to font entries.
    ///
    /// Normally that is one entry. A cluster the font does not have is split
    /// greedily at cell boundaries into the longest pieces it does have (a
    /// conjunct then shows with a visible hasanta, an extra vowel sign on a
    /// dotted circle), so text stays readable instead of turning into boxes.
    fn resolve<S: AsRef<str>>(&self, cells: &[S], start: usize, end: usize, scratch: &mut Scratch, out: &mut Vec<Piece>) {
        let mut i = start;
        while i < end {
            let mut found = None;
            let mut j = end;
            while j > i {
                scratch.text.clear();
                for cell in &cells[i..j] {
                    scratch.text.push_str(cell.as_ref());
                }
                if let Some(e) = self.map.lookup(&scratch.text) {
                    found = Some((j, *e));
                    break;
                }
                j -= 1;
            }
            match found {
                Some((j, e)) => {
                    out.push(Piece { start: i, end: j, entry: Some(e) });
                    i = j;
                }
                None => {
                    // A single cell the font cannot draw as it is: drop
                    // trailing marks until something matches.
                    let entry = self.lookup_prefix(cells[i].as_ref(), scratch);
                    out.push(Piece { start: i, end: i + 1, entry });
                    i += 1;
                }
            }
        }
    }

    fn lookup_prefix(&self, cell: &str, scratch: &mut Scratch) -> Option<Entry> {
        scratch.text.clear();
        scratch.text.extend(cell.chars().filter(|&c| is_bengali(c) || is_bangla_start(c) || is_mark_or_joiner(c)));
        while !scratch.text.is_empty() {
            if let Some(e) = self.map.lookup(&scratch.text) {
                return Some(*e);
            }
            scratch.text.pop();
        }
        None
    }
}

/// How many cells, starting at `i`, belong to the cluster that begins there.
fn cluster_cells<S: AsRef<str>>(cells: &[S], i: usize, scratch: &mut Scratch) -> usize {
    scratch.chars.clear();
    scratch.bounds.clear();
    let limit = cells.len().min(i + MAX_CLUSTER_CELLS);
    let mut j = i;
    while j < limit {
        let text = cells[j].as_ref();
        if j > i && !text.chars().next().is_some_and(is_bengali) {
            break;
        }
        scratch.chars.extend(text.chars());
        scratch.bounds.push(scratch.chars.len());
        j += 1;
    }
    let end = cluster_end(&scratch.chars, 0);
    // The first cell always belongs; a later cell belongs when the cluster
    // reaches past its first character.
    1 + scratch.bounds[..scratch.bounds.len() - 1].iter().filter(|&&b| b < end).count()
}

/// Lay a string out in cells the way a terminal using `widths` would.
///
/// Returns the text of each cell; the second half of a double-width character
/// is an empty cell. Control characters are dropped.
pub fn layout<W: Widths + ?Sized>(text: &str, widths: &W) -> Vec<String> {
    let mut cells: Vec<String> = Vec::new();
    // Zero-width characters with nothing to attach to (at the very start).
    let mut orphan = String::new();
    for c in text.chars() {
        if c.is_control() {
            continue;
        }
        let prev = cells.iter().rposition(|s| !s.is_empty());
        let prev_text = prev.map(|p| cells[p].as_str()).unwrap_or("");
        match advance(widths, prev_text, c) {
            Advance::Append => match prev {
                Some(p) => cells[p].push(c),
                None => orphan.push(c),
            },
            Advance::Cell(w) => {
                let mut s = std::mem::take(&mut orphan);
                s.push(c);
                cells.push(s);
                if w == 2 {
                    cells.push(String::new());
                }
            }
        }
    }
    if !orphan.is_empty() {
        cells.push(orphan);
    }
    cells
}

/// Encode text for a terminal that has the bterm font.
///
/// Every Bangla cluster becomes private-use characters that occupy exactly
/// the cells the cluster takes under `widths`; everything else – other
/// scripts, escape sequences, tabs, line breaks – is copied through byte for
/// byte. The result has the same cell width as the input, which makes this
/// safe to use for padded or column-aligned output.
pub fn encode<W: Widths + ?Sized>(text: &str, widths: &W) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    encode_into(text, widths, &Shaper::default(), &mut Scratch::default(), &mut out);
    out
}

/// [`encode`] with caller-provided map and scratch space.
pub fn encode_into<W: Widths + ?Sized>(text: &str, widths: &W, shaper: &Shaper<'_>, scratch: &mut Scratch, out: &mut String) {
    let mut glyphs = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(is_bangla_start) {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let len = tail
            .find(|c: char| !(is_bangla_start(c) || c == ZWJ || c == ZWNJ))
            .unwrap_or(tail.len());
        let cells = layout(&tail[..len], widths);
        shaper.shape_row(&cells, scratch, &mut glyphs);
        for (cell, g) in cells.iter().zip(glyphs.iter()) {
            match g {
                CellGlyph::Keep => out.push_str(cell),
                CellGlyph::Glyph(c) => out.push(*c),
            }
        }
        rest = &tail[len..];
    }
    out.push_str(rest);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{is_bterm_char, BLANK};
    use crate::width::{str_width, WidthModel};

    fn cells_of(s: &str) -> usize {
        s.chars().map(|c| if is_bterm_char(c) { 1 } else { crate::width::generic_width(c) as usize }).sum()
    }

    #[test]
    fn width_is_preserved() {
        for model in [WidthModel::Narrow, WidthModel::Wide, WidthModel::Grapheme] {
            for text in ["আমার সোনার বাংলা", "git commit -m \"নতুন ফিচার\"", "স্ত্রী ক্ষ্মা ১২৩ ।", "日本語 ও বাংলা"] {
                let enc = encode(text, &model);
                assert_eq!(cells_of(&enc), str_width(&model, text), "{model:?} {text:?}");
                assert!(!enc.chars().any(crate::cluster::is_bengali), "{model:?} {text:?} -> {enc:?}");
            }
        }
    }

    #[test]
    fn ascii_is_untouched() {
        assert_eq!(encode("hello, world", &WidthModel::Narrow), "hello, world");
    }

    #[test]
    fn escapes_and_control_characters_pass_through() {
        let text = "\x1b[31mলাল\x1b[0m\tকালো\r\n";
        let enc = encode(text, &WidthModel::Narrow);
        assert!(enc.starts_with("\x1b[31m"));
        assert!(enc.contains("\x1b[0m\t"));
        assert!(enc.ends_with("\r\n"));
        assert_eq!(crate::decode(&enc), text);
    }

    #[test]
    fn unknown_conjunct_falls_back_to_visible_hasanta() {
        // Not a real conjunct, so not in the font; each consonant keeps its cell.
        let text = "ঝ্ঞ্ঢ";
        assert!(ClusterMap::embedded().lookup(text).is_none());
        let enc = encode(text, &WidthModel::Narrow);
        assert_eq!(enc.chars().count(), 3);
        assert!(enc.chars().all(|c| is_bterm_char(c) && c != MISSING), "{enc:?}");
    }

    #[test]
    fn doubled_vowel_sign_keeps_the_syllable() {
        let enc = encode("কাা", &WidthModel::Narrow);
        assert_eq!(enc.chars().count(), 1);
        assert_ne!(enc.chars().next(), Some(MISSING));
        // In the wide model the extra sign has its own cell and shows alone.
        let enc = encode("কাা", &WidthModel::Wide);
        assert_eq!(enc.chars().count(), 3);
        assert!(!enc.contains(MISSING));
    }

    #[test]
    fn spans_follow_clusters() {
        let cells = layout("কি ক্ষ", &WidthModel::Wide);
        assert_eq!(cells, ["ক", "ি", " ", "ক্", "ষ"]);
        let mut spans = Vec::new();
        Shaper::default().spans(&cells, &mut Scratch::default(), &mut spans);
        let got: Vec<(usize, usize, bool)> = spans.iter().map(|s| (s.start, s.end, s.bangla)).collect();
        assert_eq!(got, [(0, 2, true), (2, 3, false), (3, 5, true)]);
    }

    #[test]
    fn word_edges_do_not_pad_with_spaces() {
        // Whatever padding is needed must never be a real space.
        for model in [WidthModel::Narrow, WidthModel::Wide] {
            let enc = encode("প্রকল্প.txt", &model);
            assert!(!enc.contains(' '), "{enc:?}");
            let _ = BLANK;
        }
    }
}
