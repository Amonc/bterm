//! # bterm-core
//!
//! Correct Bangla in any terminal, without asking the terminal to shape it.
//!
//! Terminals draw one glyph per cell and most of them cannot shape Bangla:
//! conjuncts fall apart, vowel signs land on the wrong side, columns drift.
//! bterm sidesteps the problem. A companion font, *Bangla Terminal Mono*,
//! contains every Bangla cluster already shaped and cut into cell-wide
//! slices at private-use code points. This crate maps Unicode text to those
//! code points:
//!
//! ```
//! use bterm_core::{encode, decode, WidthModel};
//!
//! let shown = encode("বাংলা", &WidthModel::Wide);
//! // Five cells in, five single-cell glyphs out: columns cannot drift.
//! assert_eq!(shown.chars().count(), 5);
//! assert_eq!(decode(&shown), "বাংলা");
//! ```
//!
//! * [`cluster`] – orthographic cluster segmentation (Unicode 15.1 rules).
//! * [`width`] – the width models programs actually use, and why they differ.
//! * [`encode`](mod@encode) – rows of cells → glyphs; [`encode()`] for plain strings.
//! * [`decode`](mod@decode) – glyphs → Unicode, for copy and paste.
//! * [`map`] – the code point assignments shared with the font.
//!
//! The crate has no native dependencies and does no shaping at run time: all
//! shaping happened when the font was generated.

pub mod cluster;
pub mod decode;
pub mod encode;
pub mod map;
pub mod width;

pub use decode::decode;
pub use encode::{encode, CellGlyph, Scratch, Shaper, Span};
pub use map::{is_bterm_char, ClusterMap, Entry};
pub use width::{str_width, Advance, WidthModel, Widths};
