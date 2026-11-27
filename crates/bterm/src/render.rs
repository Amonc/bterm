//! Draws the emulated screen on the real terminal.
//!
//! The renderer keeps a copy of what the real terminal currently shows (the
//! *front* buffer) and, for every frame, writes only the cells that differ.
//! Bangla clusters are replaced by their private-use glyphs on the way out,
//! so the real terminal only ever sees one simple glyph per cell.
//!
//! On the primary screen bTerm does not take the terminal over the way tmux
//! does: when a line scrolls off the top of the emulated screen, the real
//! terminal is scrolled by one line as well, so the line lands in its native
//! scrollback and the user's usual scrolling and search keep working.

use std::io::Write;

use bterm_core::{is_bterm_char, CellGlyph, Scratch, Shaper};

use crate::cell::{Attrs, CellText, Color, Row, Wide};
use crate::cell::{BLINK, BOLD, DIM, HIDDEN, ITALIC, OVERLINE, REVERSE, STRIKE};
use crate::term::{ScrolledOut, Term};

/// How Bangla is put on the real terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    /// Pre-shaped glyphs from the Bangla Terminal Mono font (works everywhere).
    Font,
    /// Send the Unicode text as it is and only keep the columns in place
    /// (for terminals that shape Bangla well on their own).
    Passthrough,
}

impl RenderMode {
    pub fn name(self) -> &'static str {
        match self {
            RenderMode::Font => "font",
            RenderMode::Passthrough => "passthrough",
        }
    }
}

/// What one cell of the real terminal shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Shown {
    text: CellText,
    attrs: Attrs,
    wide: Wide,
}

impl Shown {
    fn is_default_blank(&self) -> bool {
        self.text.is_empty() && self.attrs == Attrs::default() && self.wide == Wide::No
    }
}

/// Where the application's cursor should be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorView {
    pub x: usize,
    pub y: usize,
    pub visible: bool,
}

pub struct Renderer {
    rows: usize,
    cols: usize,
    front: Vec<Vec<Shown>>,
    /// False when the real screen's content is unknown (start-up, resize).
    front_valid: bool,
    /// Rows we drew something else over (a notice): repaint them on the next
    /// frame even if the application has not touched them.
    repaint: Vec<bool>,
    /// Scroll the real screen into scrollback before the next full repaint.
    save_screen: bool,
    /// Rows of the real screen that still show what was there before bterm
    /// started. They are left alone (so they scroll into scrollback as they
    /// are) until the application draws on them.
    stale: Vec<bool>,
    /// The primary screen's front buffer while the alternate screen is up.
    saved_front: Option<(Vec<Vec<Shown>>, Vec<bool>)>,
    outer_alt: bool,
    /// Real cursor position if known for certain.
    cur: Option<(usize, usize)>,
    /// SGR state of the real terminal if known.
    attrs: Option<Attrs>,
    link: u16,
    cursor_shown: bool,
    pub mode: RenderMode,
    /// Put the cursor at the start of the cluster it is inside of.
    pub snap_cursor: bool,
    shaper: Shaper<'static>,
    scratch: Scratch,
    glyphs: Vec<CellGlyph>,
    buf: Vec<u8>,
}

impl Renderer {
    pub fn new(rows: usize, cols: usize, mode: RenderMode) -> Renderer {
        Renderer {
            rows,
            cols,
            front: blank_front(rows, cols),
            front_valid: false,
            stale: vec![false; rows],
            repaint: vec![false; rows],
            save_screen: false,
            saved_front: None,
            outer_alt: false,
            cur: None,
            attrs: None,
            link: 0,
            cursor_shown: true,
            mode,
            snap_cursor: true,
            shaper: Shaper::default(),
            scratch: Scratch::default(),
            glyphs: Vec::new(),
            buf: Vec::new(),
        }
    }

    /// Tell the renderer the real screen is already blank with the cursor at
    /// home (bTerm just scrolled the old content away).
    pub fn assume_blank(&mut self) {
        self.front = blank_front(self.rows, self.cols);
        self.stale = vec![false; self.rows];
        self.front_valid = true;
        self.cur = Some((0, 0));
    }

    /// Start in the middle of a used screen: rows above `start` hold earlier
    /// output that must stay, rows from `start` down are blank.
    pub fn assume_inline(&mut self, start: usize) {
        self.front = blank_front(self.rows, self.cols);
        self.stale = (0..self.rows).map(|y| y < start).collect();
        self.front_valid = true;
        self.cur = None;
    }

    /// The real terminal changed size: nothing we knew about it holds.
    pub fn resize(&mut self, rows: usize, cols: usize) {
        // Text that was on screen before bTerm started is not ours to redraw:
        // push it into the real terminal's scrollback instead of erasing it.
        if self.stale.iter().any(|&s| s) && !self.outer_alt {
            self.save_screen = true;
        }
        self.rows = rows;
        self.cols = cols;
        self.invalidate();
    }

    /// The overlay (copy mode) ended; `render` goes back to the terminal's screen.
    pub fn overlay_closed(&mut self, term: &mut Term) {
        term.damage_all = true;
    }

    /// Forget what the real terminal shows; the next frame repaints it all.
    pub fn invalidate(&mut self) {
        self.front = blank_front(self.rows, self.cols);
        self.stale = vec![false; self.rows];
        self.front_valid = false;
        self.saved_front = None;
        self.cur = None;
        self.attrs = None;
    }

    /// Forget one row (something else was drawn over it).
    pub fn invalidate_row(&mut self, y: usize) {
        if self.repaint.len() != self.rows {
            self.repaint = vec![false; self.rows];
        }
        if let Some(flag) = self.repaint.get_mut(y) {
            *flag = true;
        }
        if let Some(row) = self.front.get_mut(y) {
            for cell in row.iter_mut() {
                *cell = Shown { text: CellText::from_char('\u{1}'), ..Shown::default() };
            }
        }
        self.cur = None;
        self.attrs = None;
    }


    /// The text the renderer believes each real cell shows (for tests).
    #[cfg(test)]
    fn expected_screen(&self) -> Vec<Vec<String>> {
        self.front.iter().map(|row| row.iter().map(|c| c.text.as_str().to_owned()).collect()).collect()
    }

    // ------------------------------------------------------------------
    // frame

    /// Bring the real terminal up to date with `term`.
    ///
    /// `overlay` renders another set of rows instead of the terminal's own
    /// screen (copy mode); it always uses the alternate screen so that the
    /// primary screen and its scrollback are left alone.
    pub fn render(&mut self, term: &mut Term, overlay: Option<(&[Row], CursorView)>, out: &mut Vec<u8>) {
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();

        // 1. Which screen should the real terminal be on?
        let want_alt = term.on_alt() || overlay.is_some();
        if want_alt != self.outer_alt {
            self.reset_pen(&mut buf);
            if want_alt {
                // The primary front is only worth keeping if it is accurate.
                let stale = std::mem::replace(&mut self.stale, vec![false; self.rows]);
                let front = std::mem::replace(&mut self.front, blank_front(self.rows, self.cols));
                self.saved_front = self.front_valid.then_some((front, stale));
                buf.extend_from_slice(b"\x1b[?1049h\x1b[H\x1b[2J");
                self.front_valid = true;
                self.cur = Some((0, 0));
            } else {
                buf.extend_from_slice(b"\x1b[?1049l");
                match self.saved_front.take() {
                    Some((front, stale)) => {
                        self.front = front;
                        self.stale = stale;
                        self.front_valid = true;
                    }
                    None => self.front_valid = false,
                }
                self.cur = None;
            }
            self.outer_alt = want_alt;
        }

        // 2. Unknown screen content: start from a clean slate.
        if !self.front_valid {
            self.reset_pen(&mut buf);
            if std::mem::take(&mut self.save_screen) {
                let _ = write!(buf, "\x1b[{};1H", self.rows);
                buf.extend(std::iter::repeat_n(b'\n', self.rows));
            }
            buf.extend_from_slice(b"\x1b[H\x1b[J");
            self.front = blank_front(self.rows, self.cols);
            self.stale = vec![false; self.rows];
            self.front_valid = true;
            self.cur = Some((0, 0));
        }

        let all = std::mem::take(&mut term.damage_all) || overlay.is_some();

        match overlay {
            Some((rows, _)) => {
                for (y, row) in rows.iter().enumerate().take(self.rows) {
                    self.diff_row(y, row, term, &mut buf);
                }
            }
            None => {
                // 3. Lines that left the top of the screen since the last frame.
                let scrolled = std::mem::take(&mut term.scrolled_out);
                for event in &scrolled {
                    if let ScrolledOut::Line(row) = event {
                        // The real terminal is about to push its top row into
                        // scrollback: make sure it is the right text. A row
                        // that still shows earlier output and was never drawn
                        // on goes up exactly as it is.
                        if !self.outer_alt && !(self.stale[0] && !row.dirty) {
                            self.claim_row(0);
                            self.diff_row(0, row, term, &mut buf);
                        }
                    }
                    self.scroll_real_screen(&mut buf);
                }

                // 4. Everything that changed on the screen itself.
                for y in 0..self.rows.min(term.rows()) {
                    let forced = self.repaint.get(y).copied().unwrap_or(false);
                    if !(all || forced || term.screen()[y].dirty) {
                        continue;
                    }
                    if forced {
                        self.repaint[y] = false;
                    }
                    self.claim_row(y);
                    let row = &term.screen()[y];
                    self.diff_row(y, row, term, &mut buf);
                }
                for row in term.screen_mut().iter_mut() {
                    row.dirty = false;
                }
            }
        }

        // 5. The cursor.
        let cursor = match overlay {
            Some((_, c)) => c,
            None => self.cursor_view(term),
        };
        let painted = !buf.is_empty();
        let mut tail = Vec::new();
        if cursor.visible {
            let target = (cursor.x.min(self.cols.saturating_sub(1)), cursor.y.min(self.rows.saturating_sub(1)));
            if self.cur != Some(target) {
                self.move_to(target.0, target.1, &mut tail);
            }
        }
        let show = cursor.visible;
        if painted && self.cursor_shown {
            // Hide the cursor while cells are being rewritten.
            out.extend_from_slice(b"\x1b[?25l");
            self.cursor_shown = false;
        }
        if painted || !tail.is_empty() {
            out.extend_from_slice(b"\x1b[?2026h");
            out.extend_from_slice(&buf);
            out.extend_from_slice(&tail);
            if show != self.cursor_shown {
                out.extend_from_slice(if show { b"\x1b[?25h" } else { b"\x1b[?25l" });
                self.cursor_shown = show;
            }
            out.extend_from_slice(b"\x1b[?2026l");
        } else if show != self.cursor_shown {
            out.extend_from_slice(if show { b"\x1b[?25h" } else { b"\x1b[?25l" });
            self.cursor_shown = show;
        }
        self.buf = buf;
    }

    /// The application is drawing on row `y`: if the real row still shows
    /// earlier output, forget our assumption that it is blank so that the
    /// whole row gets repainted.
    fn claim_row(&mut self, y: usize) {
        if self.stale.get(y).copied().unwrap_or(false) {
            self.stale[y] = false;
            self.invalidate_row(y);
        }
    }

    /// Where to show the application's cursor.
    fn cursor_view(&mut self, term: &Term) -> CursorView {
        let (mut x, y) = (term.cursor.x, term.cursor.y);
        if self.snap_cursor && self.mode == RenderMode::Font && x > 0 && y < term.rows() {
            // A cursor in the middle of a cluster would sit inside a glyph;
            // show it at the cluster's first cell instead.
            let row = &term.screen()[y];
            let lo = x.saturating_sub(16);
            let hi = (x + 1).min(row.cells.len());
            let cells: Vec<&str> = row.cells[lo..hi].iter().map(|c| c.text.as_str()).collect();
            let mut spans = Vec::new();
            self.shaper.spans(&cells, &mut self.scratch, &mut spans);
            if let Some(s) = spans.iter().find(|s| s.bangla && s.start + lo < x && x < s.end + lo) {
                // Only trust a span that starts inside the window (not one
                // cut off by it).
                if s.start > 0 || lo == 0 {
                    x = s.start + lo;
                }
            }
        }
        CursorView { x, y, visible: term.modes.cursor_visible }
    }

    /// Scroll the real terminal up one line (its top row goes to scrollback).
    fn scroll_real_screen(&mut self, buf: &mut Vec<u8>) {
        if self.rows == 0 {
            return;
        }
        // A new line takes the current background on many terminals.
        if self.attrs != Some(Attrs::default()) {
            self.reset_pen(buf);
        }
        self.move_to(0, self.rows - 1, buf);
        buf.push(b'\n');
        self.front.rotate_left(1);
        self.stale.rotate_left(1);
        let last = self.rows - 1;
        self.stale[last] = false;
        for cell in self.front[last].iter_mut() {
            *cell = Shown::default();
        }
    }

    // ------------------------------------------------------------------
    // rows

    /// What the real terminal should show for `row`.
    fn display(&mut self, row: &Row) -> Vec<Shown> {
        let mut shown: Vec<Shown> = Vec::with_capacity(self.cols);
        let has_bangla = self.mode == RenderMode::Font
            && row.cells.iter().any(|c| c.text.as_str().chars().next().is_some_and(bterm_core::cluster::is_bangla_start));
        if has_bangla {
            let cells: Vec<&str> = row.cells.iter().map(|c| c.text.as_str()).collect();
            let mut glyphs = std::mem::take(&mut self.glyphs);
            self.shaper.shape_row(&cells, &mut self.scratch, &mut glyphs);
            for (cell, g) in row.cells.iter().zip(glyphs.iter()) {
                let text = match g {
                    CellGlyph::Keep => cell.text.clone(),
                    CellGlyph::Glyph(c) => CellText::from_char(*c),
                };
                shown.push(Shown { text, attrs: cell.attrs, wide: cell.wide });
            }
            self.glyphs = glyphs;
        } else {
            shown.extend(row.cells.iter().map(|c| Shown { text: c.text.clone(), attrs: c.attrs, wide: c.wide }));
        }
        shown.resize(self.cols, Shown::default());
        shown
    }

    fn diff_row(&mut self, y: usize, row: &Row, term: &Term, buf: &mut Vec<u8>) {
        if y >= self.rows {
            return;
        }
        let back = self.display(row);
        let front = std::mem::take(&mut self.front[y]);
        let n = self.cols;
        // Everything from `tail` on is plain blank: one erase instead of spaces.
        let tail = back.iter().rposition(|c| !c.is_default_blank()).map_or(0, |p| p + 1);
        let front_tail_dirty = front[tail..].iter().any(|c| !c.is_default_blank());

        let mut x = 0;
        while x < tail {
            if back[x] == front[x] {
                x += 1;
                continue;
            }
            let mut start = x;
            if back[start].wide == Wide::Spacer && start > 0 {
                start -= 1;
            }
            // Extend over further changes, bridging short unchanged gaps
            // (rewriting three cells is cheaper than a cursor move).
            let mut end = x + 1;
            let mut i = x + 1;
            let mut gap = 0;
            while i < tail && gap <= 3 {
                if back[i] != front[i] {
                    end = i + 1;
                    gap = 0;
                } else {
                    gap += 1;
                }
                i += 1;
            }
            if end < n && back[end].wide == Wide::Spacer {
                end += 1;
            }
            self.paint(y, start, &back[start..end], term, buf);
            x = end;
        }
        if front_tail_dirty {
            self.move_to(tail, y, buf);
            self.set_pen(Attrs::default(), term, buf);
            buf.extend_from_slice(b"\x1b[K");
        }
        self.front[y] = back;
    }

    fn paint(&mut self, y: usize, x0: usize, cells: &[Shown], term: &Term, buf: &mut Vec<u8>) {
        self.move_to(x0, y, buf);
        let mut x = x0;
        for cell in cells {
            if cell.wide == Wide::Spacer {
                continue;
            }
            if self.cur != Some((x, y)) {
                self.move_to(x, y, buf);
            }
            self.set_pen(cell.attrs, term, buf);
            let text = cell.text.as_str();
            let width = if cell.wide == Wide::Lead { 2 } else { 1 };
            if text.is_empty() {
                buf.push(b' ');
            } else {
                buf.extend_from_slice(text.as_bytes());
            }
            x += width;
            // Only keep trusting the cursor position after text every terminal
            // measures the same way, and never across the right margin.
            self.cur = if x < self.cols && (text.is_empty() || position_is_certain(text)) { Some((x, y)) } else { None };
        }
    }

    // ------------------------------------------------------------------
    // real-terminal state

    fn move_to(&mut self, x: usize, y: usize, buf: &mut Vec<u8>) {
        if self.cur == Some((x, y)) {
            return;
        }
        match self.cur {
            Some((_, cy)) if cy == y && x == 0 => buf.push(b'\r'),
            _ => {
                let _ = write!(buf, "\x1b[{};{}H", y + 1, x + 1);
            }
        }
        self.cur = Some((x, y));
    }

    fn reset_pen(&mut self, buf: &mut Vec<u8>) {
        if self.link != 0 {
            buf.extend_from_slice(b"\x1b]8;;\x1b\\");
            self.link = 0;
        }
        buf.extend_from_slice(b"\x1b[m");
        self.attrs = Some(Attrs::default());
    }

    fn set_pen(&mut self, attrs: Attrs, term: &Term, buf: &mut Vec<u8>) {
        if attrs.link != self.link {
            if attrs.link == 0 {
                buf.extend_from_slice(b"\x1b]8;;\x1b\\");
            } else {
                let _ = write!(buf, "\x1b]8;{}\x1b\\", term.link(attrs.link));
            }
            self.link = attrs.link;
        }
        let wanted = Attrs { link: 0, ..attrs };
        if self.attrs == Some(wanted) {
            return;
        }
        buf.extend_from_slice(b"\x1b[0");
        let f = wanted.flags;
        for (bit, code) in [(BOLD, 1), (DIM, 2), (ITALIC, 3), (BLINK, 5), (REVERSE, 7), (HIDDEN, 8), (STRIKE, 9), (OVERLINE, 53)] {
            if f & bit != 0 {
                let _ = write!(buf, ";{code}");
            }
        }
        match wanted.underline {
            0 => {}
            1 => buf.extend_from_slice(b";4"),
            2 => buf.extend_from_slice(b";21"),
            n => {
                let _ = write!(buf, ";4:{n}");
            }
        }
        color(buf, wanted.fg, 30, 90, 38);
        color(buf, wanted.bg, 40, 100, 48);
        match wanted.ul {
            Color::Default => {}
            Color::Indexed(i) => {
                let _ = write!(buf, ";58:5:{i}");
            }
            Color::Rgb(r, g, b) => {
                let _ = write!(buf, ";58:2::{r}:{g}:{b}");
            }
        }
        buf.push(b'm');
        self.attrs = Some(wanted);
    }

    /// Draw a one-line message over the bottom row (it is repainted with the
    /// real content on the next frame that touches it).
    pub fn flash(&mut self, message: &str, out: &mut Vec<u8>) {
        if self.rows == 0 {
            return;
        }
        let y = self.rows - 1;
        // Two cells of padding, and never reach the last column: writing there
        // could wrap and scroll the real screen.
        let text: String = message.chars().take(self.cols.saturating_sub(3)).collect();
        // Save and restore the cursor and pen, so the screen can keep being
        // drawn (and typed into) while the notice is up.
        let _ = write!(out, "\x1b7\x1b[{};1H\x1b[0;7m {text} \x1b[m\x1b[K\x1b8", y + 1);
        self.invalidate_row(y);
    }

    /// Leave the real terminal in a clean state when bTerm exits.
    pub fn finish(&mut self, term: &Term, out: &mut Vec<u8>) {
        let mut buf = Vec::new();
        self.reset_pen(&mut buf);
        if self.outer_alt {
            buf.extend_from_slice(b"\x1b[?1049l");
            self.outer_alt = false;
        }
        buf.extend_from_slice(b"\x1b[?2026l\x1b[?25h");
        // Put the shell prompt below whatever is left on the screen.
        let last_used = term_primary_last_used(term).max(term.cursor.y);
        let y = last_used.min(self.rows.saturating_sub(1));
        let _ = write!(buf, "\x1b[{};1H", y + 1);
        if !term.on_alt() && (term.cursor.x > 0 || term.screen()[y].used() > 0) {
            buf.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(&buf);
        self.cursor_shown = true;
        self.cur = None;
    }
}

fn term_primary_last_used(term: &Term) -> usize {
    if term.on_alt() {
        return 0;
    }
    term.screen().iter().rposition(|r| r.used() > 0).unwrap_or(0)
}

fn blank_front(rows: usize, cols: usize) -> Vec<Vec<Shown>> {
    vec![vec![Shown::default(); cols]; rows]
}

fn color(buf: &mut Vec<u8>, c: Color, base: u16, bright: u16, extended: u16) {
    match c {
        Color::Default => {}
        Color::Indexed(i @ 0..=7) => {
            let _ = write!(buf, ";{}", base + i as u16);
        }
        Color::Indexed(i @ 8..=15) => {
            let _ = write!(buf, ";{}", bright + i as u16 - 8);
        }
        Color::Indexed(i) => {
            let _ = write!(buf, ";{extended};5;{i}");
        }
        Color::Rgb(r, g, b) => {
            let _ = write!(buf, ";{extended};2;{r};{g};{b}");
        }
    }
}

/// Will every terminal advance the cursor by exactly the cell's width after
/// drawing this text? True for single characters whose width is not in
/// dispute: ASCII, our own glyphs, box drawing, and CJK.
fn position_is_certain(text: &str) -> bool {
    let mut it = text.chars();
    let (Some(c), None) = (it.next(), it.next()) else {
        return false;
    };
    c.is_ascii()
        || is_bterm_char(c)
        || ('\u{2500}'..='\u{259F}').contains(&c)
        || ('\u{3000}'..='\u{9FFF}').contains(&c)
        || ('\u{AC00}'..='\u{D7A3}').contains(&c)
        || ('\u{FF01}'..='\u{FF60}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syswidth::WidthPolicy;
    use bterm_core::WidthModel;

    /// A tiny "real terminal": enough of a VT to check what the renderer
    /// writes (the emulator under test doubles as the reference here).
    fn replay(rows: usize, cols: usize, bytes: &[u8]) -> Vec<String> {
        let mut t = Term::new(rows, cols, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        let mut p = vte::Parser::new();
        p.advance(&mut t, bytes);
        t.screen().iter().map(Row::text).collect()
    }

    fn run(rows: usize, cols: usize, model: WidthModel, chunks: &[&str]) -> (Vec<String>, Vec<String>, Vec<u8>) {
        let mut term = Term::new(rows, cols, WidthPolicy::Fixed(model), 100);
        let mut parser = vte::Parser::new();
        let mut r = Renderer::new(rows, cols, RenderMode::Font);
        r.assume_blank();
        let mut all = Vec::new();
        for chunk in chunks {
            parser.advance(&mut term, chunk.as_bytes());
            r.render(&mut term, None, &mut all);
        }
        let inner: Vec<String> = term.screen().iter().map(Row::text).collect();
        (inner, replay(rows, cols, &all), all)
    }

    #[test]
    fn ascii_screen_is_reproduced() {
        let (inner, outer, _) = run(4, 12, WidthModel::Narrow, &["hello\r\n", "world \x1b[1mbold\x1b[0m\r\n", "\x1b[1;3Hxx"]);
        assert_eq!(inner, outer);
        assert_eq!(outer[0], "hexxo");
    }

    #[test]
    fn scrolling_reaches_native_scrollback() {
        let mut term = Term::new(3, 10, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        let mut parser = vte::Parser::new();
        let mut r = Renderer::new(3, 10, RenderMode::Font);
        r.assume_blank();
        let mut all = Vec::new();
        // One burst that scrolls more than a screenful between frames.
        parser.advance(&mut term, b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7");
        r.render(&mut term, None, &mut all);

        let mut outer = Term::new(3, 10, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        vte::Parser::new().advance(&mut outer, &all);
        let screen: Vec<String> = outer.screen().iter().map(Row::text).collect();
        assert_eq!(screen, ["5", "6", "7"]);
        let history: Vec<String> = outer.history().iter().map(|h| h.to_row(10).text()).collect();
        assert_eq!(history, ["1", "2", "3", "4"], "every line must pass through the real scrollback");
    }

    #[test]
    fn bangla_becomes_single_cell_glyphs() {
        let (_, outer, bytes) = run(2, 20, WidthModel::Wide, &["বাংলা ok"]);
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.chars().any(bterm_core::cluster::is_bengali));
        // 5 cells of Bangla, a space, "ok"
        assert_eq!(outer[0].chars().count(), 8);
        assert!(outer[0].ends_with(" ok"));
        assert_eq!(bterm_core::decode(&outer[0]), "বাংলা ok");
    }

    #[test]
    fn cluster_completed_later_is_repainted() {
        // The conjunct arrives in pieces across frames, as when typing.
        let (_, outer, _) = run(1, 10, WidthModel::Narrow, &["ক", "\u{09CD}", "ষ"]);
        assert_eq!(bterm_core::decode(&outer[0]), "ক্ষ");
        let (_, once, _) = run(1, 10, WidthModel::Narrow, &["ক্ষ"]);
        assert_eq!(outer, once);
    }

    #[test]
    fn alternate_screen_restores_primary() {
        let (inner, outer, bytes) = run(3, 10, WidthModel::Narrow, &["one\r\ntwo", "\x1b[?1049h\x1b[Halt", "\x1b[?1049l", "!"]);
        assert_eq!(inner, ["one", "two!", ""]);
        assert_eq!(outer, inner);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("\x1b[?1049h") && s.contains("\x1b[?1049l"));
    }

    #[test]
    fn passthrough_mode_keeps_unicode() {
        let mut term = Term::new(1, 10, WidthPolicy::Fixed(WidthModel::Narrow), 0);
        let mut r = Renderer::new(1, 10, RenderMode::Passthrough);
        r.assume_blank();
        let mut out = Vec::new();
        vte::Parser::new().advance(&mut term, "কি a".as_bytes());
        r.render(&mut term, None, &mut out);
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("কি"));
        // The column after the cluster is addressed explicitly.
        assert!(s.contains("\x1b[1;2H"), "{s:?}");
    }

    #[test]
    fn cursor_snaps_to_cluster_start() {
        let mut term = Term::new(1, 10, WidthPolicy::Fixed(WidthModel::Wide), 0);
        let mut r = Renderer::new(1, 10, RenderMode::Font);
        r.assume_blank();
        let mut out = Vec::new();
        // কি is two cells in the wide model; put the cursor on the second.
        vte::Parser::new().advance(&mut term, "কি\x1b[1;2H".as_bytes());
        assert_eq!(term.cursor.x, 1);
        r.render(&mut term, None, &mut out);
        assert_eq!(r.cur, Some((0, 0)));
    }

    #[test]
    fn inline_start_leaves_earlier_output_alone() {
        // The real screen already shows two lines; bTerm starts on row 2.
        let mut outer = Term::new(4, 10, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        let mut outer_parser = vte::Parser::new();
        outer_parser.advance(&mut outer, b"old1\r\nold2\r\n");

        let mut term = Term::new(4, 10, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        term.start_at(2);
        let mut r = Renderer::new(4, 10, RenderMode::Font);
        r.assume_inline(2);
        let mut parser = vte::Parser::new();
        let mut step = |input: &[u8], term: &mut Term, r: &mut Renderer, outer: &mut Term| {
            let mut out = Vec::new();
            parser.advance(term, input);
            r.render(term, None, &mut out);
            outer_parser.advance(outer, &out);
        };
        step(b"new1\r\nnew2", &mut term, &mut r, &mut outer);
        let screen: Vec<String> = outer.screen().iter().map(Row::text).collect();
        assert_eq!(screen, ["old1", "old2", "new1", "new2"]);

        // Scrolling pushes the old lines into the real scrollback untouched.
        step(b"\r\nnew3\r\nnew4", &mut term, &mut r, &mut outer);
        let screen: Vec<String> = outer.screen().iter().map(Row::text).collect();
        assert_eq!(screen, ["new1", "new2", "new3", "new4"]);
        let history: Vec<String> = outer.history().iter().map(|h| h.to_row(10).text()).collect();
        assert_eq!(history, ["old1", "old2"]);

        // Clearing the screen erases old output that is still visible.
        let mut outer2 = Term::new(4, 10, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        let mut p2 = vte::Parser::new();
        p2.advance(&mut outer2, b"old1\r\nold2\r\n");
        let mut term2 = Term::new(4, 10, WidthPolicy::Fixed(WidthModel::Narrow), 100);
        term2.start_at(2);
        let mut r2 = Renderer::new(4, 10, RenderMode::Font);
        r2.assume_inline(2);
        let mut out = Vec::new();
        vte::Parser::new().advance(&mut term2, b"\x1b[H\x1b[2Jfresh");
        r2.render(&mut term2, None, &mut out);
        p2.advance(&mut outer2, &out);
        let screen: Vec<String> = outer2.screen().iter().map(Row::text).collect();
        assert_eq!(screen, ["fresh", "", "", ""]);
    }

    /// Small deterministic generator, so a failure can be replayed by seed.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.below(items.len() as u64) as usize]
        }
    }

    fn random_chunk(rng: &mut Rng) -> String {
        const TEXT: &[&str] = &[
            "a", "Z", " ", "~", "ক", "ষ", "র", "য", "অ", "\u{09CD}", "\u{09BE}", "\u{09BF}", "\u{09C1}", "\u{0982}", "\u{09BC}",
            "\u{200D}", "\u{200C}", "日", "本", "é", "e\u{301}", "😀", "।", "১", "\u{100010}", "─",
        ];
        const CTRL: &[&str] = &["\r", "\n", "\r\n", "\t", "\x08", "\x07", "\x0e", "\x0f", "\x1b7", "\x1b8", "\x1bM", "\x1bD", "\x1bE", "\x1bc", "\x1b(0", "\x1b(B", "\x1b#8", "\x1bH"];
        const FINALS: &[&str] = &["A", "B", "C", "D", "E", "F", "G", "H", "J", "K", "L", "M", "P", "@", "X", "S", "T", "b", "d", "f", "g", "m", "r", "s", "u", "n", "c", "I", "Z", "h", "l", "t", "q", "p"];
        const PRIVATE: &[&str] = &["1", "6", "7", "25", "47", "1047", "1048", "1049", "1000", "2004", "2026", "2027", "4", "20"];
        let mut s = String::new();
        for _ in 0..rng.below(40) + 1 {
            match rng.below(10) {
                0..=4 => {
                    for _ in 0..rng.below(12) + 1 {
                        s.push_str(rng.pick(TEXT));
                    }
                }
                5 => s.push_str(rng.pick(CTRL)),
                6 => {
                    s.push_str("\x1b[?");
                    s.push_str(rng.pick(PRIVATE));
                    s.push_str(if rng.below(2) == 0 { "h" } else { "l" });
                }
                7 => {
                    s.push_str("\x1b]");
                    s.push_str(rng.pick(&["0;title", "8;;http://x", "8;;", "52;c;aGk=", "133;A", "4;1;?"]));
                    s.push_str(if rng.below(2) == 0 { "\x07" } else { "\x1b\\" });
                }
                _ => {
                    s.push_str("\x1b[");
                    for i in 0..rng.below(4) {
                        if i > 0 {
                            s.push(if rng.below(6) == 0 { ':' } else { ';' });
                        }
                        if rng.below(5) != 0 {
                            let limit = if rng.below(4) == 0 { 70000 } else { 60 };
                            s.push_str(&rng.below(limit).to_string());
                        }
                    }
                    if rng.below(8) == 0 {
                        s.push_str(rng.pick(&[" ", "!", "$", ">", "?"]));
                    }
                    s.push_str(rng.pick(FINALS));
                }
            }
        }
        s
    }

    /// Random input, random sizes: nothing may panic, and after every frame
    /// the real terminal must show exactly what the emulator holds.
    #[test]
    fn random_sessions_never_panic_and_stay_in_sync() {
        for seed in 1..=200u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let (mut rows, mut cols) = (rng.below(12) as usize + 1, rng.below(40) as usize + 1);
            let model = [WidthModel::Narrow, WidthModel::Wide, WidthModel::Grapheme][rng.below(3) as usize];
            let mut term = Term::new(rows, cols, WidthPolicy::Fixed(model), 50);
            // Half of the wide sessions are a shell that counts narrow: cursor
            // translation, overflow rows and all.
            if model == WidthModel::Wide && seed % 2 == 0 {
                term.set_positions(Some(WidthModel::Narrow));
            }
            let mut parser = vte::Parser::new();
            let mut r = Renderer::new(rows, cols, RenderMode::Font);
            // The stand-in for the real terminal sees glyphs and plain text only.
            let mut outer = Term::new(rows, cols, WidthPolicy::Fixed(WidthModel::Narrow), 0);
            let mut outer_parser = vte::Parser::new();
            for step in 0..60 {
                let chunk = random_chunk(&mut rng);
                // Byte by byte, so a broken invariant points at the sequence
                // that broke it.
                for (i, b) in chunk.as_bytes().iter().enumerate() {
                    parser.advance(&mut term, std::slice::from_ref(b));
                    if let Err(e) = term.check_invariants() {
                        let upto = String::from_utf8_lossy(&chunk.as_bytes()[..=i]).into_owned();
                        let tail: String = upto.chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
                        panic!("seed {seed} step {step} {rows}x{cols} {model:?}: {e}\n  after ...{tail:?}");
                    }
                }
                if rng.below(15) == 0 {
                    rows = rng.below(12) as usize + 1;
                    cols = rng.below(40) as usize + 1;
                    term.resize(rows, cols);
                    r.resize(rows, cols);
                    outer.resize(rows, cols);
                }
                let mut out = Vec::new();
                out.append(&mut term.passthrough);
                term.replies.clear();
                out.clear(); // forwarded sequences are not part of the picture
                r.render(&mut term, None, &mut out);
                outer_parser.advance(&mut outer, &out);
                outer.replies.clear();
                outer.passthrough.clear();

                // Compare what is on the two screens. Text the renderer leaves
                // alone (emoji, combining sequences) is laid out by the real
                // terminal, so only ASCII and glyph cells are compared.
                let want = r.expected_screen();
                for (y, row) in outer.screen().iter().enumerate() {
                    for (x, cell) in row.cells.iter().enumerate() {
                        let w = &want[y][x];
                        let comparable = |s: &str| s.chars().all(|c| c.is_ascii() || is_bterm_char(c));
                        if comparable(w) && comparable(cell.text.as_str()) && !row_has_foreign(&want[y]) {
                            // A blank cell and a written space look the same.
                            let blank = |s: &str| if s == " " { String::new() } else { s.to_owned() };
                            if blank(cell.text.as_str()) != blank(w) {
                                eprintln!("chunk: {:?}", chunk);
                                eprintln!("frame: {:?}", String::from_utf8_lossy(&out));
                                eprintln!("alt: term={} renderer={}", term.on_alt(), r.outer_alt);
                                for (yy, row) in outer.screen().iter().enumerate() {
                                    eprintln!("{yy:2} outer {:?}\n   want  {:?}\n   term  {:?}", row.text(), want[yy].join("|"), term.screen()[yy].text());
                                }
                            }
                            assert_eq!(blank(cell.text.as_str()), blank(w), "seed {seed} step {step} at ({x},{y}) {rows}x{cols} {model:?}");
                        }
                    }
                }
            }
        }
    }

    fn row_has_foreign(row: &[String]) -> bool {
        row.iter().any(|s| !s.chars().all(|c| c.is_ascii() || is_bterm_char(c)))
    }

    #[test]
    fn a_notice_is_cleared_even_from_an_untouched_row() {
        let mut term = Term::new(3, 20, WidthPolicy::Fixed(WidthModel::Narrow), 0);
        let mut r = Renderer::new(3, 20, RenderMode::Font);
        r.assume_blank();
        let mut outer = Term::new(3, 20, WidthPolicy::Fixed(WidthModel::Narrow), 10);
        let mut outer_parser = vte::Parser::new();
        let mut out = Vec::new();
        vte::Parser::new().advance(&mut term, b"hi");
        r.render(&mut term, None, &mut out);
        r.flash("a notice that is far too long for a row of twenty cells", &mut out);
        outer_parser.advance(&mut outer, &out);
        assert!(outer.screen()[2].text().contains("a notice"));
        assert_eq!(outer.history().len(), 0, "the notice must not scroll the screen");
        out.clear();
        r.render(&mut term, None, &mut out);
        outer_parser.advance(&mut outer, &out);
        let screen: Vec<String> = outer.screen().iter().map(Row::text).collect();
        assert_eq!(screen, ["hi", "", ""]);
    }

    #[test]
    fn unchanged_frame_writes_nothing() {
        let mut term = Term::new(2, 10, WidthPolicy::Fixed(WidthModel::Narrow), 0);
        let mut r = Renderer::new(2, 10, RenderMode::Font);
        r.assume_blank();
        let mut out = Vec::new();
        vte::Parser::new().advance(&mut term, b"hi");
        r.render(&mut term, None, &mut out);
        out.clear();
        r.render(&mut term, None, &mut out);
        assert!(out.is_empty(), "{:?}", String::from_utf8_lossy(&out));
    }
}
