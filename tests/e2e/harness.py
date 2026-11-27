"""Drive bterm inside a scripted terminal.

The "real terminal" is pyte, an independent VT emulator: bterm's output is
fed into it, and its answers to bterm's start-up queries (cursor position,
device attributes) are written back, exactly as a terminal would.
"""
from __future__ import annotations

import copy, fcntl, os, pty, select, struct, sys, termios, time
from pathlib import Path

import pyte

ROOT = Path(__file__).resolve().parents[2]
BTERM = os.environ.get("BTERM_BIN", str(ROOT / "target/release/bterm"))


class Screen(pyte.HistoryScreen):
    """pyte, minus one crash: it passes `private=True` for `CSI > ... m`
    (xterm's key-modifier options), which is not a colour change at all."""

    def select_graphic_rendition(self, *attrs, private=False):
        if not private:
            super().select_graphic_rendition(*attrs)

    # pyte has no alternate screen; real terminals do, and bterm relies on it
    # to get the shell's screen back after vim or less.
    _ALT = {47, 1047, 1049}

    def set_mode(self, *modes, **kwargs):
        if kwargs.get("private") and self._ALT & set(modes) and getattr(self, "_primary", None) is None:
            self._primary = (copy.deepcopy(self.buffer), copy.copy(self.cursor))
            self.erase_in_display(2)
        super().set_mode(*modes, **kwargs)

    def reset_mode(self, *modes, **kwargs):
        if kwargs.get("private") and self._ALT & set(modes) and getattr(self, "_primary", None) is not None:
            buffer, cursor = self._primary
            self._primary = None
            self.buffer.clear()
            self.buffer.update(buffer)
            self.cursor = cursor
            self.dirty.update(range(self.lines))
        super().reset_mode(*modes, **kwargs)


class Session:
    def __init__(self, argv, rows=24, cols=80, env=None, prefill: bytes = b"", answer_delay: float = 0.0):
        self.rows, self.cols = rows, cols
        self.answer_delay = answer_delay
        self.delayed = []  # (due time, bytes): answers of a slow terminal
        self.screen = Screen(cols, rows, history=100000, ratio=1.0 / rows)
        self.stream = pyte.ByteStream(self.screen)
        self.raw = bytearray()
        if prefill:
            self.stream.feed(prefill)
        env = dict(os.environ if env is None else env)
        env.pop("BTERM", None)
        env.setdefault("TERM", "xterm-256color")
        env.setdefault("LANG", "en_US.UTF-8")
        env["LC_ALL"] = "en_US.UTF-8"
        pid, fd = pty.fork()
        if pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * 9, rows * 18))
            os.execvpe(argv[0], argv, env)
        self.pid, self.fd = pid, fd
        self.screen.write_process_input = self._answer
        self.status = None

    def _answer(self, data):
        if self.answer_delay:
            self.delayed.append((time.time() + self.answer_delay, data.encode()))
        else:
            os.write(self.fd, data.encode())

    def _deliver_delayed(self):
        now = time.time()
        while self.delayed and self.delayed[0][0] <= now:
            os.write(self.fd, self.delayed.pop(0)[1])

    def pump(self, quiet=0.25, limit=10.0):
        """Read output until nothing has arrived for `quiet` seconds."""
        end = time.time() + limit
        last = time.time()
        while time.time() < end:
            self._deliver_delayed()
            if self.delayed:
                last = time.time()
            r, _, _ = select.select([self.fd], [], [], 0.05)
            if r:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    break
                if not data:
                    break
                self.raw += data
                self.stream.feed(data)
                last = time.time()
            elif time.time() - last > quiet:
                break
        return self

    def send(self, data, quiet=0.25):
        if isinstance(data, str):
            data = data.encode()
        os.write(self.fd, data)
        return self.pump(quiet)

    def resize(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.screen.resize(rows, cols)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * 9, rows * 18))
        return self.pump()

    def lines(self):
        return [l.rstrip() for l in self.screen.display]

    def history(self):
        out = []
        for row in self.screen.history.top:
            out.append("".join(row[x].data for x in range(self.cols)).rstrip())
        return out

    def cursor(self):
        return (self.screen.cursor.x, self.screen.cursor.y)

    def wait(self, timeout=5.0):
        end = time.time() + timeout
        while time.time() < end:
            self.pump(0.05, 0.3)
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = os.waitstatus_to_exitcode(status)
                return self.status
        return None

    def close(self):
        try:
            os.kill(self.pid, 9)
            os.waitpid(self.pid, 0)
        except OSError:
            pass
        try:
            os.close(self.fd)
        except OSError:
            pass


def bterm(*args, **kw):
    # Always draw with the font, whether or not it is installed on this machine.
    return Session([BTERM, "-m", "font", *args], **kw)
