//! The terminal bTerm pretends to be.
//!
//! Programs run inside bTerm talk to this emulator. It keeps the screen as a
//! grid of cells (so the renderer can replace Bangla clusters with glyphs),
//! answers the queries that depend on that grid, and forwards everything it
//! does not need to interpret – titles, colours, mouse and keyboard modes,
//! clipboard – to the real terminal untouched.

use std::collections::{BTreeSet, VecDeque};

use bterm_core::width::{advance, Advance};
use bterm_core::WidthModel;
use vte::{Params, Perform};

use crate::cell::{Attrs, Cell, CellText, Color, Row, Wide};
use crate::cell::{BLINK, BOLD, DIM, HIDDEN, ITALIC, OVERLINE, REVERSE, STRIKE};
use crate::syswidth::{SystemWidths, WidthPolicy};

/// Longest DCS / OSC payload we keep (bytes).
const MAX_STRING: usize = 64 * 1024;
const MAX_LINKS: usize = 8192;

/// A line that scrolled off the top of the primary screen.
#[derive(Debug, Clone)]
pub struct HistLine {
    text: Box<str>,
    /// Bytes of `text` per cell; 0 marks the second half of a wide character.
    lens: Box<[u8]>,
    /// `(first cell, attributes)` runs, omitted for an unstyled line.
    runs: Box<[(u16, Attrs)]>,
    pub wrapped: bool,
}

impl HistLine {
    fn from_row(row: &Row) -> HistLine {
        let used = row.used();
        let mut text = String::new();
        let mut lens = Vec::with_capacity(used);
        let mut runs: Vec<(u16, Attrs)> = Vec::new();
        for (i, cell) in row.cells[..used].iter().enumerate() {
            if runs.last().map(|r| r.1) != Some(cell.attrs) {
                runs.push((i as u16, cell.attrs));
            }
            match cell.wide {
                Wide::Spacer => lens.push(0),
                _ if cell.text.is_empty() => {
                    text.push(' ');
                    lens.push(1);
                }
                _ => {
                    let s = cell.text.as_str();
                    // One byte holds the length: cut absurdly long combining
                    // sequences at a character boundary.
                    let s = if s.len() > 255 {
                        let end = s.char_indices().map(|(i, _)| i).take_while(|&i| i <= 250).last().unwrap_or(0);
                        &s[..end]
                    } else {
                        s
                    };
                    text.push_str(s);
                    lens.push(s.len() as u8);
                }
            }
        }
        if runs.len() == 1 && runs[0].1 == Attrs::default() {
            runs.clear();
        }
        HistLine { text: text.into(), lens: lens.into(), runs: runs.into(), wrapped: row.wrapped }
    }

    /// Cells the line had when it was stored.
    pub fn width(&self) -> usize {
        self.lens.len()
    }

    /// Rebuild a screen row (padded or cut to `cols`).
    pub fn to_row(&self, cols: usize) -> Row {
        let mut row = Row::new(cols);
        let mut off = 0usize;
        let mut run = 0usize;
        let mut attrs = Attrs::default();
        for (i, &len) in self.lens.iter().enumerate() {
            while run < self.runs.len() && self.runs[run].0 as usize <= i {
                attrs = self.runs[run].1;
                run += 1;
            }
            let piece = &self.text[off..off + len as usize];
            off += len as usize;
            if i >= cols {
                continue;
            }
            let cell = &mut row.cells[i];
            cell.attrs = attrs;
            if len == 0 {
                cell.wide = Wide::Spacer;
            } else if piece != " " {
                cell.text = CellText::from_str(piece);
                if self.lens.get(i + 1) == Some(&0) {
                    cell.wide = Wide::Lead;
                }
            }
        }
        row.wrapped = self.wrapped;
        if cols < self.lens.len() {
            row.resize(cols);
        }
        row
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charset {
    Ascii,
    /// DEC Special Graphics (line drawing).
    Graphics,
}

#[derive(Debug, Clone, Copy)]
pub struct Cursor {
    pub x: usize,
    pub y: usize,
    pub attrs: Attrs,
    /// The cursor sits on the last column with a wrap due before the next
    /// printed character.
    pub pending_wrap: bool,
}

#[derive(Debug, Clone, Copy)]
struct Saved {
    cursor: Cursor,
    origin: bool,
    charsets: [Charset; 4],
    shift: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Modes {
    pub autowrap: bool,
    pub origin: bool,
    pub insert: bool,
    pub cursor_visible: bool,
    pub newline: bool,
    /// Application asked us to hold rendering (mode 2026).
    pub sync: bool,
    /// Application asked for grapheme-cluster widths (mode 2027).
    pub grapheme: bool,
}

impl Default for Modes {
    fn default() -> Self {
        Modes { autowrap: true, origin: false, insert: false, cursor_visible: true, newline: false, sync: false, grapheme: false }
    }
}

/// What a full-screen scroll pushed off the top, in order.
pub enum ScrolledOut {
    /// A primary-screen line: it belongs in the real terminal's scrollback.
    Line(Row),
    /// An alternate-screen scroll: nothing to keep, the screen just moved.
    Moved,
}

pub struct Term {
    rows: usize,
    cols: usize,
    primary: Vec<Row>,
    alt: Vec<Row>,
    on_alt: bool,
    pub cursor: Cursor,
    saved: [Option<Saved>; 2],
    top: usize,
    bottom: usize,
    pub modes: Modes,
    tabs: Vec<bool>,
    charsets: [Charset; 4],
    shift: usize,
    last_printed: Option<char>,

    history: VecDeque<HistLine>,
    history_limit: usize,

    system: SystemWidths,
    policy: WidthPolicy,
    /// Width model forced for the program in the foreground (e.g. vim).
    profile: Option<WidthModel>,
    /// Units the foreground program counts cursor columns in, when they
    /// differ from the layout (macOS shells count Bangla the narrow way).
    positions: Option<WidthModel>,
    /// The foreground program reads keys itself (a shell's line editor),
    /// as opposed to a command just printing its output.
    editing: bool,
    /// The program has used bracketed paste: line editors turn it on while
    /// they read a command, which tells us more precisely than `editing`.
    seen_paste_mode: bool,
    /// The program always lays text out up to its own right margin, line
    /// editor or not (the Windows console does).
    margin_wraps_always: bool,
    /// Mode 2027 requests are only passed along, never acted on (behind the
    /// Windows console the measuring is the console's, not the program's).
    ignore_2027: bool,

    links: Vec<String>,

    /// Bytes to send back to the program (answers to its queries).
    pub replies: Vec<u8>,
    /// Sequences for the real terminal, to be written before the next frame.
    pub passthrough: Vec<u8>,
    pub scrolled_out: Vec<ScrolledOut>,
    /// The whole screen must be repainted (screen switch, resize, reset).
    pub damage_all: bool,
    pub title: String,

    /// Private modes we forwarded and that are currently set, so they can be
    /// switched off again when bTerm exits.
    forwarded: BTreeSet<u16>,
    keypad_application: bool,
    kitty_keyboard_depth: u32,
    cursor_style_set: bool,
    pub pixel_size: (u16, u16),

    dcs: Vec<u8>,
    dcs_active: bool,
}

impl Term {
    pub fn new(rows: usize, cols: usize, policy: WidthPolicy, history_limit: usize) -> Term {
        let rows = rows.max(1);
        let cols = cols.max(1);
        Term {
            rows,
            cols,
            primary: (0..rows).map(|_| Row::new(cols)).collect(),
            alt: (0..rows).map(|_| Row::new(cols)).collect(),
            on_alt: false,
            cursor: Cursor { x: 0, y: 0, attrs: Attrs::default(), pending_wrap: false },
            saved: [None, None],
            top: 0,
            bottom: rows - 1,
            modes: Modes::default(),
            tabs: default_tabs(cols),
            charsets: [Charset::Ascii; 4],
            shift: 0,
            last_printed: None,
            history: VecDeque::new(),
            history_limit,
            system: SystemWidths::new(),
            policy,
            profile: None,
            positions: None,
            editing: true,
            seen_paste_mode: false,
            margin_wraps_always: false,
            ignore_2027: false,
            links: vec![String::new()],
            replies: Vec::new(),
            passthrough: Vec::new(),
            scrolled_out: Vec::new(),
            damage_all: true,
            title: String::new(),
            forwarded: BTreeSet::new(),
            keypad_application: false,
            kitty_keyboard_depth: 0,
            cursor_style_set: false,
            pixel_size: (0, 0),
            dcs: Vec::new(),
            dcs_active: false,
        }
    }

    /// Begin with the cursor on row `y` and nothing to repaint: the rows above
    /// belong to whatever the real terminal already shows.
    pub fn start_at(&mut self, y: usize) {
        self.cursor.y = y.min(self.rows - 1);
        self.damage_all = false;
        for row in self.primary.iter_mut().chain(self.alt.iter_mut()) {
            row.dirty = false;
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn on_alt(&self) -> bool {
        self.on_alt
    }

    pub fn screen(&self) -> &[Row] {
        if self.on_alt {
            &self.alt
        } else {
            &self.primary
        }
    }

    pub fn screen_mut(&mut self) -> &mut Vec<Row> {
        if self.on_alt {
            &mut self.alt
        } else {
            &mut self.primary
        }
    }

    pub fn history(&self) -> &VecDeque<HistLine> {
        &self.history
    }

    /// Structural rules every screen must obey; returns the first violation.
    #[cfg(test)]
    pub fn check_invariants(&self) -> Result<(), String> {
        for (name, screen) in [("primary", &self.primary), ("alt", &self.alt)] {
            if screen.len() != self.rows {
                return Err(format!("{name}: {} rows, expected {}", screen.len(), self.rows));
            }
            for (y, row) in screen.iter().enumerate() {
                if row.cells.len() != self.cols {
                    return Err(format!("{name} row {y}: {} cells, expected {}", row.cells.len(), self.cols));
                }
                for (x, cell) in row.cells.iter().enumerate() {
                    let next = row.cells.get(x + 1).map(|c| c.wide);
                    let prev = if x > 0 { Some(row.cells[x - 1].wide) } else { None };
                    match cell.wide {
                        Wide::Lead if next != Some(Wide::Spacer) => return Err(format!("{name} ({x},{y}): wide lead without spacer")),
                        Wide::Spacer if prev != Some(Wide::Lead) => return Err(format!("{name} ({x},{y}): spacer without lead")),
                        Wide::Spacer if !cell.text.is_empty() => return Err(format!("{name} ({x},{y}): spacer holds text")),
                        Wide::No => {
                            let first = cell.text.as_str().chars().next();
                            if first.is_some_and(|c| bterm_core::width::generic_width(c) == 2) {
                                return Err(format!("{name} ({x},{y}): double-width {first:?} in a single cell"));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if self.cursor.x >= self.cols || self.cursor.y >= self.rows {
            return Err(format!("cursor ({},{}) outside {}x{}", self.cursor.x, self.cursor.y, self.cols, self.rows));
        }
        if self.top > self.bottom || self.bottom >= self.rows {
            return Err(format!("scroll region {}..={} with {} rows", self.top, self.bottom, self.rows));
        }
        Ok(())
    }

    pub fn link(&self, id: u16) -> &str {
        self.links.get(id as usize).map(String::as_str).unwrap_or("")
    }

    pub fn width_policy(&self) -> WidthPolicy {
        self.policy
    }

    pub fn set_width_policy(&mut self, policy: WidthPolicy) {
        self.policy = policy;
    }

    /// Force a width model while a particular program is in the foreground.
    /// Translate the foreground program's cursor columns from `model` units.
    pub fn set_positions(&mut self, model: Option<WidthModel>) {
        self.positions = model;
    }

    /// Behind the Windows console: it counts every character as one column,
    /// wraps at its own margin and measures text itself.
    pub fn set_console_host(&mut self, on: bool) {
        self.margin_wraps_always = on;
        self.ignore_2027 = on;
        if on {
            self.modes.grapheme = false;
        }
    }

    /// Is the terminal in the mode a line editor uses (no line buffering)?
    pub fn set_editing(&mut self, editing: bool) {
        self.editing = editing;
    }

    fn translating(&self) -> bool {
        matches!((self.positions, self.effective_model()), (Some(p), Some(l)) if p != l)
    }

    /// Columns before cell `x` of row `y`, counted the program's way.
    fn units_before(&self, y: usize, x: usize) -> usize {
        let model = self.positions.unwrap_or(WidthModel::Wide);
        let row = &self.screen()[y];
        row.cells[..x.min(row.cells.len())].iter().map(|c| cell_units(c, model)).sum()
    }

    /// Cell where the program's column `n` lands on row `y` (never inside a cluster).
    fn col_for_units(&self, y: usize, n: usize) -> usize {
        let model = self.positions.unwrap_or(WidthModel::Wide);
        let row = &self.screen()[y];
        let mut x = 0;
        let mut acc = 0;
        while x < row.cells.len() && acc < n {
            acc += cell_units(&row.cells[x], model);
            x += 1;
        }
        if acc < n {
            x += n - acc; // past the end of the text: plain blank cells
        }
        while x < row.cells.len() && !row.cells[x].text.is_empty() && cell_units(&row.cells[x], model) == 0 {
            x += 1;
        }
        x.min(self.cols - 1)
    }

    /// The program's view of the cursor column.
    fn program_col(&self) -> usize {
        if self.grouping() {
            return self.group_units_at_cursor().min(self.cols - 1);
        }
        let (x, y) = (self.cursor.x, self.cursor.y);
        if self.cursor.pending_wrap {
            self.units_before(y, x + 1)
        } else {
            self.units_before(y, x)
        }
    }

    /// Where the program believes the cursor is (column, row), for cursor
    /// position reports: counted its way, overflow rows not counted.
    fn program_cursor(&self) -> (usize, usize) {
        if !self.translating() {
            return (self.cursor.x, self.cursor.y);
        }
        let y = if self.grouping() {
            let head = self.group_head(self.cursor.y);
            (0..=head).filter(|&r| !self.primary[r].overflow).count() - 1
        } else {
            self.cursor.y
        };
        (self.program_col(), y)
    }

    fn move_to_program_col(&mut self, n: usize) {
        if self.grouping() {
            let head = self.group_head(self.cursor.y);
            self.place_in_group(head, n);
            return;
        }
        let y = self.cursor.y;
        self.cursor.x = self.col_for_units(y, n);
        self.cursor.pending_wrap = false;
    }

    // ------------------------------------------------------------------
    // A program that counts Bangla narrower than it is drawn (a macOS shell)
    // believes a line still fits when its cells already fill the row. The
    // extra text goes onto "overflow" rows; a row and its overflow rows are
    // one row to the program, and its relative cursor movement is counted
    // that way. Without this the shell redraws its prompt a row too low
    // after every wrap it did not expect, leaving copies behind.

    fn grouping(&self) -> bool {
        self.rows >= 2 && !self.on_alt && self.top == 0 && self.bottom == self.rows - 1 && self.translating()
    }

    /// Is a line editor laying out text right now? Only then does the
    /// program wrap lines at its own idea of the right margin; the output of
    /// a command simply fills the rows.
    fn line_editor_active(&self) -> bool {
        if self.margin_wraps_always {
            return true;
        }
        if self.seen_paste_mode {
            self.forwarded.contains(&2004)
        } else {
            self.editing
        }
    }

    fn group_head(&self, mut y: usize) -> usize {
        while y > 0 && self.primary[y].overflow {
            y -= 1;
        }
        y
    }

    fn group_end(&self, mut y: usize) -> usize {
        while y + 1 < self.rows && self.primary[y + 1].overflow {
            y += 1;
        }
        y
    }

    /// Columns, counted the program's way, between the start of the cursor's
    /// program row and the cursor.
    fn group_units_at_cursor(&self) -> usize {
        let model = self.positions.unwrap_or(WidthModel::Wide);
        let (x, y) = (self.cursor.x + usize::from(self.cursor.pending_wrap), self.cursor.y);
        let mut n = 0;
        for r in self.group_head(y)..y {
            let row = &self.primary[r];
            n += row.cells[..row.used()].iter().map(|c| cell_units(c, model)).sum::<usize>();
        }
        let row = &self.primary[y];
        n + row.cells[..x.min(row.cells.len())].iter().map(|c| cell_units(c, model)).sum::<usize>()
    }

    /// Put the cursor on the program's column `n` of the program row that
    /// starts at screen row `head`.
    fn place_in_group(&mut self, head: usize, n: usize) {
        let model = self.positions.unwrap_or(WidthModel::Wide);
        let end = self.group_end(head);
        let mut acc = 0;
        let mut at = (end, self.cols - 1);
        'rows: for r in head..=end {
            let row = &self.primary[r];
            let limit = if r < end { row.used() } else { row.cells.len() };
            for x in 0..limit {
                let cell = &row.cells[x];
                let u = cell_units(cell, model);
                let inside_cluster = u == 0 && !cell.text.is_empty();
                if acc >= n && !inside_cluster && cell.wide != Wide::Spacer {
                    at = (r, x);
                    break 'rows;
                }
                acc += u;
            }
        }
        self.cursor.y = at.0;
        self.cursor.x = at.1;
        self.cursor.pending_wrap = false;
    }

    /// The overflow row after row `y`, made if it is not there yet. Rows may
    /// move (the screen scrolls when it is full); the cursor moves with them.
    fn open_overflow_row(&mut self, y: usize) -> usize {
        self.primary[y].wrapped = true;
        if y + 1 < self.rows && self.primary[y + 1].overflow {
            return y + 1;
        }
        let new = if y + 1 >= self.rows {
            self.scroll_up(1);
            self.cursor.y = self.cursor.y.saturating_sub(1);
            self.rows - 1
        } else {
            // Open a row below this one, pushing the rest of the screen down.
            let mut y = y;
            let last = &self.primary[self.rows - 1];
            if (last.used() > 0 || last.overflow) && y > 0 {
                self.scroll_up(1);
                self.cursor.y = self.cursor.y.saturating_sub(1);
                y -= 1;
            }
            self.primary.pop();
            let row = self.blank_row();
            self.primary.insert(y + 1, row);
            for row in &mut self.primary[y + 1..] {
                row.dirty = true;
            }
            if self.cursor.y > y {
                self.cursor.y = (self.cursor.y + 1).min(self.rows - 1);
            }
            y + 1
        };
        self.primary[new].overflow = true;
        self.primary[new].pinned = false;
        new
    }

    /// The text at the cursor needs another row that the program does not
    /// expect: continue on the next overflow row.
    fn overflow_wrap(&mut self) {
        let new = self.open_overflow_row(self.cursor.y);
        self.cursor.y = new;
        self.cursor.x = 0;
    }

    /// Make room for one cell at (`y`, `x`); what does not fit on the row
    /// moves onto its overflow row. Returns where the free cell is.
    fn insert_cell(&mut self, y: usize, x: usize) -> (usize, usize) {
        let cols = self.cols;
        let (mut y, mut x) = (y, x);
        let mut at = (y, x);
        let mut carry: Option<Cell> = None;
        for _ in 0..self.rows {
            let full = self.primary[y].used() >= cols;
            let out = if full { Some(self.primary[y].cells[cols - 1].clone()) } else { None };
            let row = &mut self.primary[y];
            Self::split_wide(row, x);
            row.cells[x..].rotate_right(1);
            row.cells[x] = carry.take().unwrap_or_default();
            // Half of a double-width character cannot stay at the edge.
            if let Some(last) = row.cells.last_mut() {
                if last.wide == Wide::Lead {
                    *last = Cell::blank(last.attrs);
                }
            }
            row.dirty = true;
            // Only a plain cell moves on to the next row.
            let Some(out) = out.filter(|c| c.wide == Wide::No) else { break };
            let cursor_before = self.cursor.y;
            self.cursor.y = at.0; // let the target row ride along if rows move
            let next = self.open_overflow_row(y);
            at.0 = self.cursor.y;
            self.cursor.y = cursor_before.min(self.rows - 1);
            carry = Some(out);
            y = next;
            x = 0;
        }
        at
    }

    /// The cells of a cluster the program counts as one column directly
    /// follow (`y`, `x`) and belong to what was just overwritten: remove them.
    fn drop_cluster_tail(&mut self, y: usize, x: usize) {
        let model = self.positions.unwrap_or(WidthModel::Wide);
        let (mut y, mut x) = (y, x);
        loop {
            if x >= self.primary[y].used() {
                if y + 1 < self.rows && self.primary[y + 1].overflow {
                    y += 1;
                    x = 0;
                } else {
                    return;
                }
            }
            let row = &mut self.primary[y];
            if x >= row.cells.len() {
                return;
            }
            let cell = &row.cells[x];
            if cell.wide != Wide::No || cell.text.is_empty() || cell_units(cell, model) != 0 {
                return;
            }
            row.cells.remove(x);
            row.cells.push(Cell::default());
            row.dirty = true;
        }
    }

    /// The program's own right margin was reached: start its next row.
    fn program_wrap(&mut self) {
        // To the program this row is full: whatever lies beyond is stale.
        let (x, y) = (self.cursor.x + usize::from(self.cursor.pending_wrap), self.cursor.y);
        self.drop_overflow_after(y);
        self.erase_cells(y, x, self.cols);
        self.primary[y].wrapped = true;
        self.primary[y].pinned = true;
        self.cursor.y = self.group_end(y);
        self.cursor.x = 0;
        self.cursor.pending_wrap = false;
        self.index();
        let y = self.cursor.y;
        self.primary[y].overflow = false;
    }

    /// Remove the overflow rows after row `y` (their text was erased).
    fn drop_overflow_after(&mut self, y: usize) {
        let mut changed = false;
        while y + 1 < self.rows && self.primary[y + 1].overflow {
            self.primary.remove(y + 1);
            self.primary.push(Row::new(self.cols));
            changed = true;
        }
        if changed {
            for row in &mut self.primary[y..] {
                row.dirty = true;
            }
        }
    }

    pub fn set_profile(&mut self, model: Option<WidthModel>) {
        self.profile = model;
    }

    pub fn profile(&self) -> Option<WidthModel> {
        self.profile
    }

    /// The model currently deciding cell widths, if it is one of the fixed ones.
    pub fn effective_model(&self) -> Option<WidthModel> {
        if self.modes.grapheme {
            return Some(WidthModel::Grapheme);
        }
        if let Some(m) = self.profile {
            return Some(m);
        }
        match self.policy {
            WidthPolicy::System => None,
            WidthPolicy::Fixed(m) => Some(m),
        }
    }

    fn advance(&self, prev: &str, c: char) -> Advance {
        match self.effective_model() {
            Some(m) => advance(&m, prev, c),
            None => advance(&self.system, prev, c),
        }
    }

    /// Sequences that undo every mode we forwarded to the real terminal.
    pub fn restore_sequence(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for mode in &self.forwarded {
            out.extend_from_slice(format!("\x1b[?{mode}l").as_bytes());
        }
        if self.keypad_application {
            out.extend_from_slice(b"\x1b>");
        }
        for _ in 0..self.kitty_keyboard_depth.min(16) {
            out.extend_from_slice(b"\x1b[<u");
        }
        if self.cursor_style_set {
            out.extend_from_slice(b"\x1b[0 q");
        }
        out
    }

    // ------------------------------------------------------------------
    // geometry

    pub fn resize(&mut self, rows: usize, cols: usize) {
        let rows = rows.max(1);
        let cols = cols.max(1);
        if rows == self.rows && cols == self.cols {
            return;
        }
        // The primary screen is re-wrapped like a normal terminal does it:
        // long lines flow onto more rows when the window narrows and join up
        // again when it widens, so nothing is cut off.
        let primary_cursor = if self.on_alt {
            self.saved[0].map(|s| (s.cursor.x, s.cursor.y))
        } else {
            Some((self.cursor.x, self.cursor.y))
        };
        let new_cursor = self.reflow_primary(rows, cols, primary_cursor);
        // The alternate screen belongs to a full-screen program, which redraws
        // it for the new size.
        self.alt.truncate(rows);
        while self.alt.len() < rows {
            self.alt.push(Row::new(cols));
        }
        for row in self.alt.iter_mut() {
            row.resize(cols);
        }
        self.rows = rows;
        self.cols = cols;
        self.top = 0;
        self.bottom = rows - 1;
        if self.on_alt {
            if let (Some(s), Some((x, y))) = (self.saved[0].as_mut(), new_cursor) {
                s.cursor.x = x;
                s.cursor.y = y;
            }
        } else if let Some((x, y)) = new_cursor {
            self.cursor.x = x;
            self.cursor.y = y;
        }
        self.cursor.x = self.cursor.x.min(cols - 1);
        self.cursor.y = self.cursor.y.min(rows - 1);
        self.cursor.pending_wrap = false;
        for s in self.saved.iter_mut().flatten() {
            s.cursor.x = s.cursor.x.min(cols - 1);
            s.cursor.y = s.cursor.y.min(rows - 1);
        }
        self.tabs = default_tabs(cols);
        self.scrolled_out.clear();
        self.damage_all = true;
    }

    /// Re-wrap the history and the primary screen to a new width. Returns the
    /// new position of `cursor` (given in old screen coordinates).
    fn reflow_primary(&mut self, rows: usize, cols: usize, cursor: Option<(usize, usize)>) -> Option<(usize, usize)> {
        // 1. Old rows, oldest first: history, then the screen down to the last
        //    used row (or the cursor, whichever is lower).
        let hist_len = self.history.len();
        let mut old: Vec<Row> = self.history.drain(..).map(|h| {
            let w = h.width().max(1);
            h.to_row(w)
        }).collect();
        let last_used = self.primary.iter().rposition(|r| r.used() > 0);
        let cursor_row = cursor.map(|(_, y)| y);
        let keep = match (last_used, cursor_row) {
            (Some(a), Some(b)) => a.max(b) + 1,
            (Some(a), None) => a + 1,
            (None, Some(b)) => b + 1,
            (None, None) => 0,
        };
        old.extend(self.primary.drain(..).take(keep));

        // A shell that counts Bangla its own way redraws its prompt after the
        // resize by moving up the number of rows it had before. So its rows
        // stay its rows: where it wrapped itself, the rows are not joined
        // again, and what no longer fits goes onto overflow rows.
        let program_rows = rows >= 2 && !self.on_alt && self.translating();

        // 2. Join wrapped rows into logical lines; remember where the cursor is.
        let mut pinned_ends: Vec<bool> = Vec::new();
        let mut lines: Vec<Vec<Cell>> = Vec::new();
        let mut cur_line = Vec::new();
        let mut cursor_at: Option<(usize, usize)> = None; // (line, offset)
        for (i, row) in old.into_iter().enumerate() {
            let screen_y = i.checked_sub(hist_len);
            let start = cur_line.len();
            let used = row.used();
            if let (Some(y), Some((cx, cy))) = (screen_y, cursor) {
                if y == cy {
                    cursor_at = Some((lines.len(), start + cx));
                }
            }
            let wrapped = row.wrapped;
            let pinned = program_rows && wrapped && row.pinned;
            cur_line.extend(row.cells.into_iter().take(used));
            if !wrapped || pinned {
                lines.push(std::mem::take(&mut cur_line));
                pinned_ends.push(pinned);
            }
        }
        if !cur_line.is_empty() {
            lines.push(cur_line);
            pinned_ends.push(false);
        }

        // 3. Re-wrap every logical line at the new width.
        let mut out: Vec<Row> = Vec::new();
        let mut new_cursor_row = None;
        for (li, line) in lines.into_iter().enumerate() {
            let first_row = out.len();
            let mut row = Row::new(cols);
            let mut x: usize = 0;
            let mut positions = Vec::with_capacity(line.len()); // (row index, x) for each cell
            for cell in line {
                if cell.wide == Wide::Spacer {
                    positions.push((out.len(), x));
                    continue;
                }
                let w = if cell.wide == Wide::Lead { 2 } else { 1 };
                if x + w > cols {
                    row.wrapped = true;
                    out.push(std::mem::replace(&mut row, Row::new(cols)));
                    row.overflow = program_rows;
                    x = 0;
                }
                positions.push((out.len(), x));
                if w == 2 && cols >= 2 {
                    row.cells[x] = cell;
                    row.cells[x + 1] = Cell { text: CellText::default(), attrs: row.cells[x].attrs, wide: Wide::Spacer };
                } else if w == 2 {
                    // A one-column screen cannot hold a double-width character.
                    row.cells[x] = Cell::blank(cell.attrs);
                } else {
                    row.cells[x] = Cell { wide: Wide::No, ..cell };
                }
                x += w;
            }
            out.push(row);
            if let Some((cl, off)) = cursor_at {
                if cl == li {
                    // The cursor may sit past the end of the text (after a prompt).
                    let (ry, rx) = if off < positions.len() {
                        positions[off]
                    } else {
                        let extra = off - positions.len();
                        let end = out.len() - 1;
                        let ex = out[end].used().max(if positions.is_empty() { 0 } else { positions[positions.len() - 1].1 + 1 });
                        let total = ex + extra;
                        (end + total / cols, total % cols)
                    };
                    while out.len() <= ry {
                        let n = out.len();
                        out[n - 1].wrapped = true;
                        out.push(Row::new(cols));
                        out[n].overflow = program_rows;
                    }
                    new_cursor_row = Some((ry, rx));
                }
            }
            let _ = first_row;
            if pinned_ends[li] {
                let n = out.len();
                out[n - 1].wrapped = true;
                out[n - 1].pinned = true;
            }
        }

        // 4. The last `rows` rows (always including the cursor) form the screen.
        let total = out.len();
        let mut start = total.saturating_sub(rows);
        if let Some((cy, _)) = new_cursor_row {
            if cy < start {
                start = cy;
            }
        }
        let screen: Vec<Row> = out.drain(start..).collect();
        for row in &out {
            self.push_history(row);
        }
        self.primary = screen;
        self.primary.truncate(rows);
        while self.primary.len() < rows {
            self.primary.push(Row::new(cols));
        }
        for row in self.primary.iter_mut() {
            row.dirty = true;
        }
        new_cursor_row.map(|(cy, cx)| (cx.min(cols - 1), (cy - start).min(rows - 1)))
    }

    fn push_history(&mut self, row: &Row) {
        if self.history_limit == 0 {
            return;
        }
        if self.history.len() >= self.history_limit {
            self.history.pop_front();
        }
        self.history.push_back(HistLine::from_row(row));
    }

    fn blank_row(&self) -> Row {
        Row::blank(self.cols, self.cursor.attrs)
    }

    // ------------------------------------------------------------------
    // scrolling

    fn scroll_up(&mut self, n: usize) {
        let (top, bottom) = (self.top, self.bottom);
        let n = n.min(bottom - top + 1);
        let full = top == 0 && bottom == self.rows - 1;
        for _ in 0..n {
            if !self.on_alt && top == 0 {
                let row = std::mem::replace(&mut self.primary[0], Row::new(0));
                self.push_history(&row);
                if full {
                    self.scrolled_out.push(ScrolledOut::Line(row));
                }
            } else if full {
                self.scrolled_out.push(ScrolledOut::Moved);
            }
            let blank = self.blank_row();
            let erased_default = self.cursor.attrs.erased() == Attrs::default();
            let screen = self.screen_mut();
            screen[top..=bottom].rotate_left(1);
            screen[bottom] = blank;
            if full {
                // The renderer scrolls the real terminal by one line too, so
                // every row keeps its place and only a coloured blank line
                // needs painting.
                screen[bottom].dirty = !erased_default;
            } else {
                for row in &mut screen[top..=bottom] {
                    row.dirty = true;
                }
            }
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let (top, bottom) = (self.top, self.bottom);
        let n = n.min(bottom - top + 1);
        for _ in 0..n {
            let blank = self.blank_row();
            let screen = self.screen_mut();
            screen[top..=bottom].rotate_right(1);
            screen[top] = blank;
        }
        for row in &mut self.screen_mut()[top..=bottom] {
            row.dirty = true;
        }
    }

    fn index(&mut self) {
        if self.cursor.y == self.bottom {
            self.scroll_up(1);
        } else if self.cursor.y + 1 < self.rows {
            self.cursor.y += 1;
        }
    }

    fn reverse_index(&mut self) {
        if self.cursor.y == self.top {
            self.scroll_down(1);
        } else if self.cursor.y > 0 {
            self.cursor.y -= 1;
        }
    }

    fn linefeed(&mut self) {
        if self.grouping() {
            // Down one of the program's rows, keeping the program's column.
            let col = self.program_col();
            self.cursor.pending_wrap = false;
            self.cursor.y = self.group_end(self.cursor.y);
            self.index();
            let head = self.group_head(self.cursor.y);
            self.place_in_group(head, if self.modes.newline { 0 } else { col });
            return;
        }
        self.cursor.pending_wrap = false;
        self.index();
        if self.modes.newline {
            self.cursor.x = 0;
        }
    }

    // ------------------------------------------------------------------
    // cursor movement

    fn goto(&mut self, x: usize, y: usize) {
        let (lo, hi) = if self.modes.origin { (self.top, self.bottom) } else { (0, self.rows - 1) };
        self.cursor.x = x.min(self.cols - 1);
        self.cursor.y = (lo + y).min(hi);
        self.cursor.pending_wrap = false;
    }

    fn move_up(&mut self, n: usize) {
        if self.grouping() {
            let col = self.program_col();
            let mut y = self.group_head(self.cursor.y);
            for _ in 0..n {
                if y == 0 {
                    break;
                }
                y = self.group_head(y - 1);
            }
            self.place_in_group(y, col);
            return;
        }
        let limit = if self.cursor.y >= self.top { self.top } else { 0 };
        self.cursor.y = self.cursor.y.saturating_sub(n).max(limit);
        self.cursor.pending_wrap = false;
    }

    fn move_down(&mut self, n: usize) {
        if self.grouping() {
            let col = self.program_col();
            let mut y = self.group_end(self.cursor.y);
            for _ in 0..n {
                if y + 1 >= self.rows {
                    break;
                }
                y = self.group_end(y + 1);
            }
            let head = self.group_head(y);
            self.place_in_group(head, col);
            return;
        }
        let limit = if self.cursor.y <= self.bottom { self.bottom } else { self.rows - 1 };
        self.cursor.y = (self.cursor.y + n).min(limit);
        self.cursor.pending_wrap = false;
    }

    fn move_right(&mut self, n: usize) {
        self.cursor.x = (self.cursor.x + n).min(self.cols - 1);
        self.cursor.pending_wrap = false;
    }

    fn move_left(&mut self, n: usize) {
        self.cursor.x = self.cursor.x.saturating_sub(n);
        self.cursor.pending_wrap = false;
    }

    fn tab_forward(&mut self, n: usize) {
        for _ in 0..n {
            let mut x = self.cursor.x + 1;
            while x < self.cols - 1 && !self.tabs[x] {
                x += 1;
            }
            self.cursor.x = x.min(self.cols - 1);
        }
        self.cursor.pending_wrap = false;
    }

    fn tab_backward(&mut self, n: usize) {
        for _ in 0..n {
            let mut x = self.cursor.x.saturating_sub(1);
            while x > 0 && !self.tabs[x] {
                x -= 1;
            }
            self.cursor.x = x;
        }
        self.cursor.pending_wrap = false;
    }

    fn save_cursor(&mut self) {
        self.saved[self.on_alt as usize] =
            Some(Saved { cursor: self.cursor, origin: self.modes.origin, charsets: self.charsets, shift: self.shift });
    }

    fn restore_cursor(&mut self) {
        match self.saved[self.on_alt as usize] {
            Some(s) => {
                self.cursor = s.cursor;
                self.cursor.x = self.cursor.x.min(self.cols - 1);
                self.cursor.y = self.cursor.y.min(self.rows - 1);
                self.modes.origin = s.origin;
                self.charsets = s.charsets;
                self.shift = s.shift;
            }
            None => {
                self.cursor = Cursor { x: 0, y: 0, attrs: Attrs::default(), pending_wrap: false };
                self.modes.origin = false;
            }
        }
    }

    // ------------------------------------------------------------------
    // writing and erasing

    /// Cell `x` is about to be overwritten or removed. If it is half of a
    /// double-width character, erase the whole character so no half is left.
    fn split_wide(row: &mut Row, x: usize) {
        let n = row.cells.len();
        if x >= n {
            return;
        }
        match row.cells[x].wide {
            Wide::Spacer if x > 0 => {
                row.cells[x - 1] = Cell::blank(row.cells[x - 1].attrs);
                row.cells[x] = Cell::blank(row.cells[x].attrs);
            }
            Wide::Lead => {
                if x + 1 < n {
                    row.cells[x + 1] = Cell::blank(row.cells[x + 1].attrs);
                }
                row.cells[x] = Cell::blank(row.cells[x].attrs);
            }
            _ => {}
        }
    }

    /// The line is about to be cut between cells `x-1` and `x` (everything
    /// from `x` on moves). A double-width character straddling the cut is
    /// erased; one that starts at `x` simply moves along.
    fn cut_before(row: &mut Row, x: usize) {
        if x > 0 && x < row.cells.len() && row.cells[x].wide == Wide::Spacer {
            Self::split_wide(row, x);
        }
    }

    fn put_char(&mut self, c: char) {
        // Behind a program that wraps at its own right margin (counting its
        // own way), wrap exactly where it does, even inside a cluster, so
        // that its later cursor movement still matches.
        let grouping = self.modes.autowrap && self.grouping();
        let mut units = 1;
        let mut wrapped_here = false;
        if grouping {
            use bterm_core::Widths;
            units = if c.is_ascii() { 1 } else { self.positions.unwrap_or(WidthModel::Wide).char_width(c) as usize };
            if units > 0 && self.line_editor_active() && self.group_units_at_cursor() + units > self.cols {
                self.program_wrap();
                wrapped_here = true;
            }
        }

        // Find the cell a zero-width character would attach to.
        let prev_x = if self.cursor.pending_wrap {
            Some(self.cursor.x)
        } else if self.cursor.x > 0 {
            Some(self.cursor.x - 1)
        } else {
            None
        };
        let y = self.cursor.y;
        let step = if c.is_ascii() {
            Advance::Cell(1)
        } else {
            let prev_text = match prev_x {
                Some(mut px) => {
                    let row = &self.screen()[y];
                    if row.cells[px].wide == Wide::Spacer && px > 0 {
                        px -= 1;
                    }
                    row.cells[px].text.as_str()
                }
                None => "",
            };
            self.advance(prev_text, c)
        };
        // A sign the program moved to a new row starts a cell of its own there.
        let step = if wrapped_here && step == Advance::Append { Advance::Cell(1) } else { step };

        let w = match step {
            Advance::Append => {
                if let Some(mut px) = prev_x {
                    let on_alt = self.on_alt;
                    let row = if on_alt { &mut self.alt[y] } else { &mut self.primary[y] };
                    if row.cells[px].wide == Wide::Spacer && px > 0 {
                        px -= 1;
                    }
                    if !row.cells[px].text.is_empty() {
                        row.cells[px].text.push(c);
                        row.dirty = true;
                    }
                }
                return;
            }
            Advance::Cell(w) => w as usize,
        };

        if self.cursor.pending_wrap {
            self.cursor.pending_wrap = false;
            if grouping {
                self.overflow_wrap();
            } else if self.modes.autowrap {
                let y = self.cursor.y;
                self.screen_mut()[y].wrapped = true;
                self.cursor.x = 0;
                self.index();
            }
        }
        if w == 2 && self.cursor.x + 1 >= self.cols {
            if self.cols < 2 {
                return;
            }
            if grouping {
                let (x, y) = (self.cursor.x, self.cursor.y);
                let attrs = self.cursor.attrs;
                let row = &mut self.primary[y];
                Self::split_wide(row, x);
                row.cells[x] = Cell::blank(attrs);
                row.dirty = true;
                self.overflow_wrap();
            } else if self.modes.autowrap {
                // No room for a wide character: leave the last cell blank.
                let (x, y) = (self.cursor.x, self.cursor.y);
                let attrs = self.cursor.attrs;
                let row = &mut self.screen_mut()[y];
                Self::split_wide(row, x);
                row.cells[x] = Cell::blank(attrs);
                row.wrapped = true;
                row.dirty = true;
                self.cursor.x = 0;
                self.index();
            } else {
                self.cursor.x = self.cols - 2;
            }
        }

        if grouping && units == 0 && w == 1 {
            // A sign the program counts as part of the letter before it: it
            // must not replace the next letter, so make room for it.
            let (x, y) = (self.cursor.x, self.cursor.y);
            let (y, x) = self.insert_cell(y, x);
            self.cursor.y = y;
            self.cursor.x = x;
        }
        let (x, y) = (self.cursor.x, self.cursor.y);
        let attrs = self.cursor.attrs;
        let cols = self.cols;
        let insert = self.modes.insert;
        if grouping && units > 0 {
            self.drop_cluster_tail(y, x + w);
        }
        let row = &mut self.screen_mut()[y];
        if insert {
            Self::cut_before(row, x);
            let shift = w.min(cols - x);
            row.cells[x..cols].rotate_right(shift);
            // What rotated in from the right edge is not part of the line.
            for cell in &mut row.cells[x..x + shift] {
                *cell = Cell::blank(attrs);
            }
            if let Some(last) = row.cells.last_mut() {
                if last.wide == Wide::Lead {
                    *last = Cell::blank(last.attrs);
                }
            }
        }
        Self::split_wide(row, x);
        if w == 2 {
            Self::split_wide(row, x + 1);
        }
        row.cells[x] = Cell { text: CellText::from_char(c), attrs, wide: if w == 2 { Wide::Lead } else { Wide::No } };
        if w == 2 {
            row.cells[x + 1] = Cell { text: CellText::default(), attrs, wide: Wide::Spacer };
        }
        row.dirty = true;

        if x + w >= cols {
            self.cursor.x = cols - 1;
            self.cursor.pending_wrap = self.modes.autowrap;
        } else {
            self.cursor.x = x + w;
        }
    }

    fn erase_cells(&mut self, y: usize, from: usize, to: usize) {
        let to = to.min(self.cols);
        if from >= to {
            return;
        }
        let attrs = self.cursor.attrs;
        let row = &mut self.screen_mut()[y];
        Self::split_wide(row, from);
        Self::split_wide(row, to - 1);
        for cell in &mut row.cells[from..to] {
            *cell = Cell::blank(attrs);
        }
        if to == row.cells.len() {
            row.wrapped = false;
            row.pinned = false;
            if from == 0 {
                row.overflow = false;
            }
        }
        row.dirty = true;
    }

    fn erase_display(&mut self, mode: usize) {
        let (x, y) = (self.cursor.x, self.cursor.y);
        match mode {
            0 => {
                self.erase_cells(y, x, self.cols);
                for r in y + 1..self.rows {
                    self.erase_cells(r, 0, self.cols);
                }
            }
            1 => {
                for r in 0..y {
                    self.erase_cells(r, 0, self.cols);
                }
                self.erase_cells(y, 0, x + 1);
            }
            2 => {
                for r in 0..self.rows {
                    self.erase_cells(r, 0, self.cols);
                }
            }
            3 => {
                self.history.clear();
                self.passthrough.extend_from_slice(b"\x1b[3J");
            }
            _ => {}
        }
        self.cursor.pending_wrap = false;
    }

    fn erase_line(&mut self, mode: usize) {
        let (x, y) = (self.cursor.x, self.cursor.y);
        match mode {
            0 if self.grouping() => {
                // To the end of the program's row: that includes its overflow rows.
                self.drop_overflow_after(y);
                self.erase_cells(y, x, self.cols);
            }
            0 => self.erase_cells(y, x, self.cols),
            1 => self.erase_cells(y, 0, x + 1),
            2 => self.erase_cells(y, 0, self.cols),
            _ => {}
        }
        self.cursor.pending_wrap = false;
    }

    fn insert_chars(&mut self, n: usize) {
        let (x, y) = (self.cursor.x, self.cursor.y);
        let cols = self.cols;
        let attrs = self.cursor.attrs;
        let n = n.min(cols - x);
        let row = &mut self.screen_mut()[y];
        Self::cut_before(row, x);
        row.cells[x..].rotate_right(n);
        for cell in &mut row.cells[x..x + n] {
            *cell = Cell::blank(attrs);
        }
        if let Some(last) = row.cells.last_mut() {
            if last.wide == Wide::Lead {
                *last = Cell::blank(last.attrs);
            }
        }
        row.dirty = true;
        self.cursor.pending_wrap = false;
    }

    fn delete_chars(&mut self, n: usize) {
        let (x, y) = (self.cursor.x, self.cursor.y);
        let cols = self.cols;
        let attrs = self.cursor.attrs;
        let n = n.min(cols - x);
        let row = &mut self.screen_mut()[y];
        // Cells x .. x+n-1 disappear; whatever follows moves left intact.
        Self::split_wide(row, x);
        if n > 0 {
            Self::split_wide(row, x + n - 1);
        }
        row.cells[x..].rotate_left(n);
        for cell in &mut row.cells[cols - n..] {
            *cell = Cell::blank(attrs);
        }
        row.wrapped = false;
        row.dirty = true;
        self.cursor.pending_wrap = false;
    }

    fn insert_lines(&mut self, n: usize) {
        let y = self.cursor.y;
        if y < self.top || y > self.bottom {
            return;
        }
        let bottom = self.bottom;
        let n = n.min(bottom - y + 1);
        for _ in 0..n {
            let blank = self.blank_row();
            let screen = self.screen_mut();
            screen[y..=bottom].rotate_right(1);
            screen[y] = blank;
        }
        for row in &mut self.screen_mut()[y..=bottom] {
            row.dirty = true;
        }
        self.cursor.x = 0;
        self.cursor.pending_wrap = false;
    }

    fn delete_lines(&mut self, n: usize) {
        let y = self.cursor.y;
        if y < self.top || y > self.bottom {
            return;
        }
        let bottom = self.bottom;
        let n = n.min(bottom - y + 1);
        for _ in 0..n {
            let blank = self.blank_row();
            let screen = self.screen_mut();
            screen[y..=bottom].rotate_left(1);
            screen[bottom] = blank;
        }
        for row in &mut self.screen_mut()[y..=bottom] {
            row.dirty = true;
        }
        self.cursor.x = 0;
        self.cursor.pending_wrap = false;
    }

    // ------------------------------------------------------------------
    // screens and resets

    fn switch_screen(&mut self, alt: bool, clear: bool) {
        if self.on_alt == alt {
            return;
        }
        self.on_alt = alt;
        if alt && clear {
            for row in &mut self.alt {
                *row = Row::new(self.cols);
            }
        }
        self.cursor.pending_wrap = false;
        self.scrolled_out.clear();
        self.damage_all = true;
    }

    fn soft_reset(&mut self) {
        self.modes.autowrap = true;
        self.modes.origin = false;
        self.modes.insert = false;
        self.modes.cursor_visible = true;
        self.top = 0;
        self.bottom = self.rows - 1;
        self.cursor.attrs = Attrs::default();
        self.cursor.pending_wrap = false;
        self.charsets = [Charset::Ascii; 4];
        self.shift = 0;
        self.saved = [None, None];
    }

    fn full_reset(&mut self) {
        self.soft_reset();
        self.switch_screen(false, false);
        for screen in [&mut self.primary, &mut self.alt] {
            for row in screen.iter_mut() {
                *row = Row::new(self.cols);
            }
        }
        self.cursor.x = 0;
        self.cursor.y = 0;
        self.tabs = default_tabs(self.cols);
        self.modes = Modes::default();
        let undo = self.restore_sequence();
        self.passthrough.extend_from_slice(&undo);
        self.forwarded.clear();
        self.keypad_application = false;
        self.kitty_keyboard_depth = 0;
        self.cursor_style_set = false;
        self.damage_all = true;
    }

    // ------------------------------------------------------------------
    // modes

    fn set_private_mode(&mut self, mode: u16, on: bool) {
        match mode {
            6 => {
                self.modes.origin = on;
                self.goto(0, 0);
            }
            7 => self.modes.autowrap = on,
            25 => self.modes.cursor_visible = on,
            47 => self.switch_screen(on, false),
            1047 => {
                if !on && self.on_alt {
                    for row in &mut self.alt {
                        *row = Row::new(self.cols);
                    }
                }
                self.switch_screen(on, false);
            }
            1048 => {
                if on {
                    self.save_cursor();
                } else {
                    self.restore_cursor();
                }
            }
            1049 => {
                if on {
                    self.save_cursor();
                    self.switch_screen(true, true);
                } else {
                    self.switch_screen(false, false);
                    self.restore_cursor();
                }
            }
            2026 => self.modes.sync = on,
            2027 => self.modes.grapheme = on && !self.ignore_2027,
            // Input-side and cosmetic modes belong to the real terminal.
            1 | 5 | 9 | 12 | 1000 | 1002 | 1003 | 1004 | 1005 | 1006 | 1007 | 1015 | 1016 | 2004 => {
                self.passthrough.extend_from_slice(format!("\x1b[?{}{}", mode, if on { 'h' } else { 'l' }).as_bytes());
                if on {
                    self.forwarded.insert(mode);
                    if mode == 2004 {
                        self.seen_paste_mode = true;
                    }
                } else {
                    self.forwarded.remove(&mode);
                }
            }
            _ => {}
        }
    }

    /// DECRQM answer: 1 set, 2 reset, 0 not recognised.
    fn private_mode_state(&self, mode: u16) -> u8 {
        let b = |v: bool| if v { 1 } else { 2 };
        match mode {
            6 => b(self.modes.origin),
            7 => b(self.modes.autowrap),
            25 => b(self.modes.cursor_visible),
            47 | 1047 | 1049 => b(self.on_alt),
            2026 => b(self.modes.sync),
            2027 => b(self.modes.grapheme),
            1 | 5 | 9 | 12 | 1000 | 1002 | 1003 | 1004 | 1005 | 1006 | 1007 | 1015 | 1016 | 2004 => {
                b(self.forwarded.contains(&mode))
            }
            _ => 0,
        }
    }

    fn sgr(&mut self, params: &Params) {
        let mut it = params.iter();
        let a = &mut self.cursor.attrs;
        let mut any = false;
        while let Some(p) = it.next() {
            any = true;
            match p[0] {
                0 => *a = Attrs { link: a.link, ..Attrs::default() },
                1 => a.flags |= BOLD,
                2 => a.flags |= DIM,
                3 => a.flags |= ITALIC,
                4 => a.underline = if p.len() > 1 { (p[1] as u8).min(5) } else { 1 },
                5 | 6 => a.flags |= BLINK,
                7 => a.flags |= REVERSE,
                8 => a.flags |= HIDDEN,
                9 => a.flags |= STRIKE,
                21 => a.underline = 2,
                22 => a.flags &= !(BOLD | DIM),
                23 => a.flags &= !ITALIC,
                24 => a.underline = 0,
                25 => a.flags &= !BLINK,
                27 => a.flags &= !REVERSE,
                28 => a.flags &= !HIDDEN,
                29 => a.flags &= !STRIKE,
                30..=37 => a.fg = Color::Indexed((p[0] - 30) as u8),
                38 => {
                    if let Some(c) = extended_color(p, &mut it) {
                        a.fg = c;
                    }
                }
                39 => a.fg = Color::Default,
                40..=47 => a.bg = Color::Indexed((p[0] - 40) as u8),
                48 => {
                    if let Some(c) = extended_color(p, &mut it) {
                        a.bg = c;
                    }
                }
                49 => a.bg = Color::Default,
                53 => a.flags |= OVERLINE,
                55 => a.flags &= !OVERLINE,
                58 => {
                    if let Some(c) = extended_color(p, &mut it) {
                        a.ul = c;
                    }
                }
                59 => a.ul = Color::Default,
                90..=97 => a.fg = Color::Indexed((p[0] - 90 + 8) as u8),
                100..=107 => a.bg = Color::Indexed((p[0] - 100 + 8) as u8),
                _ => {}
            }
        }
        if !any {
            *a = Attrs { link: a.link, ..Attrs::default() };
        }
    }

    fn reply(&mut self, s: &str) {
        self.replies.extend_from_slice(s.as_bytes());
    }

    fn forward_csi(&mut self, params: &Params, intermediates: &[u8], action: char) {
        // Rebuild the sequence: private marker, parameters, intermediates, final.
        let (marker, inter): (&[u8], &[u8]) = match intermediates.first() {
            Some(b) if (0x3c..=0x3f).contains(b) => (&intermediates[..1], &intermediates[1..]),
            _ => (&[], intermediates),
        };
        let out = &mut self.passthrough;
        out.extend_from_slice(b"\x1b[");
        out.extend_from_slice(marker);
        let mut first = true;
        for p in params.iter() {
            if !first {
                out.push(b';');
            }
            first = false;
            for (i, sub) in p.iter().enumerate() {
                if i > 0 {
                    out.push(b':');
                }
                out.extend_from_slice(sub.to_string().as_bytes());
            }
        }
        out.extend_from_slice(inter);
        let mut buf = [0u8; 4];
        out.extend_from_slice(action.encode_utf8(&mut buf).as_bytes());
    }

    fn hyperlink(&mut self, params: &[&[u8]]) {
        // OSC 8 ; params ; URI   (the URI may itself contain ';')
        let id_params = params.get(1).copied().unwrap_or(b"");
        let uri: Vec<u8> = params.iter().skip(2).copied().collect::<Vec<_>>().join(&b';');
        if uri.is_empty() {
            self.cursor.attrs.link = 0;
            return;
        }
        let key = format!("{};{}", String::from_utf8_lossy(id_params), String::from_utf8_lossy(&uri));
        if key.len() > 2048 {
            return;
        }
        let id = match self.links.iter().position(|l| *l == key) {
            Some(i) => i,
            None => {
                if self.links.len() >= MAX_LINKS {
                    // Table full: stop adding links rather than mislabel old ones.
                    self.cursor.attrs.link = 0;
                    return;
                }
                self.links.push(key);
                self.links.len() - 1
            }
        };
        self.cursor.attrs.link = id as u16;
    }

    fn dcs_finish(&mut self) {
        let data = std::mem::take(&mut self.dcs);
        if data.starts_with(b"+q") {
            // XTGETTCAP: the real terminal knows its own capabilities.
            self.passthrough.extend_from_slice(b"\x1bP");
            self.passthrough.extend_from_slice(&data);
            self.passthrough.extend_from_slice(b"\x1b\\");
        } else if let Some(what) = data.strip_prefix(b"$q") {
            // DECRQSS
            let answer = match what {
                b"m" => Some(String::from("0m")),
                b"r" => Some(format!("{};{}r", self.top + 1, self.bottom + 1)),
                b" q" => Some(String::from("0 q")),
                _ => None,
            };
            match answer {
                Some(a) => self.reply(&format!("\x1bP1$r{a}\x1b\\")),
                None => self.reply("\x1bP0$r\x1b\\"),
            }
        }
    }
}

/// Columns a cell takes in the counting of `model`.
fn cell_units(cell: &Cell, model: WidthModel) -> usize {
    use bterm_core::Widths;
    match cell.wide {
        Wide::Spacer => 0,
        Wide::Lead => 2,
        // Every character in the cell, counted the program's way: a cluster
        // like ক্ষ is 2 columns to macOS's C library and 3 to the Windows
        // console.
        Wide::No => {
            let text = cell.text.as_str();
            if text.is_empty() {
                1
            } else {
                text.chars().map(|c| model.char_width(c) as usize).sum()
            }
        }
    }
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|x| x % 8 == 0).collect()
}

/// Parse `38;5;n`, `38;2;r;g;b` and their colon forms.
fn extended_color<'a>(p: &[u16], rest: &mut impl Iterator<Item = &'a [u16]>) -> Option<Color> {
    if p.len() > 1 {
        return match p[1] {
            5 if p.len() >= 3 => Some(Color::Indexed(p[2] as u8)),
            2 if p.len() >= 6 => Some(Color::Rgb(p[3] as u8, p[4] as u8, p[5] as u8)),
            2 if p.len() == 5 => Some(Color::Rgb(p[2] as u8, p[3] as u8, p[4] as u8)),
            _ => None,
        };
    }
    match rest.next()?.first()? {
        5 => Some(Color::Indexed(*rest.next()?.first()? as u8)),
        2 => {
            let r = *rest.next()?.first()? as u8;
            let g = *rest.next()?.first()? as u8;
            let b = *rest.next()?.first()? as u8;
            Some(Color::Rgb(r, g, b))
        }
        _ => None,
    }
}

fn dec_graphics(c: char) -> char {
    match c {
        '`' => '◆',
        'a' => '▒',
        'b' => '␉',
        'c' => '␌',
        'd' => '␍',
        'e' => '␊',
        'f' => '°',
        'g' => '±',
        'h' => '␤',
        'i' => '␋',
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'o' => '⎺',
        'p' => '⎻',
        'q' => '─',
        'r' => '⎼',
        's' => '⎽',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        'y' => '≤',
        'z' => '≥',
        '{' => 'π',
        '|' => '≠',
        '}' => '£',
        '~' => '·',
        _ => c,
    }
}

/// First parameter, with 0 / missing meaning `default`.
fn arg(params: &Params, index: usize, default: usize) -> usize {
    match params.iter().nth(index).and_then(|p| p.first().copied()) {
        Some(0) | None => default,
        Some(v) => v as usize,
    }
}

impl Perform for Term {
    fn print(&mut self, c: char) {
        let c = if self.charsets[self.shift] == Charset::Graphics { dec_graphics(c) } else { c };
        self.last_printed = Some(c);
        self.put_char(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.passthrough.push(0x07),
            0x08 if self.translating() => {
                let n = self.program_col().saturating_sub(1);
                self.move_to_program_col(n);
            }
            0x08 => self.move_left(1),
            0x09 => self.tab_forward(1),
            0x0a..=0x0c => self.linefeed(),
            0x0d => {
                if self.grouping() {
                    self.cursor.y = self.group_head(self.cursor.y);
                }
                self.cursor.x = 0;
                self.cursor.pending_wrap = false;
            }
            0x0e => self.shift = 1,
            0x0f => self.shift = 0,
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let private = intermediates.first().copied();
        match (action, private) {
            ('A', None) => self.move_up(arg(params, 0, 1)),
            ('B', None) | ('e', None) => self.move_down(arg(params, 0, 1)),
            ('C', None) | ('a', None) if self.translating() => {
                let n = self.program_col() + arg(params, 0, 1);
                self.move_to_program_col(n);
            }
            ('D', None) if self.translating() => {
                let n = self.program_col().saturating_sub(arg(params, 0, 1));
                self.move_to_program_col(n);
            }
            ('G', None) | ('`', None) if self.translating() => self.move_to_program_col(arg(params, 0, 1) - 1),
            ('H', None) | ('f', None) if self.translating() => {
                self.goto(0, arg(params, 0, 1) - 1);
                self.move_to_program_col(arg(params, 1, 1) - 1);
            }
            ('X', None) if self.translating() => {
                let (x, y) = (self.cursor.x, self.cursor.y);
                let end = self.col_for_units(y, self.units_before(y, x) + arg(params, 0, 1));
                self.erase_cells(y, x, end.max(x + 1));
                self.cursor.pending_wrap = false;
            }
            ('P', None) if self.translating() => {
                let (x, y) = (self.cursor.x, self.cursor.y);
                let end = self.col_for_units(y, self.units_before(y, x) + arg(params, 0, 1));
                self.delete_chars(end.saturating_sub(x).max(1));
            }
            ('C', None) | ('a', None) => self.move_right(arg(params, 0, 1)),
            ('D', None) => self.move_left(arg(params, 0, 1)),
            ('E', None) => {
                self.move_down(arg(params, 0, 1));
                self.cursor.x = 0;
            }
            ('F', None) => {
                self.move_up(arg(params, 0, 1));
                self.cursor.x = 0;
            }
            ('G', None) | ('`', None) => {
                self.cursor.x = (arg(params, 0, 1) - 1).min(self.cols - 1);
                self.cursor.pending_wrap = false;
            }
            ('H', None) | ('f', None) => self.goto(arg(params, 1, 1) - 1, arg(params, 0, 1) - 1),
            ('d', None) => {
                let x = self.cursor.x;
                self.goto(x, arg(params, 0, 1) - 1);
            }
            ('I', None) => self.tab_forward(arg(params, 0, 1)),
            ('Z', None) => self.tab_backward(arg(params, 0, 1)),
            ('J', None) | ('J', Some(b'?')) => self.erase_display(arg(params, 0, 0)),
            ('K', None) | ('K', Some(b'?')) => self.erase_line(arg(params, 0, 0)),
            ('L', None) => self.insert_lines(arg(params, 0, 1)),
            ('M', None) => self.delete_lines(arg(params, 0, 1)),
            ('P', None) => self.delete_chars(arg(params, 0, 1)),
            ('@', None) => self.insert_chars(arg(params, 0, 1)),
            ('X', None) => {
                let (x, y) = (self.cursor.x, self.cursor.y);
                self.erase_cells(y, x, x + arg(params, 0, 1));
                self.cursor.pending_wrap = false;
            }
            ('S', None) => self.scroll_up(arg(params, 0, 1)),
            ('T', None) => self.scroll_down(arg(params, 0, 1)),
            ('b', None) => {
                if let Some(c) = self.last_printed {
                    for _ in 0..arg(params, 0, 1).min(self.cols * self.rows) {
                        self.put_char(c);
                    }
                }
            }
            ('m', None) => self.sgr(params),
            // XTMODKEYS (CSI > ... m) and its query (CSI ? ... m): keyboard, not ours.
            ('m', Some(b'>')) | ('m', Some(b'?')) => self.forward_csi(params, intermediates, action),
            ('h', Some(b'?')) | ('l', Some(b'?')) => {
                for p in params.iter() {
                    self.set_private_mode(p[0], action == 'h');
                }
            }
            ('h', None) | ('l', None) => {
                for p in params.iter() {
                    match p[0] {
                        4 => self.modes.insert = action == 'h',
                        20 => self.modes.newline = action == 'h',
                        _ => {}
                    }
                }
            }
            ('r', None) => {
                let top = arg(params, 0, 1) - 1;
                let bottom = arg(params, 1, self.rows).min(self.rows) - 1;
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                } else {
                    self.top = 0;
                    self.bottom = self.rows - 1;
                }
                self.goto(0, 0);
            }
            ('s', None) => self.save_cursor(),
            ('u', None) => self.restore_cursor(),
            // Kitty keyboard protocol: push / pop / set / query.
            ('u', Some(b'>')) => {
                self.kitty_keyboard_depth += 1;
                self.forward_csi(params, intermediates, action);
            }
            ('u', Some(b'<')) => {
                self.kitty_keyboard_depth = self.kitty_keyboard_depth.saturating_sub(arg(params, 0, 1) as u32);
                self.forward_csi(params, intermediates, action);
            }
            ('u', Some(b'=')) | ('u', Some(b'?')) => self.forward_csi(params, intermediates, action),
            ('n', None) => match arg(params, 0, 0) {
                5 => self.reply("\x1b[0n"),
                6 => {
                    let (x, y) = self.program_cursor();
                    let y = if self.modes.origin { y.saturating_sub(self.top) } else { y };
                    self.reply(&format!("\x1b[{};{}R", y + 1, x + 1));
                }
                _ => {}
            },
            ('n', Some(b'?')) => {
                if arg(params, 0, 0) == 6 {
                    self.reply(&format!("\x1b[?{};{}R", self.cursor.y + 1, self.cursor.x + 1));
                } else {
                    // Colour scheme and other terminal-level reports.
                    self.forward_csi(params, intermediates, action);
                }
            }
            ('c', None) if arg(params, 0, 0) == 0 => self.reply("\x1b[?62;22c"),
            ('c', Some(b'>')) if arg(params, 0, 0) == 0 => self.reply("\x1b[>1;10;0c"),
            ('q', Some(b' ')) => {
                self.cursor_style_set = arg(params, 0, 0) != 0;
                self.forward_csi(params, intermediates, action);
            }
            ('q', Some(b'>')) => self.reply(&format!("\x1bP>|bTerm {}\x1b\\", env!("CARGO_PKG_VERSION"))),
            ('t', None) => match arg(params, 0, 0) {
                14 => self.reply(&format!("\x1b[4;{};{}t", self.pixel_size.1, self.pixel_size.0)),
                16 => {
                    let (w, h) = self.pixel_size;
                    self.reply(&format!("\x1b[6;{};{}t", h as usize / self.rows, w as usize / self.cols));
                }
                18 => self.reply(&format!("\x1b[8;{};{}t", self.rows, self.cols)),
                22 | 23 => self.forward_csi(params, intermediates, action),
                _ => {}
            },
            ('p', Some(b'!')) => self.soft_reset(),
            ('p', Some(b'?')) if intermediates.get(1) == Some(&b'$') => {
                let mode = arg(params, 0, 0) as u16;
                let state = self.private_mode_state(mode);
                self.reply(&format!("\x1b[?{mode};{state}$y"));
            }
            ('p', Some(b'$')) => {
                let mode = arg(params, 0, 0);
                let state = match mode {
                    4 => 2 - self.modes.insert as u8,
                    20 => 2 - self.modes.newline as u8,
                    _ => 0,
                };
                self.reply(&format!("\x1b[{mode};{state}$y"));
            }
            ('g', None) => match arg(params, 0, 0) {
                0 => {
                    let x = self.cursor.x;
                    self.tabs[x] = false;
                }
                3 => self.tabs.iter_mut().for_each(|t| *t = false),
                _ => {}
            },
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if ignore {
            return;
        }
        match (intermediates.first().copied(), byte) {
            (None, b'7') => self.save_cursor(),
            (None, b'8') => self.restore_cursor(),
            (Some(b'#'), b'8') => {
                let attrs = Attrs::default();
                for row in self.screen_mut().iter_mut() {
                    for cell in &mut row.cells {
                        *cell = Cell { text: CellText::from_char('E'), attrs, wide: Wide::No };
                    }
                    row.dirty = true;
                }
            }
            (None, b'D') => {
                self.cursor.pending_wrap = false;
                self.index();
            }
            (None, b'E') => {
                self.cursor.pending_wrap = false;
                self.index();
                self.cursor.x = 0;
            }
            (None, b'H') => {
                let x = self.cursor.x;
                self.tabs[x] = true;
            }
            (None, b'M') => {
                self.cursor.pending_wrap = false;
                self.reverse_index();
            }
            (None, b'c') => self.full_reset(),
            (None, b'=') => {
                self.keypad_application = true;
                self.passthrough.extend_from_slice(b"\x1b=");
            }
            (None, b'>') => {
                self.keypad_application = false;
                self.passthrough.extend_from_slice(b"\x1b>");
            }
            (Some(slot @ (b'(' | b')' | b'*' | b'+')), set) => {
                let i = match slot {
                    b'(' => 0,
                    b')' => 1,
                    b'*' => 2,
                    _ => 3,
                };
                self.charsets[i] = if set == b'0' { Charset::Graphics } else { Charset::Ascii };
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        let Some(code) = params.first().and_then(|p| std::str::from_utf8(p).ok()) else {
            return;
        };
        let forward = match code {
            "0" | "2" => {
                if let Some(t) = params.get(1) {
                    self.title = String::from_utf8_lossy(t).into_owned();
                }
                true
            }
            "8" => {
                self.hyperlink(params);
                false
            }
            // iTerm2: forward everything except inline images, which would
            // draw over cells we do not know about.
            "1337" => !params.get(1).is_some_and(|p| p.starts_with(b"File=") || p.starts_with(b"MultipartFile")),
            "1" | "4" | "5" | "7" | "9" | "10" | "11" | "12" | "13" | "14" | "15" | "16" | "17" | "19" | "22" | "52"
            | "99" | "104" | "105" | "110" | "111" | "112" | "117" | "119" | "777" => true,
            _ => false,
        };
        if forward && params.iter().map(|p| p.len() + 1).sum::<usize>() <= MAX_STRING {
            let out = &mut self.passthrough;
            out.extend_from_slice(b"\x1b]");
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    out.push(b';');
                }
                out.extend_from_slice(p);
            }
            out.extend_from_slice(if bell_terminated { b"\x07" } else { b"\x1b\\" });
        }
    }

    fn hook(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        self.dcs.clear();
        self.dcs_active = true;
        // Keep enough to recognise the request: intermediates, parameters, final.
        self.dcs.extend_from_slice(intermediates);
        let mut first = true;
        for p in params.iter() {
            if !first {
                self.dcs.push(b';');
            }
            first = false;
            self.dcs.extend_from_slice(p[0].to_string().as_bytes());
        }
        let mut buf = [0u8; 4];
        self.dcs.extend_from_slice(action.encode_utf8(&mut buf).as_bytes());
        // `DCS + q` and `DCS $ q` carry no parameters, so they arrive as "+q" / "$q".
        if self.dcs.first().is_some_and(|b| b.is_ascii_digit()) && matches!(self.dcs.last(), Some(b'q')) {
            // Sixel and friends: not supported, swallow the payload.
            self.dcs_active = false;
        }
    }

    fn put(&mut self, byte: u8) {
        if self.dcs_active && self.dcs.len() < MAX_STRING {
            self.dcs.push(byte);
        }
    }

    fn unhook(&mut self) {
        if self.dcs_active {
            self.dcs_active = false;
            self.dcs_finish();
        }
        self.dcs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(rows: usize, cols: usize) -> (Term, vte::Parser) {
        (Term::new(rows, cols, WidthPolicy::Fixed(WidthModel::Wide), 100), vte::Parser::new())
    }

    fn feed(t: &mut Term, p: &mut vte::Parser, s: &str) {
        p.advance(t, s.as_bytes());
    }

    fn lines(t: &Term) -> Vec<String> {
        t.screen().iter().map(Row::text).collect()
    }

    #[test]
    fn prints_and_wraps() {
        let (mut t, mut p) = term(3, 5);
        feed(&mut t, &mut p, "abcdefg");
        assert_eq!(lines(&t), ["abcde", "fg", ""]);
        assert!(t.screen()[0].wrapped);
        assert_eq!((t.cursor.x, t.cursor.y), (2, 1));
    }

    #[test]
    fn scrolls_into_history() {
        let (mut t, mut p) = term(2, 4);
        feed(&mut t, &mut p, "a\r\nb\r\nc\r\nd");
        assert_eq!(lines(&t), ["c", "d"]);
        assert_eq!(t.history().len(), 2);
        assert_eq!(t.history()[0].to_row(4).text(), "a");
        assert_eq!(t.scrolled_out.len(), 2);
    }

    #[test]
    fn cursor_addressing_and_erase() {
        let (mut t, mut p) = term(3, 10);
        feed(&mut t, &mut p, "hello\x1b[2;3Hxy\x1b[1;2H\x1b[K");
        assert_eq!(lines(&t), ["h", "  xy", ""]);
        feed(&mut t, &mut p, "\x1b[2J");
        assert_eq!(lines(&t), ["", "", ""]);
    }

    #[test]
    fn bangla_marks_follow_the_width_model() {
        let (mut t, mut p) = term(2, 10);
        feed(&mut t, &mut p, "কি");
        // wide: ি has its own cell
        assert_eq!(t.cursor.x, 2);
        let mut t = Term::new(2, 10, WidthPolicy::Fixed(WidthModel::Narrow), 0);
        feed(&mut t, &mut p, "কি ক্ষ");
        assert_eq!(t.cursor.x, 4);
        assert_eq!(t.screen()[0].cells[0].text.as_str(), "কি");
        assert_eq!(t.screen()[0].cells[2].text.as_str(), "ক্");
    }

    #[test]
    fn mode_2027_makes_a_conjunct_one_cell() {
        let (mut t, mut p) = term(2, 10);
        feed(&mut t, &mut p, "\x1b[?2027hস্ত্রী!");
        assert_eq!(t.screen()[0].cells[0].text.as_str(), "স্ত্রী");
        assert_eq!(t.cursor.x, 2);
        feed(&mut t, &mut p, "\x1b[?2027$p");
        assert_eq!(t.replies, b"\x1b[?2027;1$y");
    }

    #[test]
    fn wide_characters_and_overwrite() {
        let (mut t, mut p) = term(1, 6);
        feed(&mut t, &mut p, "日本");
        assert_eq!(t.cursor.x, 4);
        assert_eq!(t.screen()[0].cells[0].wide, Wide::Lead);
        assert_eq!(t.screen()[0].cells[1].wide, Wide::Spacer);
        feed(&mut t, &mut p, "\x1b[1;2Hx");
        assert_eq!(lines(&t), [" x本"]);
    }

    #[test]
    fn alternate_screen_round_trip() {
        let (mut t, mut p) = term(2, 6);
        // Like xterm, entering the alternate screen does not move the cursor.
        feed(&mut t, &mut p, "main\x1b[?1049h\x1b[HALT");
        assert!(t.on_alt());
        assert_eq!(lines(&t), ["ALT", ""]);
        feed(&mut t, &mut p, "\x1b[?1049l");
        assert_eq!(lines(&t), ["main", ""]);
        assert_eq!(t.cursor.x, 4);
    }

    #[test]
    fn scroll_region_and_insert_delete_lines() {
        let (mut t, mut p) = term(4, 4);
        feed(&mut t, &mut p, "1\r\n2\r\n3\r\n4\x1b[2;3r\x1b[2;1H\x1b[M");
        assert_eq!(lines(&t), ["1", "3", "", "4"]);
        feed(&mut t, &mut p, "\x1b[L");
        assert_eq!(lines(&t), ["1", "", "3", "4"]);
    }

    #[test]
    fn sgr_colours() {
        let (mut t, mut p) = term(1, 8);
        feed(&mut t, &mut p, "\x1b[1;38;5;196;48;2;1;2;3mx\x1b[38:2::9:8:7my\x1b[0mz");
        let c = &t.screen()[0].cells;
        assert_eq!(c[0].attrs.fg, Color::Indexed(196));
        assert_eq!(c[0].attrs.bg, Color::Rgb(1, 2, 3));
        assert!(c[0].attrs.flags & BOLD != 0);
        assert_eq!(c[1].attrs.fg, Color::Rgb(9, 8, 7));
        assert_eq!(c[2].attrs, Attrs::default());
    }

    #[test]
    fn queries_are_answered_and_modes_forwarded() {
        let (mut t, mut p) = term(5, 10);
        feed(&mut t, &mut p, "ab\x1b[6n\x1b[c\x1b[?2004h\x1b[?1000h\x1b]0;hi\x07");
        assert_eq!(t.replies, b"\x1b[1;3R\x1b[?62;22c");
        assert_eq!(t.passthrough, b"\x1b[?2004h\x1b[?1000h\x1b]0;hi\x07");
        assert_eq!(t.restore_sequence(), b"\x1b[?1000l\x1b[?2004l");
    }

    #[test]
    fn line_drawing_charset() {
        let (mut t, mut p) = term(1, 6);
        feed(&mut t, &mut p, "\x1b(0lqk\x1b(Bx");
        assert_eq!(lines(&t), ["┌─┐x"]);
    }

    #[test]
    fn history_line_keeps_wide_and_styles() {
        let (mut t, mut p) = term(1, 8);
        feed(&mut t, &mut p, "\x1b[31m日a\x1b[0m b\r\n");
        let row = t.history()[0].to_row(8);
        assert_eq!(row.text(), "日a b");
        assert_eq!(row.cells[0].wide, Wide::Lead);
        assert_eq!(row.cells[0].attrs.fg, Color::Indexed(1));
        assert_eq!(row.cells[4].attrs.fg, Color::Default);
    }

    #[test]
    fn narrowing_rewraps_and_widening_joins_again() {
        let (mut t, mut p) = term(4, 10);
        feed(&mut t, &mut p, "abcdefgh\r\nxy");
        t.resize(4, 4);
        assert_eq!(lines(&t), ["abcd", "efgh", "xy", ""]);
        assert_eq!((t.cursor.x, t.cursor.y), (2, 2));
        t.resize(4, 10);
        assert_eq!(lines(&t), ["abcdefgh", "xy", "", ""]);
        assert_eq!((t.cursor.x, t.cursor.y), (2, 1));
        t.check_invariants().unwrap();
    }

    #[test]
    fn rewrap_keeps_bangla_and_moves_overflow_to_history() {
        let (mut t, mut p) = term(3, 20);
        feed(&mut t, &mut p, "one\r\nআমার সোনার বাংলা\r\n$ ");
        t.resize(3, 8);
        t.check_invariants().unwrap();
        let all: Vec<String> = t.history().iter().map(|h| h.to_row(8).text()).chain(lines(&t)).collect();
        let joined: String = all.join("|");
        assert!(joined.contains("one"), "{joined}");
        assert_eq!(t.cursor.y, 2);
        t.resize(3, 20);
        let all: Vec<String> = t.history().iter().map(|h| h.to_row(20).text()).chain(lines(&t)).collect();
        assert!(all.iter().any(|l| l == "আমার সোনার বাংলা"), "{all:?}");
        assert_eq!(lines(&t).last().unwrap(), "$ ");
    }

    #[test]
    fn narrow_counting_shell_on_a_wide_layout() {
        let (mut t, mut p) = term(2, 30);
        t.set_positions(Some(WidthModel::Narrow));
        // The shell prints "$ কাকা" and believes the cursor is at column 4.
        feed(&mut t, &mut p, "$ কাকা");
        assert_eq!(t.cursor.x, 6); // wide layout: 2 + 4 cells
        // Backspace over one cluster (narrow: one column) lands before it.
        feed(&mut t, &mut p, "\x08");
        assert_eq!(t.cursor.x, 4);
        // Column 5 (1-based) is the end of the text; two left of it is before the first কা.
        feed(&mut t, &mut p, "\x1b[5G\x1b[2D");
        assert_eq!(t.cursor.x, 2);
        // Absolute column 4 (1-based) is after the first কা.
        feed(&mut t, &mut p, "\x1b[4G");
        assert_eq!(t.cursor.x, 4);
        // Erase one character at the cursor erases the whole cluster.
        feed(&mut t, &mut p, "\x1b[X");
        assert_eq!(t.screen()[0].cells[4].text.as_str(), "");
        assert_eq!(t.screen()[0].cells[5].text.as_str(), "");
    }

    /// What the Windows Server 2022 console sent for a long `echo` in a
    /// 40-column window: one unbroken stream, wrapped by the terminal every 40
    /// characters (vowel signs and hasanta count as characters).
    #[test]
    fn console_host_long_line_wraps_where_the_console_counts() {
        let mut t = Term::new(12, 40, WidthPolicy::Fixed(WidthModel::Wide), 100);
        let mut p = vte::Parser::new();
        t.set_console_host(true);
        t.set_positions(Some(WidthModel::Codepoint));
        let prompt = r"D:\a\bterm\bterm\crates\bterm>";
        assert_eq!(prompt.chars().count(), 30);
        let text = "আষাঢ় মেঘে আকাশ কালো বৃষ্টি পড়ে টুপটাপ ক্ষেতের আলে দাঁড়িয়ে দেখি কৃষ্ণচূড়ার ছাপ";
        feed(&mut t, &mut p, &format!("\x1b[2;1H{prompt}echo {text}\r\n{text}\x1b[9;1H{prompt}"));
        // Split the way the console does: every 40 characters.
        let chunks = |s: &str| -> Vec<String> {
            let cs: Vec<char> = s.chars().collect();
            cs.chunks(40).map(|c| c.iter().collect::<String>().trim_end().to_string()).collect()
        };
        let mut want = vec![String::new()];
        want.extend(chunks(&format!("{prompt}echo {text}")));
        want.extend(chunks(text));
        while want.len() < 8 {
            want.push(String::new());
        }
        want.push(prompt.to_string());
        let got: Vec<String> = t.screen()[..9].iter().map(|r| r.text().trim_end().to_string()).collect();
        assert_eq!(got, want);
        assert_eq!((t.cursor.x, t.cursor.y), (t.screen()[8].used(), 8));
    }

    #[test]
    fn resize_keeps_cursor_line() {
        let (mut t, mut p) = term(4, 6);
        feed(&mut t, &mut p, "1\r\n2\r\n3\r\n4");
        t.resize(2, 6);
        assert_eq!(lines(&t), ["3", "4"]);
        assert_eq!(t.cursor.y, 1);
        assert_eq!(t.history().len(), 2);
    }
}
