//! Windows: a pseudo console (ConPTY) for the program, console modes for the
//! real terminal, and reader threads feeding one channel.
//!
//! What ConPTY does with Bangla was measured on Windows 11 (build 26100): it
//! passes the text through as Unicode, counts every character (marks too) as
//! one column, and positions the cursor in those units. The emulator
//! translates (see `Term::set_console_host`).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, BOOL, DUPLICATE_SAME_ACCESS, FALSE, HANDLE, INVALID_HANDLE_VALUE, TRUE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{
    ClosePseudoConsole, CreatePseudoConsole, GetConsoleCP, GetConsoleMode, GetConsoleOutputCP,
    GetConsoleScreenBufferInfo, GetStdHandle, ReadConsoleInputW, ResizePseudoConsole, SetConsoleCP, SetConsoleCtrlHandler,
    SetConsoleMode, SetConsoleOutputCP, CONSOLE_SCREEN_BUFFER_INFO, COORD, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT,
    CTRL_C_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT, DISABLE_NEWLINE_AUTO_RETURN, ENABLE_EXTENDED_FLAGS,
    ENABLE_PROCESSED_OUTPUT, ENABLE_QUICK_EDIT_MODE, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    ENABLE_WINDOW_INPUT, HPCON, INPUT_RECORD, KEY_EVENT, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, WINDOW_BUFFER_SIZE_EVENT,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use super::{Event, Size};

/// Ask the terminal where the cursor is and continue from there, instead of
/// clearing the screen.
const PSEUDOCONSOLE_INHERIT_CURSOR: u32 = 1;
const VK_MENU: u16 = 0x12;

/// A handle that may be moved to another thread.
#[derive(Clone, Copy)]
struct Handle(HANDLE);
// SAFETY: Windows handles are process-wide values, usable from any thread.
unsafe impl Send for Handle {}

fn last_error(what: &str) -> io::Error {
    let e = io::Error::last_os_error();
    io::Error::new(e.kind(), format!("{what}: {e}"))
}

// ---------------------------------------------------------------------------
// keyboard input: console input records -> UTF-8 bytes

/// Turns console key events into the UTF-8 bytes a Unix terminal would send.
/// With virtual-terminal input on, special keys already arrive as escape
/// sequences, one character per key event.
#[derive(Default)]
struct KeyDecoder {
    high: Option<u16>,
}

impl KeyDecoder {
    fn unit(&mut self, u: u16, out: &mut Vec<u8>) {
        let mut push = |c: char| {
            let mut b = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        };
        match u {
            0xD800..=0xDBFF => {
                if self.high.replace(u).is_some() {
                    push(char::REPLACEMENT_CHARACTER);
                }
            }
            0xDC00..=0xDFFF => match self.high.take() {
                Some(h) => {
                    let c = 0x10000 + (((h as u32) - 0xD800) << 10) + ((u as u32) - 0xDC00);
                    push(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                None => push(char::REPLACEMENT_CHARACTER),
            },
            _ => {
                if self.high.take().is_some() {
                    push(char::REPLACEMENT_CHARACTER);
                }
                push(char::from_u32(u as u32).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
        }
    }

    /// Returns true when the record says the window changed size.
    fn record(&mut self, rec: &INPUT_RECORD, out: &mut Vec<u8>) -> bool {
        match rec.EventType as u32 {
            KEY_EVENT => {
                // SAFETY: EventType says which union member is valid.
                let k = unsafe { rec.Event.KeyEvent };
                // SAFETY: both union members are plain u16.
                let u = unsafe { k.uChar.UnicodeChar };
                // Text composed with Alt + numpad (and some IMEs) arrives on
                // the Alt key's release.
                let alt_release = k.bKeyDown == 0 && k.wVirtualKeyCode == VK_MENU;
                if u != 0 && (k.bKeyDown != 0 || alt_release) {
                    for _ in 0..k.wRepeatCount.max(1) {
                        self.unit(u, out);
                    }
                }
                false
            }
            WINDOW_BUFFER_SIZE_EVENT => true,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// the real terminal

/// The console bTerm draws on (Windows Terminal, or anything hosting a
/// console with virtual-terminal support).
pub struct Console {
    input: HANDLE,
    output: HANDLE,
    /// Input mode, output mode, input code page, output code page.
    saved: Option<(u32, u32, u32, u32)>,
    decoder: RefCell<KeyDecoder>,
    /// Bytes decoded but not yet handed out by `read_timeout`.
    leftover: RefCell<Vec<u8>>,
    resized: Cell<bool>,
}

impl Console {
    pub fn new() -> Console {
        // SAFETY: GetStdHandle only returns values.
        let (input, output) = unsafe { (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE)) };
        Console { input, output, saved: None, decoder: RefCell::default(), leftover: RefCell::default(), resized: Cell::new(false) }
    }

    /// Are standard input and output both a console?
    pub fn is_terminal() -> bool {
        let mut mode = 0;
        // SAFETY: GetConsoleMode only writes the mode.
        unsafe {
            GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut mode) != 0
                && GetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), &mut mode) != 0
        }
    }

    pub fn size(&self) -> Option<Size> {
        // SAFETY: the struct is written by the call.
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        if unsafe { GetConsoleScreenBufferInfo(self.output, &mut info) } == 0 {
            return None;
        }
        let w = info.srWindow;
        let cols = (w.Right - w.Left + 1).max(1) as u16;
        let rows = (w.Bottom - w.Top + 1).max(1) as u16;
        Some(Size { rows, cols, xpixel: 0, ypixel: 0 })
    }

    /// Keys as escape sequences, no line editing or echo by the console,
    /// output interpreted as escape sequences, UTF-8 both ways.
    pub fn enter_raw(&mut self) -> io::Result<()> {
        let (mut inmode, mut outmode) = (0, 0);
        // SAFETY: plain console calls on our own standard handles.
        unsafe {
            if GetConsoleMode(self.input, &mut inmode) == 0 || GetConsoleMode(self.output, &mut outmode) == 0 {
                return Err(last_error("cannot read the console mode"));
            }
            let saved = (inmode, outmode, GetConsoleCP(), GetConsoleOutputCP());
            let keep = inmode & (ENABLE_EXTENDED_FLAGS | ENABLE_QUICK_EDIT_MODE);
            if SetConsoleMode(self.input, ENABLE_VIRTUAL_TERMINAL_INPUT | ENABLE_WINDOW_INPUT | keep) == 0 {
                return Err(last_error("this console does not support virtual-terminal input (Windows 10 1809 or newer is needed)"));
            }
            let out = outmode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN;
            if SetConsoleMode(self.output, out) == 0 {
                SetConsoleMode(self.input, inmode);
                return Err(last_error("this console does not support virtual-terminal output"));
            }
            SetConsoleCP(65001);
            SetConsoleOutputCP(65001);
            self.saved = Some(saved);
        }
        Ok(())
    }

    pub fn leave_raw(&mut self) {
        if let Some((inmode, outmode, incp, outcp)) = self.saved.take() {
            // SAFETY: restoring what we read in enter_raw.
            unsafe {
                SetConsoleMode(self.input, inmode);
                SetConsoleMode(self.output, outmode);
                SetConsoleCP(incp);
                SetConsoleOutputCP(outcp);
            }
        }
    }

    pub fn write_all(&self, mut buf: &[u8]) -> io::Result<()> {
        while !buf.is_empty() {
            let mut n = 0u32;
            let len = buf.len().min(1 << 20) as u32;
            // SAFETY: buf is valid for len bytes.
            if unsafe { WriteFile(self.output, buf.as_ptr(), len, &mut n, null_mut()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            buf = &buf[n as usize..];
        }
        Ok(())
    }

    /// Read what the terminal sends within `timeout`. `Ok(None)`: nothing came.
    pub fn read_timeout(&self, buf: &mut [u8], timeout: Duration) -> io::Result<Option<usize>> {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut left = self.leftover.borrow_mut();
                if !left.is_empty() {
                    let n = left.len().min(buf.len());
                    buf[..n].copy_from_slice(&left[..n]);
                    left.drain(..n);
                    return Ok(Some(n));
                }
            }
            let ms = deadline.saturating_duration_since(Instant::now()).as_millis().min(u32::MAX as u128 - 1) as u32;
            // SAFETY: waiting on our own input handle.
            match unsafe { WaitForSingleObject(self.input, ms) } {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => return Ok(None),
                _ => return Err(io::Error::last_os_error()),
            }
            // SAFETY: the record buffer is valid for its length.
            let mut recs: [INPUT_RECORD; 64] = unsafe { std::mem::zeroed() };
            let mut n = 0u32;
            if unsafe { ReadConsoleInputW(self.input, recs.as_mut_ptr(), recs.len() as u32, &mut n) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut bytes = Vec::new();
            let mut decoder = self.decoder.borrow_mut();
            for rec in &recs[..n as usize] {
                if decoder.record(rec, &mut bytes) {
                    self.resized.set(true);
                }
            }
            self.leftover.borrow_mut().extend_from_slice(&bytes);
            if Instant::now() >= deadline && self.leftover.borrow().is_empty() {
                return Ok(None);
            }
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.leave_raw();
    }
}

// ---------------------------------------------------------------------------
// the program

/// A program running on its own pseudo console.
pub struct Child {
    hpc: Option<HPCON>,
    process: HANDLE,
    thread: HANDLE,
    to_writer: Option<Sender<Vec<u8>>>,
    exit: Option<i32>,
}

impl Child {
    pub fn spawn(argv: &[String], size: Size, _console: &Console, env: &[(String, String)], events: &Events) -> io::Result<Child> {
        if argv.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no command"));
        }
        // The program inherits our environment.
        for (k, v) in env {
            std::env::set_var(k, v);
        }
        // SAFETY: every call below gets valid, initialised arguments; the
        // handles created here are owned by the returned Child or its threads.
        unsafe {
            let (mut in_read, mut in_write, mut out_read, mut out_write): (HANDLE, HANDLE, HANDLE, HANDLE) =
                (null_mut(), null_mut(), null_mut(), null_mut());
            if CreatePipe(&mut in_read, &mut in_write, null(), 0) == 0 || CreatePipe(&mut out_read, &mut out_write, null(), 0) == 0 {
                return Err(last_error("cannot create pipes"));
            }
            let mut hpc: HPCON = 0;
            let coord = COORD { X: size.cols as i16, Y: size.rows as i16 };
            let hr = CreatePseudoConsole(coord, in_read, out_write, PSEUDOCONSOLE_INHERIT_CURSOR, &mut hpc);
            // The pseudo console holds its own references now.
            CloseHandle(in_read);
            CloseHandle(out_write);
            if hr != 0 {
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err(io::Error::other(format!(
                    "cannot create a pseudo console (error {hr:#x}); bTerm needs Windows 10 version 1809 or newer"
                )));
            }

            let mut attr_size = 0usize;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
            let mut attr_buf = vec![0u8; attr_size];
            let attrs = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if InitializeProcThreadAttributeList(attrs, 1, 0, &mut attr_size) == 0
                || UpdateProcThreadAttribute(
                    attrs,
                    0,
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                    hpc as *const c_void,
                    std::mem::size_of::<HPCON>(),
                    null_mut(),
                    null(),
                ) == 0
            {
                let err = last_error("cannot attach the pseudo console");
                ClosePseudoConsole(hpc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err(err);
            }
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            // Otherwise a program started from a redirected bTerm would
            // inherit those handles and bypass the pseudo console.
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
            si.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
            si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
            si.lpAttributeList = attrs;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmdline: Vec<u16> = command_line(argv).encode_utf16().chain(Some(0)).collect();
            let ok = CreateProcessW(
                null(),
                cmdline.as_mut_ptr(),
                null(),
                null(),
                FALSE,
                EXTENDED_STARTUPINFO_PRESENT,
                null(),
                null(),
                &si.StartupInfo,
                &mut pi,
            );
            DeleteProcThreadAttributeList(attrs);
            if ok == 0 {
                let err = io::Error::last_os_error();
                ClosePseudoConsole(hpc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err(io::Error::new(err.kind(), format!("cannot run {}: {err}", argv[0])));
            }

            // Program output -> events.
            let tx = events.sender();
            let out = Handle(out_read);
            std::thread::Builder::new().name("bterm-output".into()).spawn(move || {
                let out = out;
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let mut n = 0u32;
                    if ReadFile(out.0, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) == 0 || n == 0 {
                        let _ = tx.send(Event::OutputClosed);
                        break;
                    }
                    if tx.send(Event::Output(buf[..n as usize].to_vec())).is_err() {
                        break;
                    }
                }
                CloseHandle(out.0);
            })?;

            // Keys -> program (writing can block, so it has its own thread).
            let (to_writer, from_main) = mpsc::channel::<Vec<u8>>();
            let input = Handle(in_write);
            std::thread::Builder::new().name("bterm-input".into()).spawn(move || {
                let input = input;
                for data in from_main {
                    let mut rest = &data[..];
                    while !rest.is_empty() {
                        let mut n = 0u32;
                        if WriteFile(input.0, rest.as_ptr(), rest.len() as u32, &mut n, null_mut()) == 0 {
                            CloseHandle(input.0);
                            return;
                        }
                        rest = &rest[n as usize..];
                    }
                }
                CloseHandle(input.0);
            })?;

            // Exit -> event. The watcher gets its own handle to the process.
            let mut watch: HANDLE = null_mut();
            let me = GetCurrentProcess();
            if DuplicateHandle(me, pi.hProcess, me, &mut watch, 0, FALSE, DUPLICATE_SAME_ACCESS) != 0 {
                let tx = events.sender();
                let watch = Handle(watch);
                std::thread::Builder::new().name("bterm-exit".into()).spawn(move || {
                    let watch = watch;
                    WaitForSingleObject(watch.0, INFINITE);
                    CloseHandle(watch.0);
                    let _ = tx.send(Event::ChildExited);
                })?;
            }

            Ok(Child { hpc: Some(hpc), process: pi.hProcess, thread: pi.hThread, to_writer: Some(to_writer), exit: None })
        }
    }

    /// Queue `data` for the program; always takes all of it.
    pub fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if let Some(tx) = &self.to_writer {
            let _ = tx.send(data.to_vec());
        }
        Ok(data.len())
    }

    pub fn resize(&self, size: Size) {
        if let Some(hpc) = self.hpc {
            // SAFETY: a live pseudo console.
            unsafe { ResizePseudoConsole(hpc, COORD { X: size.cols as i16, Y: size.rows as i16 }) };
        }
    }

    pub fn try_wait(&mut self) -> Option<i32> {
        if self.exit.is_none() && !self.process.is_null() {
            // SAFETY: our own process handle.
            unsafe {
                if WaitForSingleObject(self.process, 0) == WAIT_OBJECT_0 {
                    let mut code = 0u32;
                    if GetExitCodeProcess(self.process, &mut code) != 0 {
                        self.exit = Some(code as i32);
                    }
                }
            }
        }
        self.exit
    }

    /// The terminal is going away: end the session (Windows tells every
    /// program attached to the pseudo console to close).
    pub fn hangup(&mut self) {
        self.close_console();
        if self.try_wait().is_none() && !self.process.is_null() {
            // SAFETY: our own process handle.
            unsafe {
                if WaitForSingleObject(self.process, 2000) == WAIT_TIMEOUT {
                    TerminateProcess(self.process, 1);
                }
            }
        }
    }

    /// Windows has no foreground process group; the console measures text the
    /// same way for every program anyway.
    pub fn foreground_process(&self) -> Option<String> {
        None
    }

    pub fn line_editing(&self) -> Option<bool> {
        None
    }

    fn close_console(&mut self) {
        // Closing the writer channel lets the input thread finish.
        self.to_writer = None;
        if let Some(hpc) = self.hpc.take() {
            // SAFETY: a live pseudo console, closed once. The output thread
            // keeps draining, which ClosePseudoConsole may wait for.
            unsafe { ClosePseudoConsole(hpc) };
        }
    }

    pub fn close(&mut self) {
        self.close_console();
        let _ = self.try_wait();
        // SAFETY: handles we own, closed once.
        unsafe {
            if !self.thread.is_null() {
                CloseHandle(self.thread);
                self.thread = null_mut();
            }
            if !self.process.is_null() {
                CloseHandle(self.process);
                self.process = null_mut();
            }
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.close();
    }
}

/// Windows command-line quoting, as `CommandLineToArgvW` and the C runtime
/// read it back.
fn command_line(argv: &[String]) -> String {
    let mut out = String::new();
    for (i, arg) in argv.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
            out.push_str(arg);
            continue;
        }
        out.push('"');
        let mut backslashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    out.push('"');
                    backslashes = 0;
                }
                _ => {
                    out.extend(std::iter::repeat_n('\\', backslashes));
                    backslashes = 0;
                    out.push(c);
                }
            }
        }
        out.extend(std::iter::repeat_n('\\', backslashes * 2));
        out.push('"');
    }
    out
}

// ---------------------------------------------------------------------------
// waiting

static CTRL_EVENTS: Mutex<Option<Sender<Event>>> = Mutex::new(None);

unsafe extern "system" fn on_ctrl(kind: u32) -> BOOL {
    match kind {
        // Ctrl-C reaches the program as a key; bTerm itself ignores it.
        CTRL_C_EVENT | CTRL_BREAK_EVENT => TRUE,
        CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
            if let Ok(slot) = CTRL_EVENTS.lock() {
                if let Some(tx) = slot.as_ref() {
                    let _ = tx.send(Event::Terminate(129));
                }
            }
            // Give the event loop a moment to end the session cleanly;
            // Windows ends the process when this handler returns.
            std::thread::sleep(Duration::from_millis(1500));
            TRUE
        }
        _ => FALSE,
    }
}

/// Collects keyboard input, program output and exits from their threads.
pub struct Events {
    tx: Sender<Event>,
    rx: Receiver<Event>,
    ready: VecDeque<Event>,
    /// Output (and its end) held back while the loop does not want it.
    held: VecDeque<Event>,
    input_started: bool,
}

impl Events {
    pub fn new() -> io::Result<Events> {
        let (tx, rx) = mpsc::channel();
        if let Ok(mut slot) = CTRL_EVENTS.lock() {
            *slot = Some(tx.clone());
        }
        // SAFETY: registering a handler with the signature Windows expects.
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), TRUE) };
        Ok(Events { tx, rx, ready: VecDeque::new(), held: VecDeque::new(), input_started: false })
    }

    fn sender(&self) -> Sender<Event> {
        self.tx.clone()
    }

    /// Start reading the keyboard. Not done in `new`: the start-up probe
    /// reads the terminal's answers itself first.
    fn start_input(&mut self) {
        if self.input_started {
            return;
        }
        self.input_started = true;
        let tx = self.sender();
        // SAFETY: GetStdHandle only returns a value.
        let input = Handle(unsafe { GetStdHandle(STD_INPUT_HANDLE) });
        let _ = std::thread::Builder::new().name("bterm-keyboard".into()).spawn(move || {
            let input = input;
            let mut decoder = KeyDecoder::default();
            // SAFETY: the record buffer is valid for its length.
            let mut recs: [INPUT_RECORD; 128] = unsafe { std::mem::zeroed() };
            loop {
                let mut n = 0u32;
                if unsafe { ReadConsoleInputW(input.0, recs.as_mut_ptr(), recs.len() as u32, &mut n) } == 0 {
                    let _ = tx.send(Event::InputClosed);
                    return;
                }
                let mut bytes = Vec::new();
                let mut resized = false;
                for rec in &recs[..n as usize] {
                    resized |= decoder.record(rec, &mut bytes);
                }
                if resized && tx.send(Event::Resized).is_err() {
                    return;
                }
                if !bytes.is_empty() && tx.send(Event::Input(bytes)).is_err() {
                    return;
                }
            }
        });
    }

    pub fn wait(&mut self, _child: &Child, timeout: Duration, read_output: bool, _want_write: bool) -> io::Result<Vec<Event>> {
        self.start_input();
        let mut events = Vec::new();
        if read_output {
            events.extend(self.held.drain(..));
        }
        if events.is_empty() && self.ready.is_empty() {
            match self.rx.recv_timeout(timeout) {
                Ok(ev) => self.ready.push_back(ev),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => events.push(Event::InputClosed),
            }
        }
        while self.ready.len() < 256 {
            match self.rx.try_recv() {
                Ok(ev) => self.ready.push_back(ev),
                Err(_) => break,
            }
        }
        // One frame's worth of output at a time keeps typing responsive.
        let mut output_bytes = 0usize;
        while let Some(ev) = self.ready.pop_front() {
            match ev {
                Event::Output(_) | Event::OutputClosed if !read_output => self.held.push_back(ev),
                Event::Output(data) => {
                    output_bytes += data.len();
                    events.push(Event::Output(data));
                    if output_bytes >= 256 * 1024 {
                        break;
                    }
                }
                other => events.push(other),
            }
        }
        Ok(events)
    }

    /// Is more program output already waiting?
    pub fn output_pending(&mut self) -> bool {
        while let Ok(ev) = self.rx.try_recv() {
            self.ready.push_back(ev);
        }
        self.ready.iter().any(|e| matches!(e, Event::Output(_)))
    }
}

/// Run `command` in this console and wait for it (used when there is nothing
/// to draw on, or when already inside bTerm).
pub fn run_directly(command: &[String]) -> io::Result<i32> {
    let status = std::process::Command::new(&command[0]).args(&command[1..]).status()?;
    Ok(status.code().unwrap_or(1))
}

/// PowerShell 7 if installed (its line editor handles Bangla), else Windows
/// PowerShell, else cmd. `BTERM_SHELL` overrides.
pub fn default_shell() -> String {
    if let Some(s) = std::env::var("BTERM_SHELL").ok().filter(|s| !s.is_empty()) {
        return s;
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if dir.join("pwsh.exe").is_file() {
                return "pwsh.exe".into();
            }
        }
    }
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let ps = format!(r"{system}\System32\WindowsPowerShell\v1.0\powershell.exe");
    if std::path::Path::new(&ps).is_file() {
        return "powershell.exe".into();
    }
    std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_are_quoted_the_windows_way() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_line(&argv(&["pwsh.exe", "-NoLogo"])), "pwsh.exe -NoLogo");
        assert_eq!(command_line(&argv(&["a b", ""])), "\"a b\" \"\"");
        assert_eq!(command_line(&argv(&[r#"say "hi""#])), r#""say \"hi\"""#);
        assert_eq!(command_line(&argv(&[r"C:\dir with space\"])), r#""C:\dir with space\\""#);
        assert_eq!(command_line(&argv(&["বাংলা লেখা"])), "\"বাংলা লেখা\"");
    }

    #[test]
    fn surrogate_pairs_and_lone_halves_decode() {
        let mut d = KeyDecoder::default();
        let mut out = Vec::new();
        for u in "a\u{100010}ক".encode_utf16() {
            d.unit(u, &mut out);
        }
        assert_eq!(String::from_utf8(out).unwrap(), "a\u{100010}ক");
        let mut out = Vec::new();
        d.unit(0xDC00, &mut out);
        d.unit(0xD800, &mut out);
        d.unit(b'x' as u16, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "\u{FFFD}\u{FFFD}x");
    }
}

/// The Windows clipboard, as Unicode text.
pub mod clipboard {
    use std::ptr::null_mut;

    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;

    /// Changes every time anything is put on the clipboard.
    pub fn sequence() -> u32 {
        // SAFETY: no arguments.
        unsafe { GetClipboardSequenceNumber() }
    }

    /// Another program may hold the clipboard for a moment: retry briefly.
    fn open() -> bool {
        for _ in 0..10 {
            // SAFETY: opening without an owner window is allowed.
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        false
    }

    pub fn get() -> Option<String> {
        if !open() {
            return None;
        }
        // SAFETY: the clipboard is open; the data handle stays valid until it
        // is closed, and we only read up to the terminating NUL.
        let text = unsafe {
            let h = GetClipboardData(CF_UNICODETEXT);
            if h.is_null() {
                None
            } else {
                let p = GlobalLock(h) as *const u16;
                if p.is_null() {
                    None
                } else {
                    let mut len = 0;
                    while *p.add(len) != 0 {
                        len += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                    GlobalUnlock(h);
                    Some(s)
                }
            }
        };
        // SAFETY: we opened it.
        unsafe { CloseClipboard() };
        text
    }

    pub fn set(text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        if !open() {
            return false;
        }
        // SAFETY: the clipboard is open; the global block is filled before it
        // is handed over, and freed only if the clipboard did not take it.
        let ok = unsafe {
            EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
            if h.is_null() {
                false
            } else {
                let p = GlobalLock(h) as *mut u16;
                if p.is_null() {
                    GlobalFree(h);
                    false
                } else {
                    std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
                    GlobalUnlock(h);
                    if SetClipboardData(CF_UNICODETEXT, h).is_null() {
                        GlobalFree(h);
                        false
                    } else {
                        true
                    }
                }
            }
        };
        // SAFETY: we opened it.
        unsafe { CloseClipboard() };
        ok
    }
}
