//! Copy mode: select text on bTerm's own screen and history, and put the
//! *Unicode* text on the clipboard.
//!
//! Selecting with the mouse in the real terminal copies the private-use
//! glyphs it was given (fix those with `bterm decode`). bTerm still knows the
//! original text of every cell, so its own selection is always real Bangla.

use std::io::Write;
use std::process::{Command, Stdio};

use bterm_core::{Scratch, Shaper, Span};

use crate::cell::{Attrs, CellText, Row, REVERSE};
use crate::render::CursorView;
use crate::term::Term;

/// What a key press in copy mode leads to.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Stay in copy mode; redraw.
    Continue,
    /// Leave without copying.
    Quit,
    /// Leave and put this text on the clipboard.
    Copy(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    None,
    Chars,
    Lines,
}

pub struct CopyMode {
    /// Snapshot of everything that can be scrolled through, oldest first.
    lines: Vec<Row>,
    rows: usize,
    cols: usize,
    /// First line shown.
    top: usize,
    /// Cursor: line index and cell.
    line: usize,
    x: usize,
    anchor: (usize, usize),
    selection: Selection,
    shaper: Shaper<'static>,
    scratch: Scratch,
    /// Bytes of an escape sequence that has not arrived completely yet.
    pending: Vec<u8>,
}

impl CopyMode {
    /// Start copy mode on the terminal's current content.
    pub fn new(term: &Term) -> CopyMode {
        let (rows, cols) = (term.rows(), term.cols());
        let mut lines: Vec<Row> = Vec::new();
        if !term.on_alt() {
            lines.extend(term.history().iter().map(|h| h.to_row(cols)));
        }
        let history = lines.len();
        lines.extend(term.screen().iter().cloned());
        let line = history + term.cursor.y;
        let view = rows.saturating_sub(1).max(1);
        let mut mode = CopyMode {
            lines,
            rows,
            cols,
            top: (history + rows).saturating_sub(view).min(history + rows - 1),
            line,
            x: term.cursor.x.min(cols.saturating_sub(1)),
            anchor: (line, 0),
            selection: Selection::None,
            shaper: Shaper::default(),
            scratch: Scratch::default(),
            pending: Vec::new(),
        };
        mode.snap();
        mode.scroll_into_view();
        mode
    }

    fn view_rows(&self) -> usize {
        self.rows.saturating_sub(1).max(1)
    }

    fn spans(&mut self, line: usize) -> Vec<Span> {
        let cells: Vec<&str> = self.lines[line].cells.iter().map(|c| c.text.as_str()).collect();
        let mut spans = Vec::new();
        self.shaper.spans(&cells, &mut self.scratch, &mut spans);
        spans
    }

    /// The cluster (or single cell) that contains cell `x` of `line`.
    fn span_at(&mut self, line: usize, x: usize) -> (usize, usize) {
        let spans = self.spans(line);
        match spans.iter().find(|s| s.start <= x && x < s.end) {
            Some(s) => {
                let mut start = s.start;
                // The second half of a double-width character belongs to the first.
                if start > 0 && self.lines[line].cells[start].wide == crate::cell::Wide::Spacer {
                    start -= 1;
                }
                (start, s.end)
            }
            None => (x, x + 1),
        }
    }

    /// Keep the cursor on the first cell of a cluster.
    fn snap(&mut self) {
        self.x = self.x.min(self.cols.saturating_sub(1));
        let (start, _) = self.span_at(self.line, self.x);
        self.x = start;
    }

    fn scroll_into_view(&mut self) {
        let view = self.view_rows();
        if self.line < self.top {
            self.top = self.line;
        } else if self.line >= self.top + view {
            self.top = self.line + 1 - view;
        }
        self.top = self.top.min(self.lines.len().saturating_sub(1));
    }

    fn move_lines(&mut self, delta: isize) {
        let last = self.lines.len() - 1;
        self.line = (self.line as isize + delta).clamp(0, last as isize) as usize;
        self.snap();
        self.scroll_into_view();
    }

    fn move_right(&mut self) {
        let (_, end) = self.span_at(self.line, self.x);
        if end < self.cols {
            self.x = end;
            self.snap();
        }
    }

    fn move_left(&mut self) {
        if self.x > 0 {
            self.x -= 1;
            self.snap();
        }
    }

    fn is_blank(&self, line: usize, x: usize) -> bool {
        let c = &self.lines[line].cells[x];
        c.text.is_empty() || c.text.as_str() == " "
    }

    fn word_forward(&mut self) {
        let used = self.lines[self.line].used();
        let mut x = self.x;
        while x < used && !self.is_blank(self.line, x) {
            x += 1;
        }
        while x < used && self.is_blank(self.line, x) {
            x += 1;
        }
        if x >= used {
            if self.line + 1 < self.lines.len() {
                self.line += 1;
                self.x = 0;
                let used = self.lines[self.line].used();
                while self.x < used && self.is_blank(self.line, self.x) {
                    self.x += 1;
                }
            }
        } else {
            self.x = x;
        }
        self.snap();
        self.scroll_into_view();
    }

    fn word_backward(&mut self) {
        let mut x = self.x;
        while x > 0 && self.is_blank(self.line, x - 1) {
            x -= 1;
        }
        while x > 0 && !self.is_blank(self.line, x - 1) {
            x -= 1;
        }
        if x == 0 && self.x == 0 && self.line > 0 {
            self.line -= 1;
            x = self.lines[self.line].used().saturating_sub(1);
        }
        self.x = x;
        self.snap();
        self.scroll_into_view();
    }

    /// Selection as `(first line, first cell, last line, cell after the last)`.
    fn range(&mut self) -> Option<(usize, usize, usize, usize)> {
        match self.selection {
            Selection::None => None,
            Selection::Lines => {
                let (a, b) = (self.anchor.0.min(self.line), self.anchor.0.max(self.line));
                Some((a, 0, b, self.cols))
            }
            Selection::Chars => {
                let (start, end) = if self.anchor <= (self.line, self.x) {
                    (self.anchor, (self.line, self.x))
                } else {
                    ((self.line, self.x), self.anchor)
                };
                // Always whole clusters: extend to the end of the last one.
                let (_, end_x) = self.span_at(end.0, end.1);
                Some((start.0, start.1, end.0, end_x))
            }
        }
    }

    fn text_of(&self, range: (usize, usize, usize, usize)) -> String {
        let (l0, x0, l1, x1) = range;
        let mut out = String::new();
        for line in l0..=l1 {
            let row = &self.lines[line];
            let from = if line == l0 { x0 } else { 0 };
            let to = if line == l1 { x1 } else { self.cols }.min(row.cells.len());
            // Blank cells past the end of the text are not part of the line.
            let to = to.min(row.used().max(from));
            for cell in &row.cells[from.min(to)..to] {
                match cell.wide {
                    crate::cell::Wide::Spacer => {}
                    _ if cell.text.is_empty() => out.push(' '),
                    _ => out.push_str(cell.text.as_str()),
                }
            }
            // A line that wrapped at the margin continues on the next row.
            if line < l1 && !row.wrapped {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
            }
        }
        while out.ends_with(' ') {
            out.pop();
        }
        out
    }

    /// Feed raw keyboard input.
    pub fn input(&mut self, data: &[u8]) -> Outcome {
        self.pending.extend_from_slice(data);
        let bytes = std::mem::take(&mut self.pending);
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if b == 0x1b {
                match parse_escape(&bytes[i..]) {
                    Escape::Key(key, len) => {
                        i += len;
                        match self.key(key) {
                            Outcome::Continue => continue,
                            other => return other,
                        }
                    }
                    Escape::Ignore(len) => {
                        i += len;
                        continue;
                    }
                    Escape::Incomplete => {
                        self.pending = bytes[i..].to_vec();
                        return Outcome::Continue;
                    }
                    Escape::Alone => return Outcome::Quit,
                }
            }
            i += 1;
            match self.key(Key::Byte(b)) {
                Outcome::Continue => {}
                other => return other,
            }
        }
        Outcome::Continue
    }

    fn key(&mut self, key: Key) -> Outcome {
        let half = (self.view_rows() / 2).max(1) as isize;
        let page = self.view_rows().max(1) as isize;
        match key {
            Key::Byte(b'q') | Key::Byte(0x03) => return Outcome::Quit,
            Key::Byte(b'h') | Key::Left => self.move_left(),
            Key::Byte(b'l') | Key::Right => self.move_right(),
            Key::Byte(b'j') | Key::Down => self.move_lines(1),
            Key::Byte(b'k') | Key::Up => self.move_lines(-1),
            Key::Byte(b'0') | Key::Home => self.x = 0,
            Key::Byte(b'$') | Key::End => {
                self.x = self.lines[self.line].used().saturating_sub(1);
                self.snap();
            }
            Key::Byte(b'w') => self.word_forward(),
            Key::Byte(b'b') => self.word_backward(),
            Key::Byte(b'g') => self.move_lines(-(self.lines.len() as isize)),
            Key::Byte(b'G') => self.move_lines(self.lines.len() as isize),
            Key::Byte(0x04) => self.move_lines(half),
            Key::Byte(0x15) => self.move_lines(-half),
            Key::Byte(0x06) | Key::PageDown | Key::Byte(b' ') => self.move_lines(page),
            Key::Byte(0x02) | Key::PageUp => self.move_lines(-page),
            Key::Byte(b'v') => {
                self.selection = if self.selection == Selection::Chars { Selection::None } else { Selection::Chars };
                self.anchor = (self.line, self.x);
            }
            Key::Byte(b'V') => {
                self.selection = if self.selection == Selection::Lines { Selection::None } else { Selection::Lines };
                self.anchor = (self.line, self.x);
            }
            Key::Byte(b'y') | Key::Byte(b'\r') | Key::Byte(b'\n') => {
                // Without a selection, copy the current line.
                let range = self.range().unwrap_or((self.line, 0, self.line, self.cols));
                return Outcome::Copy(self.text_of(range));
            }
            _ => {}
        }
        Outcome::Continue
    }

    /// The rows to draw and where the cursor goes.
    pub fn view(&mut self) -> (Vec<Row>, CursorView) {
        let range = self.range();
        let view = self.view_rows();
        let mut out: Vec<Row> = Vec::with_capacity(self.rows);
        for i in 0..view {
            let line = self.top + i;
            let mut row = match self.lines.get(line) {
                Some(r) => r.clone(),
                None => Row::new(self.cols),
            };
            row.resize(self.cols);
            if let Some((l0, x0, l1, x1)) = range {
                if line >= l0 && line <= l1 {
                    let from = if line == l0 { x0 } else { 0 };
                    let to = if line == l1 { x1 } else { self.cols }.min(self.cols);
                    for cell in &mut row.cells[from.min(to)..to] {
                        cell.attrs.flags ^= REVERSE;
                    }
                }
            }
            out.push(row);
        }
        if self.rows > 1 {
            out.push(self.status_row());
        }
        let cursor = CursorView { x: self.x, y: self.line.saturating_sub(self.top).min(view - 1), visible: true };
        (out, cursor)
    }

    fn status_row(&self) -> Row {
        let what = match self.selection {
            Selection::None => "v select · V lines · y copy line",
            Selection::Chars | Selection::Lines => "move to extend · y copy · v cancel",
        };
        let text = format!(" COPY {}/{}  {what} · q quit ", self.line + 1, self.lines.len());
        let attrs = Attrs { flags: REVERSE, ..Attrs::default() };
        let mut row = Row::blank(self.cols, Attrs::default());
        for (cell, ch) in row.cells.iter_mut().zip(text.chars()) {
            cell.text = CellText::from_char(ch);
            cell.attrs = attrs;
        }
        row
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Byte(u8),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

enum Escape {
    Key(Key, usize),
    /// A sequence that means nothing here (mouse report, focus event ...).
    Ignore(usize),
    Incomplete,
    /// The Escape key itself.
    Alone,
}

fn parse_escape(b: &[u8]) -> Escape {
    debug_assert_eq!(b[0], 0x1b);
    if b.len() == 1 {
        return Escape::Alone;
    }
    match b[1] {
        b'[' | b'O' => {
            let body = &b[2..];
            let Some(len) = body.iter().position(|c| (0x40..=0x7e).contains(c)) else {
                return if body.len() > 32 { Escape::Ignore(b.len()) } else { Escape::Incomplete };
            };
            let total = 2 + len + 1;
            let key = match (&body[..len], body[len]) {
                (_, b'A') => Key::Up,
                (_, b'B') => Key::Down,
                (_, b'C') => Key::Right,
                (_, b'D') => Key::Left,
                (_, b'H') => Key::Home,
                (_, b'F') => Key::End,
                (b"1", b'~') | (b"7", b'~') => Key::Home,
                (b"4", b'~') | (b"8", b'~') => Key::End,
                (b"5", b'~') => Key::PageUp,
                (b"6", b'~') => Key::PageDown,
                _ => return Escape::Ignore(total),
            };
            Escape::Key(key, total)
        }
        0x1b => Escape::Alone,
        // Alt-key: ignore both bytes.
        _ => Escape::Ignore(2),
    }
}

/// Put text on the clipboard: OSC 52 for the real terminal (works over SSH),
/// plus the local clipboard tool when there is one, because several terminals
/// (Terminal.app among them) ignore OSC 52.
pub fn to_clipboard(text: &str, out: &mut Vec<u8>) -> bool {
    let _ = write!(out, "\x1b]52;c;{}\x1b\\", base64(text.as_bytes()));
    let remote = std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some();
    // BTERM_CLIPBOARD=osc52 restricts copying to the escape sequence (used by
    // the test-suite so it never touches the developer's clipboard).
    if remote || std::env::var("BTERM_CLIPBOARD").is_ok_and(|v| v == "osc52") {
        return false;
    }
    #[cfg(windows)]
    return crate::sys::clipboard::set(text);
    #[allow(unreachable_code)]
    let tools: &[&[&str]] = if cfg!(target_os = "macos") {
        &[&["pbcopy"]]
    } else {
        &[&["wl-copy"], &["xclip", "-selection", "clipboard"], &["xsel", "--clipboard", "--input"]]
    };
    for tool in tools {
        let child = Command::new(tool[0])
            .args(&tool[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            let wrote = child.stdin.take().map(|mut s| s.write_all(text.as_bytes()).is_ok()).unwrap_or(false);
            if wrote && child.wait().map(|s| s.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syswidth::WidthPolicy;
    use bterm_core::WidthModel;

    fn mode(rows: usize, cols: usize, model: WidthModel, input: &str) -> CopyMode {
        let mut term = Term::new(rows, cols, WidthPolicy::Fixed(model), 100);
        vte::Parser::new().advance(&mut term, input.as_bytes());
        CopyMode::new(&term)
    }

    #[test]
    fn base64_matches_rfc() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn copies_the_current_line_as_unicode() {
        let mut m = mode(4, 30, WidthModel::Wide, "আমার সোনার বাংলা\r\nsecond");
        assert_eq!(m.input(b"k"), Outcome::Continue);
        assert_eq!(m.input(b"y"), Outcome::Copy("আমার সোনার বাংলা".into()));
    }

    #[test]
    fn selection_covers_whole_clusters() {
        // কি is two cells in the wide model; selecting from its second cell
        // still yields the whole cluster.
        let mut m = mode(2, 20, WidthModel::Wide, "কি খা গো");
        m.input(b"0");
        m.input(b"v");
        m.input(b"l"); // moves a whole cluster: now on the space
        assert_eq!(m.x, 2);
        m.input(b"l"); // on খা
        assert_eq!(m.input(b"y"), Outcome::Copy("কি খা".into()));
    }

    #[test]
    fn selection_across_lines_and_wrapped_lines() {
        let mut m = mode(4, 6, WidthModel::Narrow, "abcdefghi\r\nxyz");
        // "abcdefghi" wrapped after 6 cells: it is one line when copied.
        m.input(b"gg0vjj$");
        assert_eq!(m.input(b"y"), Outcome::Copy("abcdefghi\nxyz".into()));
    }

    #[test]
    fn history_is_reachable() {
        let mut m = mode(2, 10, WidthModel::Narrow, "one\r\ntwo\r\nthree\r\nfour");
        m.input(b"g");
        assert_eq!(m.input(b"y"), Outcome::Copy("one".into()));
        let (rows, cursor) = m.view();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text(), "one");
        assert_eq!(cursor.y, 0);
    }

    #[test]
    fn line_selection_and_keys() {
        let mut m = mode(4, 10, WidthModel::Narrow, "one\r\ntwo\r\nthree");
        m.input(b"g");
        m.input(b"V");
        m.input(b"\x1b[B"); // Down arrow
        assert_eq!(m.input(b"\r"), Outcome::Copy("one\ntwo".into()));
        let mut m = mode(4, 10, WidthModel::Narrow, "x");
        assert_eq!(m.input(b"\x1b"), Outcome::Quit);
        assert_eq!(m.input(b"q"), Outcome::Quit);
    }

    #[test]
    fn split_escape_sequence_is_reassembled() {
        let mut m = mode(4, 10, WidthModel::Narrow, "one\r\ntwo\r\nthree");
        let before = m.line;
        assert_eq!(m.input(b"\x1b["), Outcome::Continue);
        assert_eq!(m.input(b"A"), Outcome::Continue);
        assert_eq!(m.line, before - 1);
    }

    #[test]
    fn selection_is_highlighted_in_the_view() {
        let mut m = mode(3, 10, WidthModel::Narrow, "hello");
        m.input(b"0vll");
        let (rows, _) = m.view();
        let reversed: Vec<bool> = rows[0].cells.iter().take(5).map(|c| c.attrs.flags & REVERSE != 0).collect();
        assert_eq!(reversed, [true, true, true, false, false]);
        assert!(rows.last().unwrap().text().contains("COPY"));
    }
}

