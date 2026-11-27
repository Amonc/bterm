//! End-to-end on Windows: bterm.exe runs inside a pseudo console of our own
//! (standing in for Windows Terminal), we type into it like a user, and read
//! back what the console would show. bTerm's glyphs are turned back into
//! Bangla with `bterm_core::decode` before comparing.
#![cfg(windows)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

struct Session {
    hpc: HPCON,
    input: HANDLE,
    process: HANDLE,
    parser: Arc<Mutex<vt100::Parser>>,
    #[allow(dead_code)]
    raw: Arc<Mutex<Vec<u8>>>,
    _done: Receiver<()>,
    trace: std::path::PathBuf,
}

#[derive(Clone, Copy)]
struct H(HANDLE);
unsafe impl Send for H {}

impl Session {
    fn start(name: &str, args: &[&str], rows: u16, cols: u16) -> Session {
        // What the program sends bTerm is recorded, and shown if a test fails.
        let trace = std::env::temp_dir().join(format!("bterm-trace-{name}.bin"));
        std::env::set_var("BTERM_TRACE", &trace);
        let exe = env!("CARGO_BIN_EXE_bterm");
        let mut cmd = format!("\"{exe}\"");
        for a in args {
            if a.contains(' ') {
                cmd.push_str(&format!(" \"{a}\""));
            } else {
                cmd.push(' ');
                cmd.push_str(a);
            }
        }
        unsafe {
            let (mut in_r, mut in_w, mut out_r, mut out_w): (HANDLE, HANDLE, HANDLE, HANDLE) = (null_mut(), null_mut(), null_mut(), null_mut());
            assert!(CreatePipe(&mut in_r, &mut in_w, null(), 0) != 0);
            assert!(CreatePipe(&mut out_r, &mut out_w, null(), 0) != 0);
            let mut hpc: HPCON = 0;
            assert_eq!(CreatePseudoConsole(COORD { X: cols as i16, Y: rows as i16 }, in_r, out_w, 0, &mut hpc), 0);
            CloseHandle(in_r);
            CloseHandle(out_w);

            let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 1000)));
            let raw = Arc::new(Mutex::new(Vec::new()));
            let (tx, done) = mpsc::channel();
            let (p2, r2, out) = (parser.clone(), raw.clone(), H(out_r));
            std::thread::spawn(move || {
                let out = out;
                let mut buf = vec![0u8; 65536];
                loop {
                    let mut n = 0u32;
                    if ReadFile(out.0, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) == 0 || n == 0 {
                        break;
                    }
                    p2.lock().unwrap().process(&buf[..n as usize]);
                    r2.lock().unwrap().extend_from_slice(&buf[..n as usize]);
                }
                let _ = tx.send(());
            });

            let mut size = 0usize;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            let mut attr = vec![0u8; size];
            let list = attr.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            assert!(InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0);
            assert!(UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, hpc as *const c_void, std::mem::size_of::<HPCON>(), null_mut(), null()) != 0);
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
            si.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
            si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
            si.lpAttributeList = list;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut wide: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
            assert!(CreateProcessW(null(), wide.as_mut_ptr(), null(), null(), 0, EXTENDED_STARTUPINFO_PRESENT, null(), null(), &si.StartupInfo, &mut pi) != 0, "cannot start {cmd}");
            CloseHandle(pi.hThread);
            Session { hpc, input: in_w, process: pi.hProcess, parser, raw, _done: done, trace }
        }
    }

    fn send(&self, text: &str) {
        let b = text.as_bytes();
        let mut n = 0u32;
        unsafe { WriteFile(self.input, b.as_ptr(), b.len() as u32, &mut n, null_mut()) };
    }

    /// Type text a piece at a time, the way a person (or an IME) would.
    fn type_slowly(&self, pieces: &[&str]) {
        for p in pieces {
            self.send(p);
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The screen as text, with bTerm glyphs turned back into Bangla.
    fn lines(&self) -> Vec<String> {
        let p = self.parser.lock().unwrap();
        p.screen().rows(0, p.screen().size().1).map(|r| bterm_core::decode(r.trim_end()).to_string()).collect()
    }

    fn wait_for(&self, what: &str, pred: impl Fn(&[String]) -> bool, timeout: Duration) {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if pred(&self.lines()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let escape = |b: &[u8]| {
            let mut out = String::new();
            for c in String::from_utf8_lossy(b).chars() {
                match c {
                    '\x1b' => out.push_str("\\e"),
                    '\r' => out.push_str("\\r"),
                    '\n' => out.push_str("\\n\n"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
                    c if ('\u{0980}'..='\u{09FF}').contains(&c) => out.push_str(&format!("{c}<{:04X}>", c as u32)),
                    c => out.push(c),
                }
            }
            out
        };
        let program = std::fs::read(&self.trace).unwrap_or_default();
        panic!(
            "timed out waiting for {what}\nscreen:\n{}\n\nwhat the program sent bTerm:\n{}\n",
            self.lines().iter().enumerate().map(|(i, l)| format!("{i:2}|{l}")).collect::<Vec<_>>().join("\n"),
            escape(&program)
        );
    }

    fn resize(&self, rows: u16, cols: u16) {
        self.parser.lock().unwrap().set_size(rows, cols);
        unsafe { ResizePseudoConsole(self.hpc, COORD { X: cols as i16, Y: rows as i16 }) };
    }

    fn exit_code(&self, timeout: Duration) -> Option<u32> {
        unsafe {
            if WaitForSingleObject(self.process, timeout.as_millis() as u32) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0;
            GetExitCodeProcess(self.process, &mut code);
            Some(code)
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            TerminateProcess(self.process, 0);
            ClosePseudoConsole(self.hpc);
            CloseHandle(self.input);
            CloseHandle(self.process);
        }
    }
}

const SECS: Duration = Duration::from_secs(20);

/// Windows build number, from `ver` ("Microsoft Windows [Version 10.0.20348.5870]").
fn windows_build() -> u32 {
    let out = std::process::Command::new("cmd").args(["/c", "ver"]).output().map(|o| o.stdout).unwrap_or_default();
    let text = String::from_utf8_lossy(&out);
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find(|s| s.starts_with("10.0."))
        .and_then(|v| v.split('.').nth(2))
        .and_then(|b| b.parse().ok())
        .unwrap_or(0)
}

fn has(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|l| l.contains(needle))
}

#[test]
fn cmd_echo_shows_bangla() {
    let s = Session::start("cmd-echo", &["-m", "font", "--", "cmd.exe", "/d"], 20, 80);
    s.wait_for("the cmd prompt", |l| l.iter().any(|x| x.ends_with('>')), SECS);
    s.send("echo জ্যোৎস্না আমার ক্ষেত\r");
    s.wait_for("the echoed line", |l| l.iter().any(|x| x == "জ্যোৎস্না আমার ক্ষেত"), SECS);
    // The command line itself is intact too.
    assert!(has(&s.lines(), "echo জ্যোৎস্না আমার ক্ষেত"), "{:#?}", s.lines());
    s.send("exit 3\r");
    assert_eq!(s.exit_code(SECS), Some(3), "{:#?}", s.lines());
}

#[test]
fn pwsh_line_editing_with_bangla() {
    let s = Session::start("pwsh", &["-m", "font", "--", "pwsh.exe", "-NoLogo", "-NoProfile"], 20, 80);
    s.wait_for("the PowerShell prompt", |l| l.iter().any(|x| x.starts_with("PS ") && x.ends_with('>')), SECS);
    s.type_slowly(&["echo ", "জ্যো", "ৎস্না", " আমার"]);
    s.wait_for("the typed text", |l| has(l, "echo জ্যোৎস্না আমার"), SECS);
    // Three steps left (PowerShell moves by character: র, া, ম), then insert.
    s.type_slowly(&["\x1b[D", "\x1b[D", "\x1b[D", "X"]);
    s.wait_for("the insertion", |l| has(l, "echo জ্যোৎস্না আXমার"), SECS);
    s.send("\r");
    s.wait_for("the output", |l| l.iter().any(|x| x == "আXমার"), SECS);
    assert!(s.lines().iter().any(|x| x == "জ্যোৎস্না"), "{:#?}", s.lines());
    s.send("exit\r");
    assert_eq!(s.exit_code(SECS), Some(0));
}

#[test]
fn long_bangla_lines_wrap_without_damage() {
    // This test reads bTerm's screen through the system's own pseudo console.
    // Before Windows 11 that console splits bTerm's glyphs (outside the
    // Basic Multilingual Plane) at the right edge, which Windows Terminal,
    // with its own up-to-date console, does not. What bTerm itself does with
    // the old console's output is covered by the unit test
    // `console_host_long_line_wraps_where_the_console_counts` and by the
    // end-to-end test `windows_console_stream_renders_cleanly`.
    let build = windows_build();
    if build < 22000 {
        eprintln!("skipped on Windows build {build}: its built-in console cannot be the outer terminal for this test");
        return;
    }
    let s = Session::start("wrap", &["-m", "font", "--", "cmd.exe", "/d"], 20, 40);
    s.wait_for("the cmd prompt", |l| l.iter().any(|x| x.ends_with('>')), SECS);
    let text = "আষাঢ় মেঘে আকাশ কালো বৃষ্টি পড়ে টুপটাপ ক্ষেতের আলে দাঁড়িয়ে দেখি কৃষ্ণচূড়ার ছাপ";
    s.send("cls\r");
    std::thread::sleep(Duration::from_millis(500));
    s.send(&format!("echo {text}\r"));
    // The echoed text is split over rows by the console; joined, nothing is
    // lost or doubled.
    s.wait_for("the wrapped output", |l| {
        let joined: String = l.iter().map(|x| x.as_str()).collect::<Vec<_>>().join("");
        joined.matches(text).count() >= 1 && joined.contains("echo আষাঢ়")
    }, SECS);
    // Resize, then the shell still works.
    s.resize(20, 60);
    std::thread::sleep(Duration::from_millis(800));
    s.send("echo ঠিক আছে\r");
    s.wait_for("output after resize", |l| l.iter().any(|x| x == "ঠিক আছে"), SECS);
    s.send("exit\r");
    assert_eq!(s.exit_code(SECS), Some(0));
}
