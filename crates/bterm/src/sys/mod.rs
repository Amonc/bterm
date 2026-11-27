//! The operating-system side of bTerm: the real terminal (console), the
//! program running behind bTerm, and waiting for things to happen.
//!
//! Unix uses a pseudo-terminal and `poll`; Windows uses a pseudo console
//! (ConPTY) and reader threads. Both give the event loop the same events.

/// A terminal size in cells (and pixels, when the terminal reports them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
    pub xpixel: u16,
    pub ypixel: u16,
}

/// Something the event loop has to react to.
#[derive(Debug)]
pub enum Event {
    /// Bytes typed (or answered) by the real terminal.
    Input(Vec<u8>),
    /// The real terminal went away.
    InputClosed,
    /// Bytes written by the program.
    Output(Vec<u8>),
    /// The program side closed.
    OutputClosed,
    /// The real terminal changed size.
    Resized,
    /// The program exited (its exit code is collected with `Child::try_wait`).
    ChildExited,
    /// bTerm continued after being stopped: redraw everything.
    #[cfg_attr(windows, allow(dead_code))]
    Resume,
    /// bTerm was asked to quit; the value is the exit code to report.
    Terminate(i32),
}

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;
