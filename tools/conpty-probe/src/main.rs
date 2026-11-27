//! What does ConPTY send to the terminal when a program prints Bangla?
//!
//!   conpty-probe            run every case, print the raw output escaped
//!   conpty-probe child X    (internal) write case X to stdout
#![cfg(windows)]

use std::ffi::c_void;
use std::io::Write;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;

const TEXT: &str = "ক কি কে কো ক্ষ ক্ষেত জ্যোৎস্না আমার প্রেম সূর্যের বৃষ্টি";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn escape(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\x1b' => out.push_str("\\e"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n\n    "),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if ('\u{0980}'..='\u{09FF}').contains(&c) => out.push_str(&format!("{c}<{:04X}>", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Run `cmdline` on a fresh pseudo console, type `input` (pieces with pauses),
/// and return everything ConPTY sends back within `wait`.
fn run(cmdline: &str, flags: u32, input: &[&str], wait: Duration) -> Vec<u8> {
    unsafe {
        let (mut in_read, mut in_write, mut out_read, mut out_write): (HANDLE, HANDLE, HANDLE, HANDLE) =
            (null_mut(), null_mut(), null_mut(), null_mut());
        assert!(CreatePipe(&mut in_read, &mut in_write, null(), 0) != 0);
        assert!(CreatePipe(&mut out_read, &mut out_write, null(), 0) != 0);
        let mut hpc: HPCON = 0;
        let size = COORD { X: 60, Y: 12 };
        let hr = CreatePseudoConsole(size, in_read, out_write, flags, &mut hpc);
        if hr != 0 {
            return format!("<CreatePseudoConsole failed: {hr:#x}>").into_bytes();
        }
        CloseHandle(in_read);
        CloseHandle(out_write);

        // Read the output on a thread (ConPTY blocks if nobody reads).
        let out_read_usize = out_read as usize;
        let reader = std::thread::spawn(move || {
            let h = out_read_usize as HANDLE;
            let mut all = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let mut n = 0u32;
                if ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) == 0 || n == 0 {
                    break;
                }
                all.extend_from_slice(&buf[..n as usize]);
            }
            all
        });

        let mut attr_size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
        let mut attr_buf = vec![0u8; attr_size];
        let attrs = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        assert!(InitializeProcThreadAttributeList(attrs, 1, 0, &mut attr_size) != 0);
        assert!(UpdateProcThreadAttribute(
            attrs, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            hpc as *const c_void, std::mem::size_of::<HPCON>(), null_mut(), null(),
        ) != 0);
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        // Without this the child inherits *our* standard handles when they are
        // redirected (as on CI), and its output never goes through ConPTY.
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        si.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
        si.lpAttributeList = attrs;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmd = wide(cmdline);
        let ok = CreateProcessW(
            null(), cmd.as_mut_ptr(), null(), null(), 0, EXTENDED_STARTUPINFO_PRESENT,
            null(), null(), &si.StartupInfo, &mut pi,
        );
        assert!(ok != 0, "CreateProcessW failed for {cmdline}");

        std::thread::sleep(Duration::from_millis(1500));
        for piece in input {
            let b = piece.as_bytes();
            let mut n = 0u32;
            WriteFile(in_write, b.as_ptr(), b.len() as u32, &mut n, null_mut());
            std::thread::sleep(Duration::from_millis(400));
        }
        let start = Instant::now();
        while start.elapsed() < wait {
            if WaitForSingleObject(pi.hProcess, 100) == WAIT_OBJECT_0 {
                std::thread::sleep(Duration::from_millis(300));
                break;
            }
        }
        TerminateProcess(pi.hProcess, 0);
        ClosePseudoConsole(hpc);
        CloseHandle(in_write);
        let out = reader.join().unwrap();
        CloseHandle(out_read);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        out
    }
}

fn child(case: &str) {
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        GetConsoleMode(h, &mut mode);
        SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        SetConsoleOutputCP(65001);
    }
    let mut out = std::io::stdout();
    match case {
        "text" => {
            // Plain text, then where does ConPTY think the cursor is?
            write!(out, "{TEXT}|\r\n").unwrap();
            for w in ["কি", "ক্ষ", "জ্যোৎস্না", "আমার"] {
                write!(out, "{w}|\r\n").unwrap();
            }
            write!(out, "abc\x1b[6n").unwrap();
        }
        "pua" => {
            // bTerm's own glyphs: plane-16 private use, one cell each.
            write!(out, "\u{100010}\u{100011}\u{100012}|ab\r\n\u{100100}\u{100101}|\r\n").unwrap();
        }
        "mode2027" => {
            write!(out, "\x1b[?2027$p\x1b[?2027h{TEXT}|\r\n").unwrap();
        }
        _ => {}
    }
    out.flush().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("child") {
        return child(&args[2]);
    }
    let me = std::env::current_exe().unwrap().display().to_string();
    let ver = std::process::Command::new("cmd").args(["/c", "ver"]).output().unwrap();
    println!("Windows: {}", String::from_utf8_lossy(&ver.stdout).trim());

    let mut cases: Vec<(String, String, u32, Vec<&str>)> = vec![
        ("child writes text (UTF-8, VT on)".into(), format!("\"{me}\" child text"), 0, vec!["\x1b[3;4R"]),
        ("same, PSEUDOCONSOLE_INHERIT_CURSOR".into(), format!("\"{me}\" child text"), 1, vec!["\x1b[1;1R", "\x1b[3;4R"]),
        ("same, flag 0x8 (passthrough?)".into(), format!("\"{me}\" child text"), 8, vec!["\x1b[3;4R"]),
        ("child writes plane-16 PUA".into(), format!("\"{me}\" child pua"), 0, vec![]),
        ("child asks for mode 2027".into(), format!("\"{me}\" child mode2027"), 0, vec![]),
        ("cmd: chcp 65001 + echo".into(), format!("cmd /c chcp 65001 >nul & echo {TEXT}| & echo x"), 0, vec![]),
        (
            "powershell: Write-Output".into(),
            format!("powershell -NoProfile -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Write-Output '{TEXT}|'; Write-Output 'x'\""),
            0, vec![],
        ),
    ];
    // Interactive line editing: PSReadLine in pwsh, typing Bangla then moving left.
    let typing = vec!["echo ", "জ্যো", "ৎস্না", " আমার", "\x1b[D", "\x1b[D", "\x1b[D", "X", "\r"];
    cases.push(("pwsh interactive (PSReadLine): type, left x3, X, enter".into(), "pwsh -NoLogo -NoProfile".into(), 0, typing.clone()));
    cases.push(("powershell 5 interactive: same keys".into(), "powershell -NoLogo -NoProfile".into(), 0, typing.clone()));
    cases.push(("cmd interactive: same keys".into(), "cmd /k chcp 65001 >nul".into(), 0, typing));

    for (name, cmd, flags, input) in cases {
        println!("\n=== {name}\n    $ {cmd}");
        let out = run(&cmd, flags, &input, Duration::from_secs(4));
        println!("    {}", escape(&out));
    }
}
