//! `bterm doctor`: what bTerm sees about this machine and terminal, and how to
//! fix the usual problems.

use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use bterm_core::ClusterMap;

use crate::app::{self, Profiles};
use crate::font;
use crate::sys::Console;
use crate::syswidth::{init_locale, system_flavour, WidthPolicy};

pub fn run(policy: &WidthPolicy) -> io::Result<()> {
    let locale = init_locale();
    let mut out = io::stdout().lock();
    let colour = io::stdout().is_terminal();
    let ok = move |b: bool| match (b, colour) {
        (true, true) => "\x1b[32mok\x1b[0m",
        (false, true) => "\x1b[33m!!\x1b[0m",
        (true, false) => "ok",
        (false, false) => "!!",
    };

    writeln!(out, "bTerm {} (font map {})", env!("CARGO_PKG_VERSION"), ClusterMap::embedded().id())?;
    writeln!(out)?;

    // Font
    let status = font::status();
    let font_ok = matches!(status, font::Status::Current(_));
    match &status {
        font::Status::Current(p) => writeln!(out, "[{}] font: {} at {}", ok(true), font::FAMILY, p.display())?,
        font::Status::Stale { path, .. } => {
            writeln!(out, "[{}] font: {} is from another bTerm version ({})", ok(false), font::FAMILY, path.display())?;
            writeln!(out, "     fix: bterm font install, then restart the terminal")?;
        }
        font::Status::Missing => {
            writeln!(out, "[{}] font: {} is not installed", ok(false), font::FAMILY)?;
            writeln!(out, "     fix: bterm font install, then restart the terminal")?;
        }
    }

    // Locale and widths
    if cfg!(windows) {
        let _ = (&locale, system_flavour);
        writeln!(out, "[ok] widths: the Windows console counts every Bangla character as one column; bTerm translates")?;
        let shell = crate::sys::default_shell();
        writeln!(out, "[ok] shell: {shell} (override with BTERM_SHELL)")?;
        if shell.eq_ignore_ascii_case("powershell.exe") {
            writeln!(out, "[{}] Windows PowerShell 5 drops vowel signs from Bangla you type (its line editor is old);", ok(false))?;
            writeln!(out, "     output is fine. For typing Bangla, install PowerShell 7: winget install Microsoft.PowerShell")?;
        }
    } else {
        let utf8 = locale.to_ascii_uppercase().contains("UTF-8") || locale.to_ascii_uppercase().contains("UTF8");
        writeln!(out, "[{}] locale: {}", ok(utf8), locale)?;
        if !utf8 {
            writeln!(out, "     fix: export LANG=en_US.UTF-8 (or another UTF-8 locale)")?;
        }
        writeln!(out, "[ok] width model: {} (this system's C library counts Bangla as \"{}\")",
                 policy.name(), system_flavour().name())?;
        let profiles = Profiles::load(std::env::var("BTERM_PROFILES").ok().as_deref()).unwrap_or_else(|_| Profiles::load(None).unwrap());
        writeln!(out, "     per-program models: {}", profiles.describe())?;
    }

    // Terminal
    let term = std::env::var("TERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    writeln!(out, "[{}] TERM={} TERM_PROGRAM={}", ok(!term.is_empty() && term != "dumb"), term, program)?;
    if std::env::var_os("BTERM").is_some() {
        writeln!(out, "     (running inside bTerm)")?;
    }

    if Console::is_terminal() && std::env::var_os("BTERM").is_none() {
        let mut console = Console::new();
        console.enter_raw()?;
        let probe = app::probe(&console, Duration::from_millis(600));
        console.leave_raw();
        write!(out, "\r")?;
        match probe.glyph_advance {
            Some(1) => writeln!(out, "[{}] the terminal draws bTerm glyphs one cell wide", ok(true))?,
            Some(n) => {
                writeln!(out, "[{}] the terminal draws bTerm glyphs {} cells wide", ok(false), n)?;
                writeln!(out, "     fix: set \"ambiguous width\" / \"treat ambiguous-width characters as\" to narrow (single)")?;
            }
            None => writeln!(out, "[??] the terminal did not answer cursor-position queries")?,
        }
        if let Some(name) = probe.name {
            writeln!(out, "     terminal reports itself as: {name}")?;
        }
    }

    writeln!(out)?;
    writeln!(out, "Setting \"{}\" as the fallback font:", font::FAMILY)?;
    for line in fallback_help(&program) {
        writeln!(out, "  {line}")?;
    }
    if !font_ok {
        writeln!(out)?;
        writeln!(out, "Install the font first: bterm font install")?;
    }
    Ok(())
}

fn fallback_help(program: &str) -> Vec<String> {
    let program = if program.is_empty() && std::env::var_os("WT_SESSION").is_some() { "WindowsTerminal" } else { program };
    let all = [
        ("WindowsTerminal", "Windows Terminal (1.21 or newer): Settings > Profiles > Defaults > Appearance > Font face: Cascadia Mono, Bangla Terminal Mono"),
        ("Apple_Terminal", "Terminal.app: nothing to set; macOS uses installed fonts as fallback automatically."),
        ("iTerm.app", "iTerm2: Settings > Profiles > Text > \"Use a different font for non-ASCII text\" > Bangla Terminal Mono."),
        ("WezTerm", "WezTerm: font = wezterm.font_with_fallback { 'Your Font', 'Bangla Terminal Mono' }"),
        ("ghostty", "Ghostty: add `font-family = Bangla Terminal Mono` after your main font-family line."),
        ("kitty", "kitty: usually automatic; otherwise symbol_map U+100000-U+10FFFD Bangla Terminal Mono"),
        ("vscode", "VS Code: \"terminal.integrated.fontFamily\": \"Your Font, 'Bangla Terminal Mono'\""),
        ("Alacritty", "Alacritty: no fallback setting; on Linux add the font to fontconfig fallbacks."),
        ("gnome", "GNOME Terminal / Konsole: automatic through fontconfig after `bterm font install`."),
    ];
    let mut lines: Vec<String> = all.iter().filter(|(k, _)| program.eq_ignore_ascii_case(k)).map(|(_, v)| v.to_string()).collect();
    if lines.is_empty() {
        lines = all.iter().map(|(_, v)| v.to_string()).collect();
    }
    lines
}
