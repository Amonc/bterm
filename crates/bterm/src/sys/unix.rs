//! Unix: a pseudo-terminal for the program, termios for the real terminal,
//! signals through a self-pipe, and `poll` to wait.

use std::ffi::CString;
use std::io;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use super::{Event, Size};

const STDIN: RawFd = 0;
const STDOUT: RawFd = 1;

// ---------------------------------------------------------------------------
// the real terminal

/// The terminal bTerm draws on.
pub struct Console {
    original: Option<libc::termios>,
}

impl Console {
    pub fn new() -> Console {
        Console { original: None }
    }

    /// Are standard input and output both a terminal?
    pub fn is_terminal() -> bool {
        // SAFETY: isatty only inspects the descriptor.
        unsafe { libc::isatty(STDIN) == 1 && libc::isatty(STDOUT) == 1 }
    }

    pub fn size(&self) -> Option<Size> {
        window_size(STDOUT).map(|ws| Size { rows: ws.ws_row, cols: ws.ws_col, xpixel: ws.ws_xpixel, ypixel: ws.ws_ypixel })
    }

    /// Raw mode: every byte the user types reaches us unprocessed.
    pub fn enter_raw(&mut self) -> io::Result<()> {
        let original = get_termios(STDIN)?;
        set_termios(STDIN, &make_raw(&original))?;
        self.original = Some(original);
        Ok(())
    }

    pub fn leave_raw(&mut self) {
        if let Some(t) = self.original.take() {
            let _ = set_termios(STDIN, &t);
        }
    }

    pub fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        write_all(STDOUT, buf)
    }

    /// Read what the terminal sends within `timeout`. `Ok(None)`: nothing came.
    pub fn read_timeout(&self, buf: &mut [u8], timeout: Duration) -> io::Result<Option<usize>> {
        let mut p = libc::pollfd { fd: STDIN, events: libc::POLLIN, revents: 0 };
        loop {
            // SAFETY: one valid pollfd.
            let r = unsafe { libc::poll(&mut p, 1, timeout.as_millis().min(i32::MAX as u128) as libc::c_int) };
            if r < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if r == 0 {
                return Ok(None);
            }
            return read(STDIN, buf);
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

/// A program running on its own pseudo-terminal.
pub struct Child {
    master: RawFd,
    pid: libc::pid_t,
    closed: bool,
}

impl Child {
    /// Start `argv` on a new pty of `size`, with `env` added to its environment.
    /// The program gets the line settings the terminal had before raw mode.
    pub fn spawn(argv: &[String], size: Size, console: &Console, env: &[(String, String)], _events: &Events) -> io::Result<Child> {
        let ws = libc::winsize { ws_row: size.rows, ws_col: size.cols, ws_xpixel: size.xpixel, ws_ypixel: size.ypixel };
        let (master, pid) = spawn(argv, &ws, console.original.as_ref(), env)?;
        Ok(Child { master, pid, closed: false })
    }

    /// Write as much as the pty takes now; returns how much that was.
    pub fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match write(self.master, data) {
            Ok(n) => Ok(n),
            // The program side is gone: drop what it would have read.
            Err(e) if e.raw_os_error() == Some(libc::EIO) => Ok(data.len()),
            Err(e) => Err(e),
        }
    }

    pub fn resize(&self, size: Size) {
        let ws = libc::winsize { ws_row: size.rows, ws_col: size.cols, ws_xpixel: size.xpixel, ws_ypixel: size.ypixel };
        set_window_size(self.master, &ws);
    }

    /// The exit code, once the program has exited (128 + signal if killed).
    pub fn try_wait(&mut self) -> Option<i32> {
        try_wait(self.pid)
    }

    /// Tell the program (and its whole process group) that the terminal is gone.
    pub fn hangup(&mut self) {
        // SAFETY: signalling our own child's process group.
        unsafe { libc::kill(-self.pid, libc::SIGHUP) };
    }

    /// Name of the program in the foreground (what the user is talking to).
    pub fn foreground_process(&self) -> Option<String> {
        foreground_process(self.master)
    }

    /// Is the program reading keys itself (a line editor) rather than lines?
    pub fn line_editing(&self) -> Option<bool> {
        get_termios(self.master).ok().map(|t| t.c_lflag & libc::ICANON == 0)
    }

    pub fn close(&mut self) {
        if !self.closed {
            // SAFETY: closing a descriptor we own.
            unsafe { libc::close(self.master) };
            self.closed = true;
        }
    }
}

// ---------------------------------------------------------------------------
// waiting

static SIGNAL_PIPE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(sig: libc::c_int) {
    let fd = SIGNAL_PIPE.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = sig as u8;
        // SAFETY: write(2) is async-signal-safe; the pipe is non-blocking.
        unsafe { libc::write(fd, (&b as *const u8).cast(), 1) };
    }
}

/// Waits on the keyboard, the program and signals.
pub struct Events {
    signal_fd: RawFd,
    buf: Vec<u8>,
    output_ready: bool,
}

impl Events {
    pub fn new() -> io::Result<Events> {
        let mut fds = [0 as RawFd; 2];
        // SAFETY: pipe fills two descriptors.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for fd in fds {
            set_nonblocking(fd)?;
            // SAFETY: descriptors we own.
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
        SIGNAL_PIPE.store(fds[1], Ordering::Relaxed);
        for sig in [libc::SIGWINCH, libc::SIGCHLD, libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGCONT] {
            // SAFETY: installing a handler that only calls write(2).
            unsafe {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = on_signal as *const () as usize;
                sa.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut sa.sa_mask);
                libc::sigaction(sig, &sa, std::ptr::null_mut());
            }
        }
        // A closed terminal must not kill us before we restore its state.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
        Ok(Events { signal_fd: fds[0], buf: vec![0u8; 64 * 1024], output_ready: false })
    }

    /// Wait up to `timeout` for something to happen. `read_output`: take the
    /// program's output now (false holds it back, e.g. during copy mode).
    /// `want_write`: also wake up when the program can take more input.
    pub fn wait(&mut self, child: &Child, timeout: Duration, read_output: bool, want_write: bool) -> io::Result<Vec<Event>> {
        let mut fds = [
            libc::pollfd { fd: STDIN, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: child.master, events: if read_output { libc::POLLIN } else { 0 }, revents: 0 },
            libc::pollfd { fd: self.signal_fd, events: libc::POLLIN, revents: 0 },
        ];
        if want_write {
            fds[1].events |= libc::POLLOUT;
        }
        let ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
        // SAFETY: three valid pollfds.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        let mut events = Vec::new();
        self.output_ready = false;
        if ready < 0 {
            let err = io::Error::last_os_error();
            return if err.kind() == io::ErrorKind::Interrupted { Ok(events) } else { Err(err) };
        }

        if fds[2].revents & libc::POLLIN != 0 {
            let mut sigs = [0u8; 64];
            while let Ok(Some(n)) = read(self.signal_fd, &mut sigs) {
                if n == 0 {
                    break;
                }
                for &s in &sigs[..n] {
                    events.push(match s as libc::c_int {
                        libc::SIGWINCH => Event::Resized,
                        libc::SIGCHLD => Event::ChildExited,
                        libc::SIGCONT => Event::Resume,
                        sig @ (libc::SIGTERM | libc::SIGHUP | libc::SIGINT) => Event::Terminate(128 + sig),
                        _ => continue,
                    });
                }
                if n < sigs.len() {
                    break;
                }
            }
        }

        if fds[0].revents & (libc::POLLIN | libc::POLLHUP) != 0 {
            match read(STDIN, &mut self.buf)? {
                Some(0) => events.push(Event::InputClosed),
                Some(n) => events.push(Event::Input(self.buf[..n].to_vec())),
                None => {}
            }
        }

        if read_output && fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            self.output_ready = fds[1].revents & libc::POLLIN != 0;
            match read(child.master, &mut self.buf) {
                Ok(Some(0)) => events.push(Event::OutputClosed),
                Ok(Some(n)) => events.push(Event::Output(self.buf[..n].to_vec())),
                Ok(None) => {}
                // Linux reports the closed pty as EIO.
                Err(e) if e.raw_os_error() == Some(libc::EIO) => events.push(Event::OutputClosed),
                Err(e) => return Err(e),
            }
        }
        Ok(events)
    }

    /// Was there (possibly) more program output waiting at the last wait?
    pub fn output_pending(&mut self) -> bool {
        self.output_ready
    }
}

/// Replace bTerm with `command` (used when there is nothing to draw on).
pub fn run_directly(command: &[String]) -> io::Result<i32> {
    use std::os::unix::process::CommandExt;
    let err = std::process::Command::new(&command[0]).args(&command[1..]).exec();
    Err(err)
}

/// The user's shell.
pub fn default_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())
}

// ---------------------------------------------------------------------------
// plumbing

fn window_size(fd: RawFd) -> Option<libc::winsize> {
    // SAFETY: TIOCGWINSZ writes a winsize into the pointer we pass.
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_row > 0 && ws.ws_col > 0 {
            Some(ws)
        } else {
            None
        }
    }
}

fn set_window_size(fd: RawFd, ws: &libc::winsize) {
    // SAFETY: TIOCSWINSZ reads the winsize we pass.
    unsafe {
        libc::ioctl(fd, libc::TIOCSWINSZ, ws as *const libc::winsize);
    }
}

fn get_termios(fd: RawFd) -> io::Result<libc::termios> {
    // SAFETY: tcgetattr fills the struct on success.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(t)
    }
}

fn set_termios(fd: RawFd, t: &libc::termios) -> io::Result<()> {
    // SAFETY: plain system call on a valid struct.
    if unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn make_raw(t: &libc::termios) -> libc::termios {
    let mut raw = *t;
    // SAFETY: cfmakeraw only edits the struct.
    unsafe { libc::cfmakeraw(&mut raw) };
    raw.c_cc[libc::VMIN] = 1;
    raw.c_cc[libc::VTIME] = 0;
    raw
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor we own.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn spawn(argv: &[String], ws: &libc::winsize, termios: Option<&libc::termios>, env: &[(String, String)]) -> io::Result<(RawFd, libc::pid_t)> {
    if argv.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no command"));
    }
    // Everything the child needs is allocated before fork().
    let to_c = |s: &str| CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in argument"));
    let c_args: Vec<CString> = argv.iter().map(|a| to_c(a)).collect::<io::Result<_>>()?;
    let mut c_argv: Vec<*const libc::c_char> = c_args.iter().map(|a| a.as_ptr()).collect();
    c_argv.push(std::ptr::null());
    let c_env: Vec<(CString, CString)> = env.iter().map(|(k, v)| Ok((to_c(k)?, to_c(v)?))).collect::<io::Result<_>>()?;
    let fail_msg = format!("bTerm: cannot run {}: ", argv[0]);

    let mut master: RawFd = -1;
    let mut slave: RawFd = -1;
    // SAFETY: openpty fills the two descriptors; the optional pointers are
    // either null or point to live structs.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            termios.map_or(std::ptr::null_mut(), |t| t as *const libc::termios as *mut libc::termios),
            ws as *const libc::winsize as *mut libc::winsize,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }

    // SAFETY: bTerm is single-threaded here. The child only calls
    // async-signal-safe functions (plus setenv, safe without other threads)
    // before exec.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        let err = io::Error::last_os_error();
        unsafe {
            libc::close(master);
            libc::close(slave);
        }
        return Err(err);
    }
    if pid == 0 {
        unsafe {
            libc::close(master);
            libc::setsid();
            libc::ioctl(slave, libc::TIOCSCTTY as _, 0);
            libc::dup2(slave, 0);
            libc::dup2(slave, 1);
            libc::dup2(slave, 2);
            if slave > 2 {
                libc::close(slave);
            }
            // Undo what bTerm set up for itself.
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            for sig in [
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGHUP,
                libc::SIGCHLD,
                libc::SIGWINCH,
                libc::SIGPIPE,
                libc::SIGTSTP,
                libc::SIGTTIN,
                libc::SIGTTOU,
                libc::SIGCONT,
            ] {
                libc::signal(sig, libc::SIG_DFL);
            }
            for (k, v) in &c_env {
                libc::setenv(k.as_ptr(), v.as_ptr(), 1);
            }
            libc::execvp(c_argv[0], c_argv.as_ptr());
            // Only reached when exec failed.
            let err = io::Error::last_os_error().to_string();
            libc::write(2, fail_msg.as_ptr().cast(), fail_msg.len());
            libc::write(2, err.as_ptr().cast(), err.len());
            libc::write(2, b"\r\n".as_ptr().cast(), 2);
            libc::_exit(127);
        }
    }
    // SAFETY: descriptors we own.
    unsafe {
        libc::close(slave);
        let flags = libc::fcntl(master, libc::F_GETFD);
        libc::fcntl(master, libc::F_SETFD, flags | libc::FD_CLOEXEC);
    }
    set_nonblocking(master)?;
    Ok((master, pid))
}

fn try_wait(pid: libc::pid_t) -> Option<i32> {
    let mut status = 0;
    // SAFETY: waitpid writes the status.
    let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    if r != pid {
        return None;
    }
    if libc::WIFEXITED(status) {
        Some(libc::WEXITSTATUS(status))
    } else if libc::WIFSIGNALED(status) {
        Some(128 + libc::WTERMSIG(status))
    } else {
        None
    }
}

fn foreground_process(master: RawFd) -> Option<String> {
    // SAFETY: tcgetpgrp only reads.
    let pgid = unsafe { libc::tcgetpgrp(master) };
    if pgid <= 0 {
        return None;
    }
    process_name(pgid)
}

#[cfg(target_os = "macos")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buf = [0u8; 4096];
    // SAFETY: proc_pidpath writes at most buf.len() bytes.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    let path = String::from_utf8_lossy(&buf[..n as usize]).into_owned();
    path.rsplit('/').next().map(str::to_owned)
}

#[cfg(target_os = "linux")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    if let Some(name) = exe.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()) {
        return Some(name);
    }
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn process_name(_pid: libc::pid_t) -> Option<String> {
    None
}

/// Read into `buf`; `Ok(None)` means "nothing available right now".
fn read(fd: RawFd, buf: &mut [u8]) -> io::Result<Option<usize>> {
    loop {
        // SAFETY: buf is valid for buf.len() bytes.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n >= 0 {
            return Ok(Some(n as usize));
        }
        let err = io::Error::last_os_error();
        match err.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(None),
            _ => return Err(err),
        }
    }
}

/// Write as much of `buf` as the descriptor takes; returns the count written.
fn write(fd: RawFd, buf: &[u8]) -> io::Result<usize> {
    loop {
        // SAFETY: buf is valid for buf.len() bytes.
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let err = io::Error::last_os_error();
        match err.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(0),
            _ => return Err(err),
        }
    }
}

/// Write all of `buf` to a blocking descriptor (the real terminal).
fn write_all(fd: RawFd, mut buf: &[u8]) -> io::Result<()> {
    while !buf.is_empty() {
        let n = write(fd, buf)?;
        if n == 0 {
            // A terminal in non-blocking mode that is momentarily full.
            let mut p = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
            // SAFETY: one valid pollfd.
            unsafe { libc::poll(&mut p, 1, 1000) };
            continue;
        }
        buf = &buf[n..];
    }
    Ok(())
}
