//! Pseudo-terminal plumbing: start the child on a pty, resize it, and the
//! few raw system calls the event loop needs.

use std::ffi::CString;
use std::io;
use std::os::fd::RawFd;

/// A program running on its own pseudo-terminal.
pub struct Child {
    pub master: RawFd,
    pub pid: libc::pid_t,
}

pub fn window_size(fd: RawFd) -> Option<libc::winsize> {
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

pub fn set_window_size(fd: RawFd, ws: &libc::winsize) {
    // SAFETY: TIOCSWINSZ reads the winsize we pass.
    unsafe {
        libc::ioctl(fd, libc::TIOCSWINSZ, ws as *const libc::winsize);
    }
}

pub fn get_termios(fd: RawFd) -> io::Result<libc::termios> {
    // SAFETY: tcgetattr fills the struct on success.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(t)
    }
}

pub fn set_termios(fd: RawFd, t: &libc::termios) -> io::Result<()> {
    // SAFETY: plain system call on a valid struct.
    if unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Raw mode: every byte the user types reaches us unprocessed.
pub fn make_raw(t: &libc::termios) -> libc::termios {
    let mut raw = *t;
    // SAFETY: cfmakeraw only edits the struct.
    unsafe { libc::cfmakeraw(&mut raw) };
    raw.c_cc[libc::VMIN] = 1;
    raw.c_cc[libc::VTIME] = 0;
    raw
}

pub fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor we own.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Start `argv` on a new pty of size `ws`, with `env` added to its environment.
///
/// `termios` gives the child the line settings the user's terminal had before
/// bterm switched it to raw mode.
pub fn spawn(argv: &[String], ws: &libc::winsize, termios: Option<&libc::termios>, env: &[(String, String)]) -> io::Result<Child> {
    if argv.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no command"));
    }
    // Everything the child needs is allocated before fork().
    let to_c = |s: &str| CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in argument"));
    let c_args: Vec<CString> = argv.iter().map(|a| to_c(a)).collect::<io::Result<_>>()?;
    let mut c_argv: Vec<*const libc::c_char> = c_args.iter().map(|a| a.as_ptr()).collect();
    c_argv.push(std::ptr::null());
    let c_env: Vec<(CString, CString)> = env.iter().map(|(k, v)| Ok((to_c(k)?, to_c(v)?))).collect::<io::Result<_>>()?;
    let fail_msg = format!("bterm: cannot run {}: ", argv[0]);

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

    // SAFETY: bterm is single-threaded here. The child only calls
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
            // Undo what bterm set up for itself.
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
    Ok(Child { master, pid })
}

/// Has the child exited? Returns its exit code (128 + signal if killed).
pub fn try_wait(pid: libc::pid_t) -> Option<i32> {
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

/// Name of the program in the foreground of the pty (what the user is
/// interacting with), e.g. `vim` or `zsh`.
pub fn foreground_process(master: RawFd) -> Option<String> {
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
pub fn read(fd: RawFd, buf: &mut [u8]) -> io::Result<Option<usize>> {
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
pub fn write(fd: RawFd, buf: &[u8]) -> io::Result<usize> {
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
pub fn write_all(fd: RawFd, mut buf: &[u8]) -> io::Result<()> {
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
