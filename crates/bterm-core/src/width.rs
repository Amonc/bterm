//! How many cells does a character take?
//!
//! There is no single answer for Bangla. Every program decides for itself
//! (usually by calling `wcwidth`), and the common answers disagree about
//! spacing marks such as া ি ী ে ো ং:
//!
//! | model      | marks        | conjunct `ক্ষ` | who                                        |
//! |------------|--------------|----------------|--------------------------------------------|
//! | `Narrow`   | all 0        | 2 cells        | macOS libc, vim, Python `wcwidth`          |
//! | `Wide`     | spacing = 1  | 2 cells        | glibc, musl, most Linux programs           |
//! | `Grapheme` | all 0        | 1 cell         | Neovim 0.11+, Ink, terminals in mode 2027  |
//!
//! A terminal only stays aligned with an application when both use the same
//! model, so the wrapper has to follow whatever the application believes. The
//! [`Widths`] trait lets a host plug in another answer (the `bterm` binary
//! uses the system `wcwidth` by default).

use unicode_width::UnicodeWidthChar;

use crate::cluster::{continues_cluster, is_bengali, is_mark, is_spacing_mark, ZWJ, ZWNJ};

/// The built-in width models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidthModel {
    /// Every Bangla mark is zero-width (macOS libc, vim).
    Narrow,
    /// Spacing marks take a cell (glibc).
    Wide,
    /// One cell per grapheme cluster (terminal mode 2027, Neovim 0.11+).
    Grapheme,
    /// One cell per character, marks included: how the Windows console
    /// (ConPTY) counts Bangla.
    Codepoint,
}

impl WidthModel {
    pub fn name(self) -> &'static str {
        match self {
            WidthModel::Narrow => "narrow",
            WidthModel::Wide => "wide",
            WidthModel::Grapheme => "grapheme",
            WidthModel::Codepoint => "codepoint",
        }
    }

    pub fn from_name(s: &str) -> Option<WidthModel> {
        match s {
            "narrow" | "mac" | "macos" | "vim" => Some(WidthModel::Narrow),
            "wide" | "glibc" | "linux" => Some(WidthModel::Wide),
            "grapheme" | "2027" | "nvim" => Some(WidthModel::Grapheme),
            "codepoint" | "windows" | "conpty" => Some(WidthModel::Codepoint),
            _ => None,
        }
    }
}

/// A source of character widths.
pub trait Widths {
    /// Cells taken by `c` on its own: 0, 1 or 2.
    fn char_width(&self, c: char) -> u8;

    /// When true, a consonant that continues a conjunct joins the previous
    /// cell instead of starting a new one.
    fn grapheme_clusters(&self) -> bool {
        false
    }
}

impl Widths for WidthModel {
    fn char_width(&self, c: char) -> u8 {
        if *self == WidthModel::Codepoint {
            // The console gives every printable character a cell of its own.
            return if is_bengali(c) { 1 } else { generic_width(c).max(u8::from(!c.is_control())) };
        }
        if is_bengali(c) {
            return if is_mark(c) {
                (*self == WidthModel::Wide && is_spacing_mark(c)) as u8
            } else {
                1
            };
        }
        generic_width(c)
    }

    fn grapheme_clusters(&self) -> bool {
        *self == WidthModel::Grapheme
    }
}

/// Width of a non-Bangla character (Unicode East Asian Width, UAX #11).
pub fn generic_width(c: char) -> u8 {
    if c == ZWJ || c == ZWNJ {
        return 0;
    }
    UnicodeWidthChar::width(c).unwrap_or(0).min(2) as u8
}

/// What printing a character does to the cell grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advance {
    /// The character joins the previous cell (it takes no room of its own).
    Append,
    /// The character starts a new cell of the given width (1 or 2).
    Cell(u8),
}

/// Decide where `c` goes, given the text already in the previous cell.
pub fn advance<W: Widths + ?Sized>(widths: &W, prev_cell: &str, c: char) -> Advance {
    let w = widths.char_width(c);
    if w == 0 {
        return Advance::Append;
    }
    if widths.grapheme_clusters() && !prev_cell.is_empty() && continues_cluster(prev_cell, c) {
        return Advance::Append;
    }
    Advance::Cell(w)
}

/// Cells taken by a whole string under a width model.
pub fn str_width<W: Widths + ?Sized>(widths: &W, text: &str) -> usize {
    let mut total = 0;
    let mut prev = String::new();
    for c in text.chars() {
        match advance(widths, &prev, c) {
            Advance::Append => prev.push(c),
            Advance::Cell(w) => {
                total += w as usize;
                prev.clear();
                prev.push(c);
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_disagree_as_documented() {
        assert_eq!(str_width(&WidthModel::Narrow, "বাংলা"), 2);
        assert_eq!(str_width(&WidthModel::Wide, "বাংলা"), 5);
        assert_eq!(str_width(&WidthModel::Grapheme, "বাংলা"), 2);
        assert_eq!(str_width(&WidthModel::Narrow, "ক্ষ"), 2);
        assert_eq!(str_width(&WidthModel::Wide, "ক্ষ"), 2);
        assert_eq!(str_width(&WidthModel::Grapheme, "ক্ষ"), 1);
        assert_eq!(str_width(&WidthModel::Grapheme, "স্ত্রী"), 1);
        assert_eq!(str_width(&WidthModel::Wide, "স্ত্রী"), 4);
        assert_eq!(str_width(&WidthModel::Codepoint, "স্ত্রী"), 6);
        assert_eq!(str_width(&WidthModel::Codepoint, "জ্যোৎস্না আমার"), 14);
        assert_eq!(str_width(&WidthModel::Codepoint, "ab日"), 4);
    }

    #[test]
    fn non_bangla() {
        assert_eq!(str_width(&WidthModel::Narrow, "abc"), 3);
        assert_eq!(str_width(&WidthModel::Narrow, "日本"), 4);
        assert_eq!(str_width(&WidthModel::Narrow, "e\u{301}"), 1);
    }
}
