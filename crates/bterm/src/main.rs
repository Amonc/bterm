//! bTerm — Bangla text that works in any terminal.

mod app;
mod autostart;
mod cell;
mod clipwatch;
mod copy;
mod demo;
mod doctor;
mod font;
mod sys;
mod render;
mod syswidth;
mod term;

use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use bterm_core::{ClusterMap, Scratch, Shaper};

use syswidth::{ActiveWidths, WidthPolicy};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
bTerm — Bangla text that works in any terminal

USAGE
    bterm [OPTIONS] [COMMAND [ARGS...]]   run COMMAND (default: your shell) with Bangla rendering
    bterm encode [OPTIONS] [TEXT...]      turn Unicode Bangla into terminal glyphs (stdin if no TEXT)
    bterm decode [TEXT...]                turn copied glyphs back into Unicode Bangla
    bterm font <install|uninstall|status|export DIR>
    bterm autostart <on|off|status>       start bTerm in every new terminal
    bterm demo                            print a sample to check that the font is picked up
    bterm doctor                          report what bTerm detected about this terminal

OPTIONS
    -w, --width MODEL    how wide the programs you run believe Bangla is:
                           system    ask the C library (default on Linux)
                           narrow    vowel signs take no cell (macOS, vim)
                           wide      spacing vowel signs take a cell (default on macOS)
                           grapheme  one cell per cluster (Neovim 0.11+, Ink)
    -m, --mode MODE      font         draw Bangla with the Bangla Terminal Mono font
                         passthrough  leave Unicode to the terminal, only keep columns aligned
                         auto         font if it is installed, else passthrough (default)
        --history N      lines kept for copy mode (default 10000)
        --prefix KEY     key that starts a bTerm command (default ctrl-])
        --profile P      width model for one program, e.g. --profile nvim=grapheme
                         (built in: vim, less, man and git are wide; also $BTERM_PROFILES)
        --no-profiles    use one width model for every program
        --exact-cursor   do not move the cursor to the start of a cluster

KEYS (inside bTerm, after the prefix key Ctrl-])
    [  copy mode: select text, copies real Unicode Bangla
         arrows/hjkl move · v select · V lines · y copy · q quit
    m  switch font / passthrough      w  cycle width model
    r  redraw the screen              ?  show this list
    Ctrl-]  send a literal Ctrl-]
    -h, --help           show this help
    -V, --version        show the version

FIRST USE
    bterm font install   then restart the terminal and run:   bterm demo
    bterm autostart on   to have bTerm in every new terminal
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("bTerm: {msg}");
            // Started by the autostart block: tell the shell to carry on as a
            // normal shell instead of closing the window.
            let autostarted = std::env::var_os(autostart::MARKER).is_some() && std::env::var_os("BTERM").is_none();
            ExitCode::from(if autostarted { autostart::FAILED } else { 2 })
        }
    }
}

/// Options shared by every sub-command.
struct Options {
    width: WidthPolicy,
    mode: Option<render::RenderMode>,
    history: usize,
    prefix: u8,
    profiles: bool,
    extra_profiles: Vec<String>,
    snap_cursor: bool,
}

fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let mut opts = Options { width: default_width(), mode: None, history: 10_000, prefix: 0x1d, profiles: true, extra_profiles: Vec::new(), snap_cursor: true };
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.into_iter();
    // Options come before the command; everything after it belongs to the command.
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" | "help" => {
                print!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            "-V" | "--version" => {
                println!("bTerm {VERSION} (font map {})", ClusterMap::embedded().id());
                return Ok(ExitCode::SUCCESS);
            }
            "-w" | "--width" => {
                let v = it.next().ok_or("--width needs a value (system, narrow, wide, grapheme)")?;
                opts.width = parse_width(&v)?;
            }
            s if s.starts_with("--width=") => opts.width = parse_width(&s["--width=".len()..])?,
            "-m" | "--mode" => {
                let v = it.next().ok_or("--mode needs a value (auto, font, passthrough)")?;
                opts.mode = parse_mode(&v)?;
            }
            s if s.starts_with("--mode=") => opts.mode = parse_mode(&s["--mode=".len()..])?,
            "--history" => {
                let v = it.next().ok_or("--history needs a number of lines")?;
                opts.history = v.parse().map_err(|_| format!("--history: {v:?} is not a number"))?;
            }
            "--prefix" => {
                let v = it.next().ok_or("--prefix needs a key, e.g. ctrl-]")?;
                opts.prefix = parse_prefix(&v)?;
            }
            "--no-profiles" => opts.profiles = false,
            "--profile" => opts.extra_profiles.push(it.next().ok_or("--profile needs name=model, e.g. nvim=grapheme")?),
            "--exact-cursor" => opts.snap_cursor = false,
            "--encode" => {
                rest.push("encode".into());
                rest.extend(it);
                break;
            }
            "--decode" => {
                rest.push("decode".into());
                rest.extend(it);
                break;
            }
            "--" => {
                rest.push("run".into());
                rest.extend(it);
                break;
            }
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s} (try --help)")),
            _ => {
                rest.push(arg);
                rest.extend(it);
                break;
            }
        }
    }

    syswidth::init_locale();
    let command = rest.first().map(String::as_str).unwrap_or("");
    match command {
        "encode" => cmd_encode(&opts, &rest[1..]),
        "decode" => cmd_decode(&rest[1..]),
        "fix-clipboard" => {
            // One-off: turn bTerm glyphs on the clipboard into Bangla.
            let w = clipwatch::start().ok_or("no clipboard tool available")?;
            std::thread::sleep(std::time::Duration::from_millis(1200));
            drop(w);
            Ok(ExitCode::SUCCESS)
        }
        "font" => cmd_font(&rest[1..]),
        "autostart" => cmd_autostart(&rest[1..]),
        "demo" => {
            let (policy, _) = sub_options(&opts, &rest[1..])?;
            finish_io(demo::print(&ActiveWidths::new(policy)))
        }
        "doctor" => finish_io(doctor::run(&opts.width_for_doctor())),
        _ => {
            let mut command: Vec<String> = if command == "run" { rest[1..].to_vec() } else { rest };
            if command.is_empty() {
                command.push(sys::default_shell());
            }
            // Windows has no foreground process to look at, and the console
            // measures text the same way for every program.
            let profiles = if opts.profiles && cfg!(unix) {
                let mut spec = std::env::var("BTERM_PROFILES").unwrap_or_default();
                for p in &opts.extra_profiles {
                    spec.push(',');
                    spec.push_str(p);
                }
                Some(app::Profiles::load(Some(&spec))?)
            } else {
                None
            };
            let cfg = app::Config {
                command,
                width: opts.width,
                mode: opts.mode,
                history: opts.history,
                prefix: opts.prefix,
                profiles,
                snap_cursor: opts.snap_cursor,
            };
            let code = app::run(cfg).map_err(|e| e.to_string())?;
            Ok(ExitCode::from(code.clamp(0, 255) as u8))
        }
    }
}

fn parse_mode(v: &str) -> Result<Option<render::RenderMode>, String> {
    match v {
        "auto" => Ok(None),
        "font" => Ok(Some(render::RenderMode::Font)),
        "passthrough" | "pass" | "unicode" => Ok(Some(render::RenderMode::Passthrough)),
        _ => Err(format!("unknown mode {v:?} (auto, font, passthrough)")),
    }
}

/// `ctrl-]`, `^]`, `C-b` ... -> the control byte.
fn parse_prefix(v: &str) -> Result<u8, String> {
    let lower = v.to_ascii_lowercase();
    let key = lower.strip_prefix("ctrl-").or_else(|| lower.strip_prefix("c-")).or_else(|| lower.strip_prefix('^'));
    match key.map(str::as_bytes) {
        Some([k]) if (b'a'..=b'z').contains(k) => Ok(k - b'a' + 1),
        Some([k]) if matches!(k, b'[' | b'\\' | b']' | b'^' | b'_') => Ok(k - b'@'),
        _ => Err(format!("cannot use {v:?} as prefix key (try ctrl-] or ctrl-b)")),
    }
}

impl Options {
    fn width_for_doctor(&self) -> WidthPolicy {
        self.width
    }
}

/// The readable layout (one cell per vowel sign) on macOS, where the C
/// library's own answer would squeeze letter and vowel sign into one cell.
/// Elsewhere the C library already gives the readable layout.
fn default_width() -> WidthPolicy {
    // macOS: the C library and the shells disagree, so lay out like glibc and
    // translate per program. Windows: the console counts every character as a
    // cell; bTerm lays out compactly and translates (see app.rs).
    if cfg!(any(target_os = "macos", windows)) {
        WidthPolicy::Fixed(bterm_core::WidthModel::Wide)
    } else {
        WidthPolicy::System
    }
}

fn parse_width(v: &str) -> Result<WidthPolicy, String> {
    WidthPolicy::from_name(v).ok_or_else(|| format!("unknown width model {v:?} (system, narrow, wide, grapheme)"))
}

/// Split leading `-w MODEL` style options off a sub-command's arguments.
fn sub_options(opts: &Options, args: &[String]) -> Result<(WidthPolicy, Vec<String>), String> {
    let mut width = opts.width;
    let mut text = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-w" | "--width" => width = parse_width(it.next().ok_or("--width needs a value")?)?,
            s if s.starts_with("--width=") => width = parse_width(&s["--width=".len()..])?,
            "--" => {
                text.extend(it.cloned());
                break;
            }
            _ => text.push(a.clone()),
        }
    }
    Ok((width, text))
}

fn cmd_encode(opts: &Options, args: &[String]) -> Result<ExitCode, String> {
    let (policy, text) = sub_options(opts, args)?;
    let widths = ActiveWidths::new(policy);
    let shaper = Shaper::default();
    let mut scratch = Scratch::default();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut buf = String::new();
    let mut emit = |line: &str, out: &mut dyn Write| -> io::Result<()> {
        buf.clear();
        bterm_core::encode::encode_into(line, &widths, &shaper, &mut scratch, &mut buf);
        out.write_all(buf.as_bytes())
    };
    let result = (|| -> io::Result<()> {
        if !text.is_empty() {
            emit(&text.join(" "), &mut out)?;
            out.write_all(b"\n")?;
        } else {
            let stdin = io::stdin();
            let mut line = Vec::new();
            let mut input = stdin.lock();
            loop {
                line.clear();
                if input.read_until(b'\n', &mut line)? == 0 {
                    break;
                }
                emit(&String::from_utf8_lossy(&line), &mut out)?;
                if io::stdout().is_terminal() {
                    out.flush()?;
                }
            }
        }
        out.flush()
    })();
    finish_io(result)
}

fn cmd_decode(args: &[String]) -> Result<ExitCode, String> {
    let result = (|| -> io::Result<()> {
        let mut out = io::stdout().lock();
        if !args.is_empty() {
            writeln!(out, "{}", bterm_core::decode(&args.join(" ")))
        } else {
            let mut data = Vec::new();
            io::stdin().lock().read_to_end(&mut data)?;
            out.write_all(bterm_core::decode(&String::from_utf8_lossy(&data)).as_bytes())
        }
    })();
    finish_io(result)
}

/// A closed pipe (`bterm encode | head`) is a normal way to stop, not an error.
fn finish_io(result: io::Result<()>) -> Result<ExitCode, String> {
    match result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(ExitCode::SUCCESS),
        Err(e) => Err(e.to_string()),
    }
}

fn cmd_autostart(args: &[String]) -> Result<ExitCode, String> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    let t = autostart::target()?;
    let file = t.file.display();
    match action {
        "on" | "enable" => {
            let changed = autostart::enable(&t).map_err(|e| format!("could not change {file}: {e}"))?;
            println!("{} {file}", if changed { "autostart is on: added a block to" } else { "autostart was already on in" });
            println!("bTerm starts in every new terminal window. Turn it off with:  bterm autostart off");
            println!("For one window without it, start that shell with BTERM_NO_AUTOSTART=1.");
            Ok(ExitCode::SUCCESS)
        }
        "off" | "disable" => {
            let changed = autostart::disable(&t).map_err(|e| format!("could not change {file}: {e}"))?;
            println!("{} {file}", if changed { "autostart is off: removed the block from" } else { "autostart was not on in" });
            Ok(ExitCode::SUCCESS)
        }
        "status" => {
            println!("autostart is {} ({file})", if autostart::is_on(&t.file) { "on" } else { "off" });
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown autostart action {other:?} (on, off, status)")),
    }
}

fn cmd_font(args: &[String]) -> Result<ExitCode, String> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    match action {
        "install" => {
            let dir = args.get(1).map(PathBuf::from);
            let written = font::install(dir.as_deref()).map_err(|e| format!("could not install the font: {e}"))?;
            for p in &written {
                println!("installed {}", p.display());
            }
            println!();
            if cfg!(windows) {
                println!("In Windows Terminal (1.21 or newer), add the font after your main font:");
                println!("  Settings > Profiles > Defaults > Appearance > Font face:  Cascadia Mono, {}", font::FAMILY);
                println!("Then open a new tab and run:  bterm demo");
            } else {
                println!("Restart your terminal so it sees the new font, then run:  bterm demo");
                println!("If the sample shows boxes, set \"{}\" as the terminal's fallback", font::FAMILY);
                println!("(non-ASCII) font. `bterm doctor` has per-terminal instructions.");
            }
            Ok(ExitCode::SUCCESS)
        }
        "uninstall" | "remove" => {
            let removed = font::uninstall().map_err(|e| format!("could not remove the font: {e}"))?;
            if removed.is_empty() {
                println!("no bterm fonts found in the user font directory");
            }
            for p in &removed {
                println!("removed {}", p.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        "export" => {
            let dir = args.get(1).ok_or("usage: bterm font export DIR")?;
            for p in font::export(&PathBuf::from(dir)).map_err(|e| e.to_string())? {
                println!("wrote {}", p.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        "status" => {
            match font::status() {
                font::Status::Current(p) => println!("{}: installed, matches this bTerm ({})", font::FAMILY, p.display()),
                font::Status::Stale { path, found } => {
                    println!(
                        "{}: installed at {} but built for another bTerm (font map {found}, this bTerm needs {}).",
                        font::FAMILY,
                        path.display(),
                        ClusterMap::embedded().id()
                    );
                    println!("Run `bterm font install` to update it.");
                    return Ok(ExitCode::from(1));
                }
                font::Status::Missing => {
                    println!("{}: not installed. Run `bterm font install`.", font::FAMILY);
                    return Ok(ExitCode::from(1));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown font action {other:?} (install, uninstall, status, export DIR)")),
    }
}
