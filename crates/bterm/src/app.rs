//! The wrapper: run a program on a pty, emulate the terminal it talks to,
//! and draw the result on the real terminal with Bangla as glyphs.

use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bterm_core::WidthModel;

use crate::copy::{self, CopyMode, Outcome};
use crate::font;
use crate::sys::{self, Child, Console, Event, Events};
use crate::render::{RenderMode, Renderer};
use crate::syswidth::{system_flavour, WidthPolicy};
use crate::term::Term;

/// What the user asked for on the command line.
pub struct Config {
    pub command: Vec<String>,
    pub width: WidthPolicy,
    /// `None` = decide automatically.
    pub mode: Option<RenderMode>,
    pub history: usize,
    /// Byte that starts a bTerm command (default Ctrl-]).
    pub prefix: u8,
    /// Follow the foreground program's own idea of widths (vim, less, git ...).
    pub profiles: Option<Profiles>,
    pub snap_cursor: bool,
}

/// Longest we keep reading program output before drawing a frame.
const FRAME_BUDGET: Duration = Duration::from_millis(12);
const FRAME_BYTES: usize = 512 * 1024;
/// Longest an application may hold the screen with synchronized output.
const SYNC_TIMEOUT: Duration = Duration::from_millis(250);

/// What the real terminal told us at start-up.
#[derive(Debug, Default, Clone)]
pub struct Probe {
    /// Cursor position (row, column), zero-based.
    pub cursor: Option<(usize, usize)>,
    /// Columns the terminal advanced for one of our private-use characters.
    pub glyph_advance: Option<usize>,
    /// XTVERSION answer, e.g. `iTerm2 3.5.0`.
    pub name: Option<String>,
    /// How many cursor position reports arrived.
    reports: u8,
    /// Typed-ahead input that arrived while we were waiting for answers.
    pub leftover: Vec<u8>,
    /// Answers that had not arrived when we stopped waiting. They may still
    /// come (a slow link) and must not reach the program as typed input.
    pub missing: LateReplies,
}

/// Start-up answers still owed by the real terminal.
#[derive(Debug, Clone)]
pub struct LateReplies {
    cursor_reports: u8,
    device_attributes: bool,
    until: Instant,
    held: Vec<u8>,
}

impl Default for LateReplies {
    fn default() -> Self {
        LateReplies { cursor_reports: 0, device_attributes: false, until: Instant::now(), held: Vec::new() }
    }
}

impl LateReplies {
    fn expecting(cursor_reports: u8, device_attributes: bool) -> LateReplies {
        LateReplies { cursor_reports, device_attributes, until: Instant::now() + Duration::from_secs(8), held: Vec::new() }
    }

    fn active(&self) -> bool {
        self.cursor_reports > 0 || self.device_attributes || !self.held.is_empty()
    }

    /// Remove late answers from keyboard input; everything else passes.
    fn filter(&mut self, data: &[u8]) -> Vec<u8> {
        let mut input = std::mem::take(&mut self.held);
        input.extend_from_slice(data);
        if Instant::now() >= self.until {
            self.cursor_reports = 0;
            self.device_attributes = false;
            return input;
        }
        let mut out = Vec::with_capacity(input.len());
        let mut i = 0;
        while i < input.len() {
            if input[i] != 0x1b || !(self.cursor_reports > 0 || self.device_attributes) {
                out.push(input[i]);
                i += 1;
                continue;
            }
            let rest = &input[i..];
            // ESC P > | name ESC \  (terminal name)
            if rest.starts_with(b"\x1bP>|") {
                match rest.windows(2).position(|w| w == b"\x1b\\") {
                    Some(end) => {
                        i += end + 2;
                        continue;
                    }
                    None if rest.len() < 256 => {
                        self.held = rest.to_vec();
                        return out;
                    }
                    None => {}
                }
            }
            if rest.len() < 2 || (rest[1] == b'[' && !rest[2..].iter().any(|b| (0x40..=0x7e).contains(b))) || rest == b"\x1bP" || rest == b"\x1bP>" {
                // Possibly the start of an answer: wait for the rest of it.
                if rest.len() < 32 && (rest.len() < 2 || rest[1] == b'[' || rest[1] == b'P') {
                    self.held = rest.to_vec();
                    return out;
                }
            }
            if rest.len() >= 3 && rest[1] == b'[' {
                let body = &rest[2..];
                if let Some(len) = body.iter().position(|b| (0x40..=0x7e).contains(b)) {
                    let (params, fin) = (&body[..len], body[len]);
                    let digits = |p: &[u8]| !p.is_empty() && p.iter().all(|b| b.is_ascii_digit() || *b == b';');
                    let is_cpr = fin == b'R' && digits(params) && params.contains(&b';');
                    let is_da = fin == b'c' && params.first() == Some(&b'?') && digits(&params[1..]);
                    if is_cpr && self.cursor_reports > 0 {
                        self.cursor_reports -= 1;
                        i += 2 + len + 1;
                        continue;
                    }
                    if is_da && self.device_attributes {
                        // The last answer: nothing more is owed.
                        self.device_attributes = false;
                        self.cursor_reports = 0;
                        i += 2 + len + 1;
                        continue;
                    }
                }
            }
            out.push(input[i]);
            i += 1;
        }
        out
    }
}

/// Ask the terminal where the cursor is, how wide it draws our glyphs, and
/// what it calls itself. A DA1 request at the end marks "no more answers".
pub fn probe(console: &Console, timeout: Duration) -> Probe {
    let mut request = Vec::new();
    request.extend_from_slice(b"\x1b[6n"); // cursor position
    request.extend_from_slice(b"\x1b7"); // save cursor
    request.extend_from_slice("\u{100010}".as_bytes()); // one of our glyphs
    request.extend_from_slice(b"\x1b[6n"); // ... and where the cursor went
    request.extend_from_slice(b"\x1b8\x1b[K"); // restore, erase the glyph
    request.extend_from_slice(b"\x1b[>q"); // XTVERSION
    request.extend_from_slice(b"\x1b[c"); // DA1: every terminal answers this
    if console.write_all(&request).is_err() {
        return Probe::default();
    }

    let deadline = Instant::now() + timeout;
    let mut data = Vec::new();
    let mut buf = [0u8; 1024];
    let mut done = false;
    while !done {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match console.read_timeout(&mut buf, left.min(Duration::from_secs(1))) {
            Ok(Some(n)) if n > 0 => data.extend_from_slice(&buf[..n]),
            _ => break,
        }
        done = find_da1(&data).is_some();
    }
    let mut result = parse_probe(&data);
    if !done {
        result.missing = LateReplies::expecting(2 - result.reports.min(2), true);
    }
    result
}

fn find_da1(data: &[u8]) -> Option<usize> {
    let mut i = 0;
    while let Some(p) = data[i..].windows(3).position(|w| w == b"\x1b[?") {
        let start = i + p;
        let body = &data[start + 3..];
        let len = body.iter().position(|b| !(b.is_ascii_digit() || *b == b';'))?;
        if body[len] == b'c' {
            return Some(start + 3 + len + 1);
        }
        i = start + 3;
    }
    None
}

fn parse_probe(data: &[u8]) -> Probe {
    let mut out = Probe::default();
    let mut positions: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] != 0x1b {
            out.leftover.push(data[i]);
            i += 1;
            continue;
        }
        let rest = &data[i..];
        if rest.starts_with(b"\x1bP") {
            // DCS ... ST
            let end = rest.windows(2).position(|w| w == b"\x1b\\");
            let Some(end) = end else { break };
            if let Some(body) = rest[2..end].strip_prefix(b">|") {
                out.name = Some(String::from_utf8_lossy(body).into_owned());
            }
            i += end + 2;
            continue;
        }
        if rest.starts_with(b"\x1b[") {
            let body = &rest[2..];
            let Some(len) = body.iter().position(|b| (0x40..=0x7e).contains(b)) else { break };
            let (params, fin) = (&body[..len], body[len]);
            let is_reply = match fin {
                b'R' => {
                    let mut nums = params.split(|b| *b == b';').map(|n| std::str::from_utf8(n).ok()?.parse::<usize>().ok());
                    if let (Some(Some(r)), Some(Some(c))) = (nums.next(), nums.next()) {
                        positions.push((r.saturating_sub(1), c.saturating_sub(1)));
                        true
                    } else {
                        false
                    }
                }
                b'c' => params.first() == Some(&b'?'),
                _ => false,
            };
            if !is_reply {
                // A key the user pressed meanwhile (arrow keys and the like).
                out.leftover.extend_from_slice(&rest[..2 + len + 1]);
            }
            i += 2 + len + 1;
            continue;
        }
        out.leftover.push(data[i]);
        i += 1;
    }
    out.cursor = positions.first().copied();
    out.reports = positions.len().min(255) as u8;
    if let [a, b, ..] = positions[..] {
        if a.0 == b.0 && b.1 >= a.1 {
            out.glyph_advance = Some(b.1 - a.1);
        }
    }
    out
}

/// Programs that measure text with their own tables instead of asking the
/// C library, and the model those tables amount to for Bangla.
///
/// Measured, not assumed: on macOS the C library gives বাংলা 2 cells while
/// vim 9.1, less 668 and git 2.54 all give it 5, so without this the screen
/// drifts as soon as one of them positions the cursor. On glibc systems the
/// C library already agrees with them and these entries change nothing.
const BUILTIN_PROFILES: &[(&str, WidthModel)] = &[
    ("vim", WidthModel::Wide),
    ("vi", WidthModel::Wide),
    ("view", WidthModel::Wide),
    ("vimdiff", WidthModel::Wide),
    ("rvim", WidthModel::Wide),
    ("ex", WidthModel::Wide),
    ("nvim", WidthModel::Wide),
    ("less", WidthModel::Wide),
    ("more", WidthModel::Wide),
    ("man", WidthModel::Wide),
    ("git", WidthModel::Wide),
];

/// Per-program width models: the built-in table plus `BTERM_PROFILES`
/// (`name=model,name=model`; the model `system` removes an entry).
pub struct Profiles {
    table: Vec<(String, Option<WidthModel>)>,
}

impl Profiles {
    pub fn load(extra: Option<&str>) -> Result<Profiles, String> {
        let mut table: Vec<(String, Option<WidthModel>)> =
            BUILTIN_PROFILES.iter().map(|(n, m)| (n.to_string(), Some(*m))).collect();
        for item in extra.unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, model) = item.split_once('=').ok_or_else(|| format!("profile {item:?} is not name=model"))?;
            let model = match model {
                "system" | "none" => None,
                m => Some(WidthModel::from_name(m).ok_or_else(|| format!("profile {item:?}: unknown model {m:?}"))?),
            };
            table.retain(|(n, _)| n != name);
            table.push((name.to_string(), model));
        }
        Ok(Profiles { table })
    }

    /// Programs that lay text out the readable way but count cursor columns
    /// the narrow way. On macOS that is every shell: zsh carries its own
    /// tables, and bash/sh ask the C library, which counts narrow there.
    pub fn positions(&self, program: &str) -> Option<WidthModel> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        let name = program.rsplit('/').next().unwrap_or(program).trim_start_matches('-');
        matches!(name, "zsh" | "bash" | "sh" | "dash" | "ksh" | "tcsh" | "csh").then_some(WidthModel::Narrow)
    }

    pub fn lookup(&self, program: &str) -> Option<WidthModel> {
        let name = program.rsplit('/').next().unwrap_or(program);
        self.table.iter().find(|(n, _)| n == name).and_then(|(_, m)| *m)
    }

    pub fn describe(&self) -> String {
        self.table
            .iter()
            .map(|(n, m)| format!("{n}={}", m.map_or("system", WidthModel::name)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(PartialEq)]
enum InputState {
    Normal,
    AfterPrefix,
}

pub struct App {
    cfg: Config,
    console: Console,
    events: Events,
    child: Child,
    term: Term,
    parser: vte::Parser,
    renderer: Renderer,
    to_child: Vec<u8>,
    out: Vec<u8>,
    input: InputState,
    in_paste: bool,
    paste_tail: Vec<u8>,
    exit_code: Option<i32>,
    flash_until: Option<Instant>,
    flash_text: String,
    last_profile_check: Instant,
    /// When program output was last read.
    last_output: Instant,
    foreground: String,
    /// Copy mode, while the user is selecting text.
    copy: Option<CopyMode>,
    late: LateReplies,
    /// `BTERM_TRACE=<file>`: everything the program writes, for diagnosis.
    trace: Option<std::fs::File>,
}

impl App {
    /// Keyboard input from the real terminal. Returns true when the screen
    /// needs drawing because of it.
    fn handle_input(&mut self, data: &[u8]) -> bool {
        let filtered;
        let data = if self.late.active() {
            filtered = self.late.filter(data);
            &filtered[..]
        } else {
            data
        };
        if let Some(copy) = self.copy.as_mut() {
            match copy.input(data) {
                Outcome::Continue => {}
                Outcome::Quit => self.leave_copy_mode(None),
                Outcome::Copy(text) => self.leave_copy_mode(Some(text)),
            }
            return true;
        }
        for (i, &b) in data.iter().enumerate() {
            // Never interpret bytes inside a bracketed paste.
            self.paste_tail.push(b);
            if self.paste_tail.len() > 6 {
                self.paste_tail.remove(0);
            }
            if self.paste_tail.ends_with(b"\x1b[200~") {
                self.in_paste = true;
            } else if self.paste_tail.ends_with(b"\x1b[201~") {
                self.in_paste = false;
            }
            match self.input {
                InputState::Normal => {
                    if b == self.cfg.prefix && !self.in_paste {
                        self.input = InputState::AfterPrefix;
                    } else {
                        self.to_child.push(b);
                    }
                }
                InputState::AfterPrefix => {
                    self.input = InputState::Normal;
                    self.command(b);
                    if self.copy.is_some() {
                        // Keys typed right after entering copy mode belong to it.
                        let rest = data[i + 1..].to_vec();
                        if !rest.is_empty() {
                            self.handle_input(&rest);
                        }
                        return true;
                    }
                }
            }
        }
        false
    }

    fn leave_copy_mode(&mut self, copied: Option<String>) {
        self.copy = None;
        self.renderer.overlay_closed(&mut self.term);
        // Put the program's screen back first, then report on top of it.
        self.frame();
        if let Some(text) = copied {
            let native = copy::to_clipboard(&text, &mut self.out);
            let n = text.chars().count();
            let how = if native { "" } else { " via OSC 52" };
            self.flash(&format!("bTerm: copied {n} character{}{how}", if n == 1 { "" } else { "s" }));
        }
    }

    /// A key pressed after the prefix.
    fn command(&mut self, key: u8) {
        match key {
            k if k == self.cfg.prefix => self.to_child.push(k),
            b'm' => {
                self.renderer.mode = match self.renderer.mode {
                    RenderMode::Font => RenderMode::Passthrough,
                    RenderMode::Passthrough => RenderMode::Font,
                };
                self.term.damage_all = true;
                self.flash(&format!("bTerm: render mode {}", self.renderer.mode.name()));
            }
            b'w' => {
                let next = match self.term.width_policy() {
                    WidthPolicy::System => WidthPolicy::Fixed(WidthModel::Narrow),
                    WidthPolicy::Fixed(WidthModel::Narrow) => WidthPolicy::Fixed(WidthModel::Wide),
                    WidthPolicy::Fixed(WidthModel::Wide) => WidthPolicy::Fixed(WidthModel::Grapheme),
                    WidthPolicy::Fixed(WidthModel::Grapheme | WidthModel::Codepoint) => WidthPolicy::System,
                };
                self.term.set_width_policy(next);
                self.flash(&format!("bTerm: width model {} (applies to new output)", describe_policy(next)));
            }
            b'r' | b'l' => {
                self.renderer.invalidate();
                self.term.damage_all = true;
            }
            b'[' | b'c' => {
                self.flash_until = None;
                self.copy = Some(CopyMode::new(&self.term));
            }
            b'?' | b'h' => {
                let p = prefix_name(self.cfg.prefix);
                self.flash(&format!("bTerm: {p} [ copy · {p} m mode · {p} w widths · {p} r redraw · {p} {p} send {p}"));
            }
            other => {
                // Not ours: give both keys to the program.
                self.to_child.push(self.cfg.prefix);
                self.to_child.push(other);
            }
        }
    }

    fn flash(&mut self, message: &str) {
        self.renderer.flash(message, &mut self.out);
        self.flash_text = message.to_string();
        self.flash_until = Some(Instant::now() + Duration::from_millis(1800));
    }

    /// Switch width model to match the program the user is looking at.
    fn update_profile(&mut self) {
        let Some(profiles) = &self.cfg.profiles else { return };
        if self.last_profile_check.elapsed() < Duration::from_millis(20) && !self.foreground.is_empty() {
            return;
        }
        self.last_profile_check = Instant::now();
        // No foreground process (it already exited): keep the current model.
        let Some(name) = self.child.foreground_process() else { return };
        if name == self.foreground {
            return;
        }
        let next = profiles.lookup(&name);
        // A program that just exited may still have output on its way through
        // the pty (git log is often gone before its last lines are read). Keep
        // its width model until that output has stopped arriving.
        if self.term.profile().is_some() && next != self.term.profile()
            && self.last_output.elapsed() < Duration::from_millis(60)
        {
            return;
        }
        self.term.set_profile(next);
        self.term.set_positions(profiles.positions(&name));
        self.foreground = name;
    }

    fn resize(&mut self) {
        let Some(size) = self.console.size() else { return };
        let (rows, cols) = (size.rows as usize, size.cols as usize);
        if rows == self.term.rows() && cols == self.term.cols() {
            return;
        }
        self.term.resize(rows, cols);
        self.term.pixel_size = (size.xpixel, size.ypixel);
        self.renderer.resize(rows, cols);
        self.child.resize(size);
    }

    fn frame(&mut self) {
        self.out.append(&mut self.term.passthrough);
        if let Some(copy) = self.copy.as_mut() {
            let (rows, cursor) = copy.view();
            self.renderer.render(&mut self.term, Some((&rows, cursor)), &mut self.out);
        } else {
            self.renderer.render(&mut self.term, None, &mut self.out);
            if self.flash_until.is_some() {
                // Keep the notice on top of what was just drawn.
                self.renderer.flash(&self.flash_text, &mut self.out);
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.out.is_empty() {
            self.console.write_all(&self.out)?;
            self.out.clear();
        }
        Ok(())
    }
}

fn prefix_name(prefix: u8) -> String {
    match prefix {
        0x1d => "Ctrl-]".into(),
        0x1c => "Ctrl-\\".into(),
        1..=26 => format!("Ctrl-{}", (prefix + b'a' - 1) as char),
        _ => format!("0x{prefix:02x}"),
    }
}

fn describe_policy(p: WidthPolicy) -> String {
    match p {
        WidthPolicy::System => format!("system ({})", system_flavour().name()),
        WidthPolicy::Fixed(m) => m.name().to_string(),
    }
}

/// Run `cfg.command` under bterm. Returns the program's exit code.
pub fn run(cfg: Config) -> io::Result<i32> {
    if !Console::is_terminal() || std::env::var_os("BTERM").is_some() {
        // Nothing to draw on (a pipe), or already inside bTerm: just run it.
        return sys::run_directly(&cfg.command);
    }
    let mut console = Console::new();
    let size = console.size().ok_or_else(|| io::Error::other("cannot read the terminal size"))?;
    let (rows, cols) = (size.rows as usize, size.cols as usize);

    let font_state = font::status();
    let local = std::env::var_os("SSH_CONNECTION").is_none() && std::env::var_os("SSH_TTY").is_none();
    // Without the font there is nothing to draw glyphs with. On this machine
    // we can tell; over SSH the font lives on the user's own computer.
    let mode = cfg.mode.unwrap_or(if local && font_state == font::Status::Missing {
        RenderMode::Passthrough
    } else {
        RenderMode::Font
    });

    let events = Events::new()?;
    console.enter_raw()?;
    let probed = probe(&console, Duration::from_millis(700));

    let mut term = Term::new(rows, cols, cfg.width, cfg.history);
    term.pixel_size = (size.xpixel, size.ypixel);
    let mut renderer = Renderer::new(rows, cols, mode);
    renderer.snap_cursor = cfg.snap_cursor;

    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"\x1b[22;0t"); // remember the window title
    match probed.cursor {
        // Carry on right where the shell left off: rows above the cursor keep
        // whatever they show and scroll away naturally.
        Some((row, col)) if row < rows => {
            let start = if col > 0 && row + 1 < rows {
                out.extend_from_slice(b"\r\n");
                row + 1
            } else if col > 0 {
                out.extend_from_slice(b"\r\n");
                row
            } else {
                row
            };
            term.start_at(start);
            renderer.assume_inline(start);
        }
        _ => {
            // Unknown cursor: push the old screen into scrollback and start clean.
            out.extend_from_slice(format!("\x1b[{rows};1H").as_bytes());
            out.extend(std::iter::repeat_n(b'\n', rows.saturating_sub(1)));
            out.extend_from_slice(b"\x1b[H");
            renderer.assume_blank();
        }
    }
    console.write_all(&out)?;
    out.clear();

    let mut env = vec![
        ("BTERM".to_string(), env!("CARGO_PKG_VERSION").to_string()),
        ("BTERM_WIDTH".to_string(), describe_policy(cfg.width)),
    ];
    match std::env::var("TERM") {
        Ok(t) if !t.is_empty() && t != "dumb" => {}
        _ => env.push(("TERM".to_string(), "xterm-256color".to_string())),
    }
    let child = Child::spawn(&cfg.command, size, &console, &env, &events)?;

    let mut app = App {
        cfg,
        console,
        events,
        child,
        term,
        parser: vte::Parser::new(),
        renderer,
        to_child: probed.leftover.clone(),
        out,
        input: InputState::Normal,
        in_paste: false,
        paste_tail: Vec::new(),
        exit_code: None,
        flash_until: None,
        flash_text: String::new(),
        last_profile_check: Instant::now(),
        last_output: Instant::now(),
        foreground: String::new(),
        copy: None,
        late: probed.missing.clone(),
        trace: std::env::var_os("BTERM_TRACE").and_then(|p| std::fs::File::create(p).ok()),
    };

    // Until bTerm can see which program is in front, assume the one it started.
    if let Some(profiles) = &app.cfg.profiles {
        let first = app.cfg.command[0].clone();
        app.term.set_profile(profiles.lookup(&first));
        app.term.set_positions(profiles.positions(&first));
        app.foreground = first.rsplit('/').next().unwrap_or(&first).to_string();
    }
    // BTERM_CONSOLE_HOST=1 behaves as on Windows anywhere (for tests that
    // replay what the Windows console sends).
    if cfg!(windows) || std::env::var_os("BTERM_CONSOLE_HOST").is_some() {
        // Everything reaches bTerm through the Windows console, which counts
        // every character as one column and wraps at its own margin.
        app.term.set_console_host(true);
        app.term.set_positions(Some(WidthModel::Codepoint));
        // The console measures the text, not a C library: lay out with a
        // fixed model and translate.
        if app.term.width_policy() == WidthPolicy::System {
            app.term.set_width_policy(WidthPolicy::Fixed(WidthModel::Wide));
        }
    }

    if mode == RenderMode::Passthrough && app.cfg.mode.is_none() {
        app.flash("bTerm: font not installed, showing unshaped text. Run: bterm font install");
        app.flash_until = Some(Instant::now() + Duration::from_millis(4000));
    } else if probed.glyph_advance == Some(2) {
        app.flash("bTerm: this terminal draws private-use characters double-width; set ambiguous width to narrow");
        app.flash_until = Some(Instant::now() + Duration::from_millis(5000));
    }
    app.flush()?;

    // A bug must never leave the user's terminal in raw mode on the alternate
    // screen: catch panics, restore everything, then report.
    static PANIC: Mutex<Option<String>> = Mutex::new(None);
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut slot) = PANIC.lock() {
            *slot = Some(info.to_string());
        }
    }));
    let _clipboard = crate::clipwatch::start();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| event_loop(&mut app)));

    // Leave the real terminal as we found it.
    let bye = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut bye = Vec::new();
        bye.append(&mut app.term.passthrough);
        bye.extend_from_slice(&app.term.restore_sequence());
        app.renderer.finish(&app.term, &mut bye);
        bye.extend_from_slice(b"\x1b[23;0t");
        bye
    }))
    .unwrap_or_else(|_| EMERGENCY_RESET.to_vec());
    let _ = app.console.write_all(&bye);
    app.console.leave_raw();
    std::panic::set_hook(previous_hook);
    app.child.close();

    let result = match result {
        Ok(r) => r,
        Err(_) => {
            let what = PANIC.lock().ok().and_then(|mut s| s.take()).unwrap_or_else(|| "unknown error".into());
            app.child.hangup();
            return Err(io::Error::other(format!(
                "internal error, the session was closed.\n  {what}\n  Please report this at https://github.com/Amonc/bterm/issues"
            )));
        }
    };
    result?;

    Ok(app.exit_code.unwrap_or_else(|| {
        // The pty closed before the child was reaped: wait for it briefly.
        for _ in 0..50 {
            if let Some(code) = app.child.try_wait() {
                return code;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        0
    }))
}

/// Used only if building the proper farewell sequence itself fails.
const EMERGENCY_RESET: &[u8] =
    b"\x1b[?2026l\x1b[?1049l\x1b[m\x1b]8;;\x1b\\\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\x1b[?2004l\x1b[?1l\x1b>\x1b[0 q\r\n";

fn event_loop(app: &mut App) -> io::Result<()> {
    let mut frame_due = false;
    let mut frame_started = Instant::now();
    let mut frame_bytes = 0usize;
    let mut sync_since: Option<Instant> = None;
    let mut child_gone_at: Option<Instant> = None;

    loop {
        let timeout = if frame_due {
            Duration::ZERO
        } else if child_gone_at.is_some() {
            Duration::from_millis(40)
        } else if let Some(t) = app.flash_until {
            t.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_secs(2))
        } else if sync_since.is_some() {
            SYNC_TIMEOUT
        } else {
            Duration::from_secs(1)
        };
        // The program's output waits while the user is selecting text.
        let events = app.events.wait(&app.child, timeout, app.copy.is_none(), !app.to_child.is_empty())?;
        let idle = events.is_empty();

        // --- terminal, keyboard and signals ----------------------------------
        let mut output = Vec::new();
        let mut eof = false;
        for event in events {
            match event {
                Event::Resized => {
                    if app.copy.take().is_some() {
                        app.renderer.overlay_closed(&mut app.term);
                    }
                    app.resize();
                    frame_due = true;
                }
                Event::ChildExited => {
                    if app.exit_code.is_none() {
                        app.exit_code = app.child.try_wait();
                        if app.exit_code.is_some() {
                            child_gone_at = Some(Instant::now());
                        }
                    }
                }
                Event::Resume => {
                    // Back from a stop: the terminal may be in any state.
                    app.renderer.invalidate();
                    app.term.damage_all = true;
                    frame_due = true;
                }
                Event::Terminate(code) => {
                    app.child.hangup();
                    app.exit_code = Some(code);
                    return Ok(());
                }
                Event::InputClosed => {
                    // The real terminal went away.
                    app.child.hangup();
                    app.exit_code = Some(129);
                    return Ok(());
                }
                Event::Input(data) => {
                    if app.handle_input(&data) {
                        frame_due = true;
                    }
                    if !app.out.is_empty() {
                        app.flush()?;
                    }
                }
                Event::Output(data) => output.push(data),
                Event::OutputClosed => eof = true,
            }
        }

        // --- to the program ----------------------------------------------------
        if !app.term.replies.is_empty() {
            app.to_child.append(&mut app.term.replies);
        }
        if !app.to_child.is_empty() {
            let n = app.child.write(&app.to_child)?;
            app.to_child.drain(..n);
        }

        // --- from the program --------------------------------------------------
        for data in output {
            if !frame_due {
                frame_started = Instant::now();
                frame_bytes = 0;
            }
            // Widths are decided as text is laid out, so know who is
            // writing before interpreting what was written.
            app.update_profile();
            // A shell's line editor turns line buffering off while it
            // reads a command; a command printing output has it on.
            let editing = app.child.line_editing().unwrap_or(true);
            app.term.set_editing(editing);
            if let Some(f) = app.trace.as_mut() {
                use std::io::Write;
                let _ = f.write_all(&data);
            }
            app.parser.advance(&mut app.term, &data);
            app.last_output = Instant::now();
            frame_bytes += data.len();
            frame_due = true;
            if child_gone_at.is_some() {
                child_gone_at = Some(Instant::now());
            }
            if !app.term.replies.is_empty() {
                app.to_child.append(&mut app.term.replies);
            }
        }

        // --- draw ---------------------------------------------------------------
        if let Some(t) = app.flash_until {
            if Instant::now() >= t {
                app.flash_until = None;
                frame_due = true;
            }
        }
        if frame_due {
            let more = app.events.output_pending();
            let within_budget = frame_started.elapsed() < FRAME_BUDGET && frame_bytes < FRAME_BYTES;
            // Applications that bracket their updates get them drawn in one go.
            if app.term.modes.sync {
                let since = *sync_since.get_or_insert_with(Instant::now);
                if since.elapsed() < SYNC_TIMEOUT && !eof {
                    continue;
                }
            }
            sync_since = None;
            if !(more && within_budget) || eof {
                app.frame();
                app.flush()?;
                frame_due = false;
            }
        } else if idle {
            app.update_profile();
        }

        if eof {
            if app.exit_code.is_none() {
                app.exit_code = app.child.try_wait();
            }
            return Ok(());
        }
        // The program exited but something still holds the pty open
        // (a background job): stop once the output has gone quiet.
        if let Some(t) = child_gone_at {
            if t.elapsed() > Duration::from_millis(120) {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_answers_are_parsed() {
        let p = parse_probe(b"\x1b[12;1R\x1b[12;2R\x1bP>|iTerm2 3.5\x1b\\\x1b[?62;4c");
        assert_eq!(p.cursor, Some((11, 0)));
        assert_eq!(p.glyph_advance, Some(1));
        assert_eq!(p.name.as_deref(), Some("iTerm2 3.5"));
        assert!(p.leftover.is_empty());
        // keys typed meanwhile are kept, in order
        let p = parse_probe(b"l\x1b[5;1Rs\x1b[A\x1b[5;3R\x1b[?1;2c");
        assert_eq!(p.leftover, b"ls\x1b[A");
        assert_eq!(p.glyph_advance, Some(2));
    }

    #[test]
    fn late_answers_never_reach_the_program() {
        let mut late = LateReplies::expecting(2, true);
        assert!(late.active());
        assert_eq!(late.filter(b"ls\x1b[3;1R -l"), b"ls -l");
        // split across reads
        assert_eq!(late.filter(b"a\x1b[3;"), b"a");
        assert_eq!(late.filter(b"2Rb"), b"b");
        assert_eq!(late.filter(b"\x1bP>|kitty(0.3)\x1b\\\x1b[?62;c!"), b"!");
        assert!(!late.active());
        // afterwards nothing is touched, not even something that looks alike
        assert_eq!(late.filter(b"\x1b[3;1R"), b"\x1b[3;1R");
    }

    #[test]
    fn late_filter_leaves_real_keys_alone() {
        let mut late = LateReplies::expecting(2, true);
        assert_eq!(late.filter(b"\x1b[A\x1b[B\x1bOP\x1b[200~x\x1b[201~"), b"\x1b[A\x1b[B\x1bOP\x1b[200~x\x1b[201~");
        // a lone Escape is held only until the next byte shows what it is
        assert_eq!(late.filter(b"\x1b"), b"");
        assert_eq!(late.filter(b"x"), b"\x1bx");
    }

    #[test]
    fn profiles_can_be_extended_and_removed() {
        let p = Profiles::load(Some("nvim=grapheme, less=system ,emacs=wide")).unwrap();
        assert_eq!(p.lookup("/usr/bin/nvim"), Some(WidthModel::Grapheme));
        assert_eq!(p.lookup("less"), None);
        assert_eq!(p.lookup("emacs"), Some(WidthModel::Wide));
        assert_eq!(p.lookup("vim"), Some(WidthModel::Wide));
        assert_eq!(p.lookup("zsh"), None);
        assert!(Profiles::load(Some("x")).is_err());
        assert!(Profiles::load(Some("x=huge")).is_err());
    }
}
