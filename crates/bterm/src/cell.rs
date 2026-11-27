//! Screen cells: the text in one terminal cell and how it is styled.

use std::fmt;

/// A colour as set by SGR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

pub const BOLD: u16 = 1 << 0;
pub const DIM: u16 = 1 << 1;
pub const ITALIC: u16 = 1 << 2;
pub const BLINK: u16 = 1 << 3;
pub const REVERSE: u16 = 1 << 4;
pub const HIDDEN: u16 = 1 << 5;
pub const STRIKE: u16 = 1 << 6;
pub const OVERLINE: u16 = 1 << 7;

/// Everything SGR (and OSC 8) can attach to a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attrs {
    pub fg: Color,
    pub bg: Color,
    /// Underline colour (SGR 58).
    pub ul: Color,
    pub flags: u16,
    /// 0 none, 1 single, 2 double, 3 curly, 4 dotted, 5 dashed.
    pub underline: u8,
    /// Hyperlink id (index into the terminal's link table), 0 for none.
    pub link: u16,
}

impl Attrs {
    /// The attributes an erased cell keeps: only the background survives
    /// ("background colour erase").
    pub fn erased(&self) -> Attrs {
        Attrs { bg: self.bg, ..Attrs::default() }
    }
}

const INLINE: usize = 22;

/// The text of one cell: a base character plus any zero-width characters
/// attached to it. Short texts (virtually all of them) are stored inline.
#[derive(Clone, PartialEq, Eq)]
pub enum CellText {
    Inline(u8, [u8; INLINE]),
    Heap(Box<str>),
}

impl Default for CellText {
    fn default() -> Self {
        CellText::Inline(0, [0; INLINE])
    }
}

impl CellText {
    pub fn from_char(c: char) -> Self {
        let mut buf = [0u8; INLINE];
        let n = c.encode_utf8(&mut buf).len();
        CellText::Inline(n as u8, buf)
    }

    pub fn from_str(s: &str) -> Self {
        if s.len() <= INLINE {
            let mut buf = [0u8; INLINE];
            buf[..s.len()].copy_from_slice(s.as_bytes());
            CellText::Inline(s.len() as u8, buf)
        } else {
            CellText::Heap(s.into())
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            // Only ever filled from `char`/`str`, always at a char boundary.
            CellText::Inline(n, buf) => std::str::from_utf8(&buf[..*n as usize]).unwrap_or(""),
            CellText::Heap(s) => s,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, CellText::Inline(0, _))
    }

    pub fn push(&mut self, c: char) {
        match self {
            CellText::Inline(n, buf) => {
                let len = *n as usize;
                if len + c.len_utf8() <= INLINE {
                    *n += c.encode_utf8(&mut buf[len..]).len() as u8;
                } else {
                    let mut s = String::with_capacity(len + 8);
                    s.push_str(std::str::from_utf8(&buf[..len]).unwrap_or(""));
                    s.push(c);
                    *self = CellText::Heap(s.into_boxed_str());
                }
            }
            CellText::Heap(s) => {
                // Cap runaway combining sequences (malicious or broken input).
                if s.len() < 256 {
                    let mut t = String::from(std::mem::take(s));
                    t.push(c);
                    *s = t.into_boxed_str();
                }
            }
        }
    }
}

impl fmt::Debug for CellText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

/// How a cell relates to double-width characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wide {
    #[default]
    No,
    /// First half of a double-width character (holds the text).
    Lead,
    /// Second half (empty).
    Spacer,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    pub text: CellText,
    pub attrs: Attrs,
    pub wide: Wide,
}

impl Cell {
    pub fn blank(attrs: Attrs) -> Cell {
        Cell { text: CellText::default(), attrs: attrs.erased(), wide: Wide::No }
    }

    /// True for a cell that shows nothing and has no styling at all.
    pub fn is_default_blank(&self) -> bool {
        self.text.is_empty() && self.attrs == Attrs::default() && self.wide == Wide::No
    }
}

/// One line of the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// The line continues on the next row (it wrapped at the right margin).
    pub wrapped: bool,
    /// This row continues the previous one without the program knowing: its
    /// text needed more cells than the program counted (see `Term::grouping`).
    pub overflow: bool,
    /// The program itself wrapped here; a resize must not join the rows again.
    pub pinned: bool,
    /// Changed since the renderer last looked.
    pub dirty: bool,
}

impl Row {
    pub fn new(cols: usize) -> Row {
        Row { cells: vec![Cell::default(); cols], wrapped: false, overflow: false, pinned: false, dirty: true }
    }

    pub fn blank(cols: usize, attrs: Attrs) -> Row {
        Row { cells: vec![Cell::blank(attrs); cols], wrapped: false, overflow: false, pinned: false, dirty: true }
    }

    pub fn resize(&mut self, cols: usize) {
        if cols < self.cells.len() {
            self.cells.truncate(cols);
            // Never leave half of a double-width character at the edge.
            if let Some(last) = self.cells.last_mut() {
                if last.wide == Wide::Lead {
                    *last = Cell::blank(last.attrs);
                }
            }
        } else {
            self.cells.resize(cols, Cell::default());
        }
        self.dirty = true;
    }

    /// Number of cells up to and including the last one that is not blank.
    pub fn used(&self) -> usize {
        self.cells.iter().rposition(|c| !c.is_default_blank()).map_or(0, |p| p + 1)
    }

    /// The row's text with trailing blanks removed (blank cells become spaces).
    #[cfg(test)]
    pub fn text(&self) -> String {
        let mut s = String::new();
        for cell in &self.cells[..self.used()] {
            match cell.wide {
                Wide::Spacer => {}
                _ if cell.text.is_empty() => s.push(' '),
                _ => s.push_str(cell.text.as_str()),
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_text_inline_and_heap() {
        let mut t = CellText::from_char('ক');
        assert_eq!(t.as_str(), "ক");
        for _ in 0..12 {
            t.push('\u{09CD}');
        }
        assert_eq!(t.as_str().chars().count(), 13);
        assert!(matches!(t, CellText::Heap(_)));
        assert!(CellText::default().is_empty());
        assert_eq!(CellText::from_str("ab").as_str(), "ab");
    }

    #[test]
    fn row_text_trims() {
        let mut r = Row::new(6);
        r.cells[1].text = CellText::from_char('a');
        r.cells[3].text = CellText::from_char('b');
        assert_eq!(r.text(), " a b");
        assert_eq!(r.used(), 4);
    }

    #[test]
    fn sizes_stay_small() {
        assert!(std::mem::size_of::<Cell>() <= 56, "{}", std::mem::size_of::<Cell>());
    }
}
