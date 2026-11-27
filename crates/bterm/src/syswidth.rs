//! Character widths as the programs running inside bTerm see them.
//!
//! Almost every command-line program asks the C library (`wcwidth`) how wide
//! a character is, and the answer for Bangla differs between systems: glibc
//! gives spacing vowel signs one cell, macOS gives them none. bTerm is on the
//! same machine as those programs, so by default it simply asks the same
//! question and always agrees with them.

use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(unix)]
use std::ffi::CStr;

use bterm_core::width::generic_width;
use bterm_core::{WidthModel, Widths};

/// Which width answers the wrapper uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidthPolicy {
    /// Ask the system C library (what bash, ls, git, less ... do).
    System,
    /// One of the fixed models from `bterm-core`.
    Fixed(WidthModel),
}

impl WidthPolicy {
    pub fn from_name(s: &str) -> Option<WidthPolicy> {
        match s {
            "system" | "auto" | "libc" => Some(WidthPolicy::System),
            other => WidthModel::from_name(other).map(WidthPolicy::Fixed),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            WidthPolicy::System => "system",
            WidthPolicy::Fixed(m) => m.name(),
        }
    }
}

/// Make `wcwidth` answer for UTF-8 text. Returns the locale in effect.
#[cfg(windows)]
pub fn init_locale() -> String {
    // Windows has no wcwidth; bTerm uses its own tables there.
    String::from("UTF-8 (Windows)")
}

/// Make `wcwidth` answer for UTF-8 text. Returns the locale in effect.
#[cfg(unix)]
pub fn init_locale() -> String {
    // SAFETY: called once at start-up before any other thread exists.
    unsafe {
        libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
        if !codeset_is_utf8() {
            for name in [c"C.UTF-8", c"en_US.UTF-8", c"UTF-8"] {
                if !libc::setlocale(libc::LC_CTYPE, name.as_ptr()).is_null() && codeset_is_utf8() {
                    break;
                }
            }
        }
        let cur = libc::setlocale(libc::LC_CTYPE, std::ptr::null());
        if cur.is_null() {
            String::from("?")
        } else {
            CStr::from_ptr(cur).to_string_lossy().into_owned()
        }
    }
}

#[cfg(unix)]
unsafe fn codeset_is_utf8() -> bool {
    let p = libc::nl_langinfo(libc::CODESET);
    if p.is_null() {
        return false;
    }
    let s = CStr::from_ptr(p).to_string_lossy();
    s.eq_ignore_ascii_case("UTF-8") || s.eq_ignore_ascii_case("UTF8")
}

/// What the system's `wcwidth` says about Bangla spacing marks, as a model
/// name for display ("narrow" on macOS, "wide" on glibc).
pub fn system_flavour() -> WidthModel {
    if system_wcwidth('\u{09BE}') == Some(1) {
        WidthModel::Wide
    } else {
        WidthModel::Narrow
    }
}

#[cfg(unix)]
extern "C" {
    // POSIX; not exported by the `libc` crate on every platform.
    fn wcwidth(c: libc::wchar_t) -> libc::c_int;
}

#[cfg(windows)]
fn system_wcwidth(c: char) -> Option<u8> {
    // No C-library widths on Windows: report the console's own view, where
    // every Bangla character (marks too) takes a cell.
    (0x0980..=0x09FF).contains(&(c as u32)).then_some(1)
}

#[cfg(unix)]
fn system_wcwidth(c: char) -> Option<u8> {
    // SAFETY: wcwidth only reads locale data.
    let w = unsafe { wcwidth(c as libc::wchar_t) };
    (0..=2).contains(&w).then_some(w as u8)
}

/// [`Widths`] backed by the system C library, with a cache.
pub struct SystemWidths {
    cache: RefCell<HashMap<char, u8>>,
}

impl SystemWidths {
    pub fn new() -> Self {
        SystemWidths { cache: RefCell::new(HashMap::new()) }
    }
}

impl Widths for SystemWidths {
    fn char_width(&self, c: char) -> u8 {
        if c.is_ascii() {
            return if c.is_ascii_control() { 0 } else { 1 };
        }
        if let Some(&w) = self.cache.borrow().get(&c) {
            return w;
        }
        // Characters the C library does not know (new emoji on an old system,
        // or a non-UTF-8 locale) fall back to the Unicode tables.
        let w = system_wcwidth(c).unwrap_or_else(|| generic_width(c));
        self.cache.borrow_mut().insert(c, w);
        w
    }
}

/// The width source selected on the command line.
pub enum ActiveWidths {
    System(SystemWidths),
    Fixed(WidthModel),
}

impl ActiveWidths {
    pub fn new(policy: WidthPolicy) -> Self {
        match policy {
            WidthPolicy::System => ActiveWidths::System(SystemWidths::new()),
            WidthPolicy::Fixed(m) => ActiveWidths::Fixed(m),
        }
    }

    pub fn policy(&self) -> WidthPolicy {
        match self {
            ActiveWidths::System(_) => WidthPolicy::System,
            ActiveWidths::Fixed(m) => WidthPolicy::Fixed(*m),
        }
    }
}

impl Widths for ActiveWidths {
    fn char_width(&self, c: char) -> u8 {
        match self {
            ActiveWidths::System(s) => s.char_width(c),
            ActiveWidths::Fixed(m) => m.char_width(c),
        }
    }

    fn grapheme_clusters(&self) -> bool {
        matches!(self, ActiveWidths::Fixed(WidthModel::Grapheme))
    }
}
