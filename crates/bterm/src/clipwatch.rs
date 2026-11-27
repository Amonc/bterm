//! Make ordinary mouse copy give real Bangla.
//!
//! The terminal copies what it draws, and bTerm draws private-use glyphs, so
//! a normal copy puts glyph codes on the clipboard. While bterm runs, this
//! watcher checks the clipboard twice a second and, when it finds bTerm's
//! glyphs there, replaces them with the Unicode text they stand for. Text
//! without bTerm glyphs is never touched.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

pub struct Watcher {
    stop: Arc<AtomicBool>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn tools() -> Option<(Vec<&'static str>, Vec<&'static str>)> {
    if cfg!(target_os = "macos") {
        return Some((vec!["pbpaste"], vec!["pbcopy"]));
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Some((vec!["wl-paste", "--no-newline"], vec!["wl-copy"]));
    }
    if std::env::var_os("DISPLAY").is_some() {
        return Some((vec!["xclip", "-selection", "clipboard", "-o"], vec!["xclip", "-selection", "clipboard"]));
    }
    None
}

fn run(cmd: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(cmd[0])
        .args(&cmd[1..])
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

fn write(cmd: &[&str], text: &str) -> bool {
    let child = Command::new(cmd[0])
        .args(&cmd[1..])
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let ok = child.stdin.take().map(|mut s| s.write_all(text.as_bytes()).is_ok()).unwrap_or(false);
    ok && child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Start watching; the watcher stops when the returned value is dropped.
/// Returns `None` on SSH sessions (the clipboard is on the other machine) or
/// when no clipboard tool is available.
pub fn start() -> Option<Watcher> {
    if std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some() {
        return None;
    }
    if std::env::var("BTERM_CLIPBOARD").is_ok_and(|v| v == "osc52" || v == "off") {
        return None;
    }
    #[cfg(windows)]
    return start_windows();
    #[allow(unreachable_code)]
    let (paste, copy) = tools()?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    thread::Builder::new()
        .name("bterm-clipboard".into())
        .spawn(move || {
            let mut last: Vec<u8> = Vec::new();
            while !flag.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(500));
                let Some(now) = run(&paste) else { continue };
                if now == last {
                    continue;
                }
                last = now;
                let Ok(text) = std::str::from_utf8(&last) else { continue };
                if !text.chars().any(bterm_core::is_bterm_char) {
                    continue;
                }
                let fixed = bterm_core::decode(text);
                if write(&copy, &fixed) {
                    last = fixed.into_bytes();
                }
            }
        })
        .ok()?;
    Some(Watcher { stop })
}

/// Windows: the clipboard's change counter tells cheaply when to look.
#[cfg(windows)]
fn start_windows() -> Option<Watcher> {
    use crate::sys::clipboard;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    thread::Builder::new()
        .name("bterm-clipboard".into())
        .spawn(move || {
            // Look at what is there already too (as on Unix): `fix-clipboard`
            // relies on it.
            let mut seen = clipboard::sequence().wrapping_sub(1);
            while !flag.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(300));
                let now = clipboard::sequence();
                if now == seen {
                    continue;
                }
                seen = now;
                let Some(text) = clipboard::get() else { continue };
                if !text.chars().any(bterm_core::is_bterm_char) {
                    continue;
                }
                if clipboard::set(&bterm_core::decode(&text)) {
                    seen = clipboard::sequence();
                }
            }
        })
        .ok()?;
    Some(Watcher { stop })
}
