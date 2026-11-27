"""End-to-end checks for the bTerm wrapper. Run:  uv run --with pyte python tests/e2e/run.py [filter]"""
import os, subprocess, sys, tempfile, time, traceback
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Session, bterm, BTERM

TMP = tempfile.mkdtemp(prefix="bterm-e2e-")
RESULTS = []

def decode(s):
    return subprocess.run([BTERM, "decode"], input=s.encode(), capture_output=True).stdout.decode()

def has_glyphs(s):
    return any(0x100000 <= ord(c) <= 0x10FFFD for c in s)

def has_raw_bangla(s):
    return any(0x0980 <= ord(c) <= 0x09FF for c in s)

def test(fn):
    RESULTS.append(fn)
    return fn

os.environ["BTERM_CLIPBOARD"] = "osc52"   # never touch the real clipboard from tests

def osc52(raw):
    """Text of the last clipboard write found in bTerm's output."""
    import base64, re
    hits = re.findall(rb"\x1b\]52;c;([A-Za-z0-9+/=]*)\x1b\\", bytes(raw))
    return base64.b64decode(hits[-1]).decode() if hits else None

def shell(**kw):
    env = dict(os.environ)
    env["PS1"] = "$ "
    env["HISTFILE"] = "/dev/null"
    env["BASH_SILENCE_DEPRECATION_WARNING"] = "1"
    s = bterm("--", "/bin/bash", "--norc", "--noprofile", env=env, **kw)
    s.pump(0.4)
    return s

@test
def exit_code_is_passed_on():
    s = bterm("--", "sh", "-c", "exit 7", rows=5, cols=20)
    assert s.wait() == 7, s.status

@test
def piped_output_runs_the_command_directly():
    out = subprocess.run([BTERM, "--", "printf", "কি"], capture_output=True).stdout.decode()
    assert out == "কি", repr(out)

@test
def every_scrolled_line_reaches_real_scrollback():
    s = bterm("--", "seq", "1", "300", rows=10, cols=30)
    s.wait()
    everything = [l for l in s.history() + s.lines() if l]
    assert everything == [str(i) for i in range(1, 301)], everything[:12]

@test
def long_bangla_output_scrolls_cleanly():
    path = os.path.join(TMP, "poem.txt")
    lines = [f"{i} আমার সোনার বাংলা, আমি তোমায় ভালোবাসি।" for i in range(1, 121)]
    open(path, "w").write("\n".join(lines) + "\n")
    s = bterm("--", "cat", path, rows=12, cols=60)
    s.wait()
    got = [decode(l) for l in s.history() + s.lines() if l]
    assert got == lines, (got[:3], lines[:3])
    assert not any(has_raw_bangla(l) for l in s.history() + s.lines())

@test
def interactive_shell_echo_and_cursor():
    s = shell(rows=10, cols=50)
    assert s.lines()[0] == "$", s.lines()[:3]
    s.send("echo ")
    s.send("কি")                      # one cell on macOS, two on glibc
    w = int(subprocess.run([BTERM, "encode", "কি"], capture_output=True).stdout.decode().strip().__len__())
    assert s.cursor() == (7 + w, 0), (s.cursor(), w)
    s.send(" ক্ষ\r")
    lines = s.lines()
    assert decode(lines[0]) == "$ echo কি ক্ষ", repr(lines[0])
    assert decode(lines[1]) == "কি ক্ষ", repr(lines[1])
    assert lines[2] == "$"
    s.send("exit\r")
    assert s.wait() == 0

@test
def typing_a_conjunct_key_by_key_repaints_it():
    s = shell(rows=6, cols=40)
    for ch in "ক্ষ":
        s.send(ch, quiet=0.15)
    line = s.lines()[0]
    assert decode(line) == "$ ক্ষ", repr(decode(line))
    whole = subprocess.run([BTERM, "encode", "ক্ষ"], capture_output=True).stdout.decode().strip()
    assert line == "$ " + whole, (line, whole)
    s.send("\x7f\x7f\x7f", quiet=0.2)   # delete it again
    assert s.lines()[0] == "$", repr(s.lines()[0])
    s.close()

@test
def earlier_screen_content_survives_start_and_exit():
    s = shell(rows=8, cols=40, prefill=b"before 1\r\nbefore 2\r\n")
    assert s.lines()[:3] == ["before 1", "before 2", "$"], s.lines()
    s.send("exit\r")
    s.wait()
    lines = s.lines()
    assert lines[:2] == ["before 1", "before 2"], lines
    assert s.cursor()[0] == 0

VIM = ["vim", "-u", "NONE", "-i", "NONE", "-N", "-n"]

def vim_script(path):
    return [":set nu\r", "5G", "ihello \x1b", "o new line\x1b", "\x04", "\x04", "\x15", "gg", "dd", "G", ":3\r", "A!\x1b", "/line 1\r", "n"]

@test
def vim_ascii_matches_running_it_directly():
    path = os.path.join(TMP, "ascii.txt")
    open(path, "w").write("".join(f"line {i} of the file\n" for i in range(1, 80)))
    direct = Session(VIM + [path], rows=20, cols=60)
    wrapped = bterm("--", *VIM, path, rows=20, cols=60)
    direct.pump(0.6); wrapped.pump(0.8)
    end = time.time() + 4
    while wrapped.lines() != direct.lines() and time.time() < end:
        direct.pump(0.2, 0.5); wrapped.pump(0.2, 0.5)
    assert wrapped.lines() == direct.lines(), "\n".join(f"{a!r}\n{b!r}" for a, b in zip(direct.lines(), wrapped.lines()) if a != b)
    for keys in vim_script(path):
        direct.send(keys, quiet=0.3); wrapped.send(keys, quiet=0.3)
        # Either vim may still be drawing on a busy machine: give both a
        # moment to settle before comparing.
        end = time.time() + 4
        while (wrapped.lines() != direct.lines() or wrapped.cursor() != direct.cursor()) and time.time() < end:
            direct.pump(0.2, 0.5); wrapped.pump(0.2, 0.5)
        assert wrapped.lines() == direct.lines(), (keys, [(a, b) for a, b in zip(direct.lines(), wrapped.lines()) if a != b][:3])
        assert wrapped.cursor() == direct.cursor(), (keys, direct.cursor(), wrapped.cursor())
    direct.send(":q!\r"); wrapped.send(":q!\r")
    assert wrapped.wait() == 0
    direct.close()

@test
def vim_shows_bangla_file_as_glyphs():
    path = os.path.join(TMP, "bn.txt")
    text = ["আমার সোনার বাংলা", "বিশ্ববিদ্যালয়ের ছাত্রছাত্রীরা", "ক্ষ স্ত্রী ন্ত্র", "plain ascii line"]
    open(path, "w").write("\n".join(text) + "\n")
    s = bterm("--", *VIM, path, rows=12, cols=50)
    s.pump(0.8)
    lines = s.lines()
    assert [decode(l) for l in lines[:4]] == text, [decode(l) for l in lines[:4]]
    assert not any(has_raw_bangla(l) for l in lines)
    # move to the end of line 1 and append: the edit must land where vim thinks it is
    s.send("A দেশ\x1b", quiet=0.4)
    assert decode(s.lines()[0]) == "আমার সোনার বাংলা দেশ", decode(s.lines()[0])
    s.send("jx", quiet=0.3)
    s.send(":q!\r")
    assert s.wait() == 0

@test
def alternate_screen_gives_the_shell_screen_back():
    path = os.path.join(TMP, "ascii2.txt")
    open(path, "w").write("in vim\n")
    s = shell(rows=10, cols=50)
    s.send("echo one; echo দুই\r")
    before = s.lines()
    s.send("vim -u NONE -i NONE -N -n " + path + "\r", quiet=0.8)
    assert s.lines()[0] == "in vim", s.lines()[:2]
    s.send(":q\r", quiet=0.5)
    after = s.lines()
    assert after[:3] == before[:3], (before[:4], after[:4])
    s.send("exit\r"); s.wait()

@test
def git_padding_lines_up_because_git_measures_wide():
    # git pads with its own width tables (বাংলা = 5 cells) whatever the C library says.
    repo = os.path.join(TMP, "repo")
    subprocess.run(["git", "init", "-q", repo], check=True)
    subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "বাংলা"], check=True)
    s = bterm("--", "git", "-C", repo, "--no-pager", "log", "--format=[%<(12)%s]", rows=5, cols=40)
    s.wait()
    line = s.lines()[0]
    assert decode(line) == "[বাংলা       ]", repr(decode(line))
    assert len(line) == 14, (len(line), line)

@test
def resize_rewraps_instead_of_cutting_text():
    env = dict(os.environ); env.update(PS1="$ ", HISTFILE="/dev/null", BASH_SILENCE_DEPRECATION_WARNING="1")
    s = bterm("-w", "wide", "--", "/bin/bash", "--norc", "--noprofile", rows=10, cols=60, env=env,
              prefill=b"before bTerm\r\n")
    s.pump(0.5)
    s.send("echo 'আমার সোনার বাংলা, আমি তোমায় ভালোবাসি'\r", quiet=0.5)
    s.resize(10, 30)
    s.resize(10, 60)
    assert "আমার সোনার বাংলা, আমি তোমায় ভালোবাসি" in [decode(l) for l in s.lines()], [decode(l) for l in s.lines()]
    assert "before bTerm" in s.history(), s.history()[:3]
    s.send("exit\r"); s.wait()

@test
def less_wraps_where_less_thinks_the_margin_is():
    path = os.path.join(TMP, "wide.txt")
    open(path, "w").write("বাংলা" * 12 + "\n")
    env = dict(os.environ); env["LESS"] = ""; env["LESSCHARSET"] = "utf-8"
    s = bterm("--", "less", path, rows=6, cols=20, env=env)
    s.pump(0.6)
    # less fills the screen from the bottom, so only look at the text rows.
    rows = [decode(l) for l in s.lines() if l and "বাংলা" in decode(l)]  # skip less's own status line
    assert rows == ["বাংলা" * 4] * 3, rows
    s.send("q"); s.wait()

@test
def zsh_line_editing_keeps_the_cursor_in_step():
    env = dict(os.environ); env["PS1"] = "%% "; env["ZDOTDIR"] = TMP
    open(os.path.join(TMP, ".zshrc"), "w").write("setopt combiningchars\nPS1='%% '\n")
    s = bterm("--", "/bin/zsh", "-d", "-i", rows=8, cols=50, env=env)  # -d: skip system-wide start-up files
    s.pump(0.8)
    assert s.lines()[0] == "%", s.lines()[:2]
    s.send("echo বাংলা", quiet=0.4)
    w = len(subprocess.run([BTERM, "encode", "বাংলা"], capture_output=True).stdout.decode().strip())
    assert s.cursor() == (7 + w, 0), (s.cursor(), w, s.lines()[0])
    # Jump back over the word (Esc-b) and insert in front of it: zsh redraws
    # the tail with cursor movement, so a width disagreement would show here.
    s.send("\x1bbX", quiet=0.4)
    assert decode(s.lines()[0]) == "% echo Xবাংলা", repr(decode(s.lines()[0]))
    s.send("\r", quiet=0.4)
    assert decode(s.lines()[1]) == "Xবাংলা", [decode(l) for l in s.lines()[:3]]
    s.send("exit\r"); s.wait()

@test
def autostart_block_starts_bterm_in_a_new_shell():
    home = os.path.join(TMP, "auto-home"); os.makedirs(home, exist_ok=True)
    # bTerm starts $SHELL: a zsh that skips system-wide start-up files, like the -d below.
    shell = os.path.join(TMP, "auto-shell", "zsh"); os.makedirs(os.path.dirname(shell), exist_ok=True)
    open(shell, "w").write('#!/bin/sh\nexec /bin/zsh -d "$@"\n'); os.chmod(shell, 0o755)
    env = dict(os.environ); env.update(HOME=home, SHELL=shell, PATH=os.path.dirname(BTERM) + ":" + env["PATH"])
    env.pop("ZDOTDIR", None); env.pop("BTERM_NO_AUTOSTART", None)
    rc = os.path.join(home, ".zshrc")
    open(rc, "w").write("PS1='%% '\n")
    out = subprocess.run([BTERM, "autostart", "on"], env=env, capture_output=True, text=True)
    assert out.returncode == 0 and "autostart is on" in out.stdout, out
    # A new interactive shell ends up inside bTerm ...
    s = Session(["/bin/zsh", "-d", "-i"], rows=8, cols=60, env=env)
    s.pump(1.0)
    s.send("echo in=${BTERM:-none}\r", quiet=0.8)
    shown = s.lines()
    assert any(l.startswith("in=0.") for l in shown), shown
    # ... and leaving it closes the window's shell too.
    s.send("exit\r")
    assert s.wait() == 0, s.lines()
    # If bTerm cannot start, the shell carries on as a normal shell.
    fake = os.path.join(TMP, "auto-fake"); os.makedirs(fake, exist_ok=True)
    open(os.path.join(fake, "bterm"), "w").write("#!/bin/sh\nexit 97\n"); os.chmod(os.path.join(fake, "bterm"), 0o755)
    env2 = dict(env); env2["PATH"] = fake + ":" + os.environ["PATH"]
    s = Session(["/bin/zsh", "-d", "-i"], rows=8, cols=60, env=env2)
    s.pump(0.8)
    s.send("echo in=${BTERM:-none}\r", quiet=0.5)
    assert "in=none" in s.lines(), s.lines()
    s.send("exit\r"); s.wait()
    out = subprocess.run([BTERM, "autostart", "off"], env=env, capture_output=True, text=True)
    assert "autostart is off" in out.stdout and open(rc).read() == "PS1='%% '\n", (out, open(rc).read())

@test
def resizing_with_bangla_at_the_prompt_leaves_one_prompt():
    # zsh counts Bangla narrower than it is drawn. When the window narrows, a
    # line wraps that zsh believes still fits; zsh must still find the start
    # of its prompt, or every resize leaves a copy of it behind.
    env = dict(os.environ); env["ZDOTDIR"] = TMP
    open(os.path.join(TMP, ".zshrc"), "w").write("setopt combiningchars\nPS1='user@host ~ %% '\n")
    poem = ["হাজার বছর ধরে আমি পথ হাঁটিতেছি পৃথিবীর পথে,", "সিংহল সমুদ্র থেকে নিশীথের অন্ধকারে মালয় সাগরে", "অনেক ঘুরেছি আমি; বিম্বিসার অশোকের ধূসর জগতে"]
    s = bterm("--", "/bin/zsh", "-d", "-i", rows=14, cols=80, env=env)
    s.pump(0.8)
    s.send("\x1b[200~" + "\n".join(poem) + "\x1b[201~", quiet=0.6)
    for cols in (60, 50, 36, 28, 45, 60, 90, 139, 80):
        s.resize(14, cols); s.pump(0.4)
    shown = [decode(l) for l in s.history() + s.lines() if l]
    assert shown == ["user@host ~ % " + poem[0], poem[1], poem[2]], shown
    # Editing inside the text keeps working: go up two lines, insert at the
    # start; then delete from the end of that line.
    s.send("\x1b[A\x1b[A\x01X", quiet=0.5)
    s.resize(14, 36); s.pump(0.4)
    s.send("\x05\x7f\x7f", quiet=0.5)
    s.resize(14, 100); s.pump(0.4)
    shown = [decode(l) for l in s.history() + s.lines() if l]
    # How much two backspaces delete depends on the shell's own idea of a
    # character (macOS and Linux zsh differ); what matters is one prompt,
    # shortened at its end, and the other lines untouched.
    first = "user@host ~ % X" + poem[0]
    assert len(shown) == 3 and shown[1:] == poem[1:], shown
    assert first.startswith(shown[0]) and len(first) - 4 <= len(shown[0]) < len(first), shown
    s.send("\x03", quiet=0.3); s.send("exit\r"); s.wait()

@test
def windows_console_stream_renders_cleanly():
    # What the Windows console (Server 2022 / Windows 10) sent for a long echo
    # in a 40-column window: one stream that the terminal must wrap every 40
    # characters, vowel signs and hasanta included. BTERM_CONSOLE_HOST makes
    # bTerm treat its program as the Windows console, as it does on Windows.
    prompt = "D:\\work>"
    text = "আষাঢ় মেঘে আকাশ কালো বৃষ্টি পড়ে টুপটাপ ক্ষেতের আলে দাঁড়িয়ে দেখি কৃষ্ণচূড়ার ছাপ"
    path = os.path.join(TMP, "console.bin")
    open(path, "wb").write(("\x1b[2J\x1b[H\r\n" + prompt + "echo " + text + "\r\n" + text + "\x1b[9;1H" + prompt).encode())
    env = dict(os.environ); env["BTERM_CONSOLE_HOST"] = "1"
    chunks = lambda t: ["".join(t[i:i + 40]).rstrip() for i in range(0, len(t), 40)]
    want = [""] + chunks(prompt + "echo " + text) + chunks(text)
    want += [""] * (8 - len(want)) + [prompt]
    # Whatever the width setting (Linux defaults to the C library's), the
    # console's own counting decides.
    for width in ([], ["-w", "system"], ["-w", "narrow"]):
        s = bterm(*width, "--", "/bin/sh", "-c", f"cat {path}; sleep 2", rows=20, cols=40, env=env)
        s.pump(1.0)
        got = [decode(l) for l in s.lines()[:9]]
        assert got == want, (width, "\n".join(f"{a!r}\n{b!r}" for a, b in zip(want, got) if a != b))
        s.close()

@test
def copy_mode_puts_unicode_on_the_clipboard():
    path = os.path.join(TMP, "copy.txt")
    open(path, "w").write("আমার সোনার বাংলা\nsecond line\n")
    s = shell(rows=8, cols=50)
    s.send(f"cd {TMP}; clear\r", quiet=0.4)
    s.send("cat copy.txt\r", quiet=0.4)
    before = s.lines()
    assert decode(before[1]) == "আমার সোনার বাংলা", [decode(l) for l in before[:3]]
    s.send("\x1d[", quiet=0.4)                 # Ctrl-] [
    assert "COPY" in s.lines()[-1], s.lines()
    s.send("kk", quiet=0.3)                     # up to the Bangla line
    s.send("y", quiet=0.5)
    assert osc52(s.raw) == "আমার সোনার বাংলা", repr(osc52(s.raw))
    s.pump(2.2, 3.0)                            # let the "copied" notice expire
    assert s.lines() == before, (before, s.lines())
    # a selection across two lines, cluster-wise
    s.send("\x1d[", quiet=0.4)
    s.send("kk0wvjy", quiet=0.5)
    # Selection is by cells, so where "j" lands on the next line depends on
    # how many cells "আমার " takes in the active layout.
    got = osc52(s.raw)
    assert got in ("সোনার বাংলা\nsecon", "সোনার বাংলা\nsecond"), repr(got)
    s.send("exit\r"); s.wait()

@test
def slow_terminal_answers_do_not_leak_into_the_shell():
    # The real terminal answers bTerm's start-up questions only after bTerm
    # has stopped waiting for them (think: a laggy SSH link).
    env = dict(os.environ); env.update(PS1="$ ", HISTFILE="/dev/null", BASH_SILENCE_DEPRECATION_WARNING="1")
    s = bterm("--", "/bin/bash", "--norc", "--noprofile", rows=8, cols=50, env=env, answer_delay=1.2)
    s.pump(0.6, 4.0)
    s.send("echo ok\r", quiet=0.5)
    text = [l for l in s.lines() if l]
    assert text[-3:] == ["$ echo ok", "ok", "$"], text
    s.send("exit\r"); s.wait()

@test
def copy_mode_reaches_scrolled_off_history_and_quits_cleanly():
    s = shell(rows=6, cols=40)
    s.send("seq 1 40\r", quiet=0.5)
    before = s.lines()
    s.send("\x1d[", quiet=0.4)
    s.send("g", quiet=0.3)                      # top of history
    assert s.lines()[0].startswith("$ seq 1 40"), s.lines()
    s.send("jy", quiet=0.5)
    assert osc52(s.raw) == "1", repr(osc52(s.raw))
    s.pump(2.2, 3.0)
    s.send("\x1d[", quiet=0.4)
    s.send("q", quiet=0.4)
    assert s.lines() == before, (before, s.lines())
    s.send("exit\r"); s.wait()

@test
def less_pages_through_a_file():
    path = os.path.join(TMP, "long.txt")
    open(path, "w").write("".join(f"row {i} বাংলা\n" for i in range(1, 200)))
    env = dict(os.environ); env["LESS"] = ""; env["LESSCHARSET"] = "utf-8"
    s = bterm("--", "less", path, rows=10, cols=40, env=env)
    s.pump(0.6)
    assert decode(s.lines()[0]) == "row 1 বাংলা", decode(s.lines()[0])
    s.send(" ", quiet=0.4)
    assert decode(s.lines()[0]) == "row 10 বাংলা", decode(s.lines()[0])
    s.send("G", quiet=0.4)
    assert decode(s.lines()[8]) == "row 199 বাংলা", [decode(l) for l in s.lines()]
    s.send("g", quiet=0.4)
    assert decode(s.lines()[0]) == "row 1 বাংলা"
    s.send("q")
    assert s.wait() == 0

@test
def resize_repaints_and_tells_the_program():
    s = shell(rows=10, cols=40)
    s.send("echo before\r")
    s.resize(14, 60)
    s.send("tput cols; tput lines\r", quiet=0.5)
    text = "\n".join(s.lines())
    assert "60" in text and "14" in text, text
    s.send("exit\r"); s.wait()

@test
def colours_and_styles_survive():
    s = bterm("--", "printf", r"\033[1;31mলাল\033[0m \033[4;38;5;33mনীল\033[0m \033[7mউল্টো\033[0m\n", rows=4, cols=40)
    s.wait()
    row = s.screen.buffer[0]
    assert row[0].bold and row[0].fg == "red", (row[0].bold, row[0].fg)
    line = s.lines()[0]
    assert decode(line) == "লাল নীল উল্টো", decode(line)
    x = len("লাল ".encode("utf-16-le")) // 2  # not used; positions come from the glyph cells
    blue = [c for c in (row[i] for i in range(40)) if c.underscore]
    assert blue and all(c.fg == "0087ff" for c in blue), [(c.data, c.fg) for c in blue][:3]
    assert any(row[i].reverse for i in range(40))

def main():
    flt = sys.argv[1] if len(sys.argv) > 1 else ""
    failed = 0
    for fn in RESULTS:
        if flt not in fn.__name__:
            continue
        t = time.time()
        try:
            fn()
            print(f"ok    {fn.__name__}  ({time.time() - t:.1f}s)")
        except Exception as e:
            failed += 1
            print(f"FAIL  {fn.__name__}: {type(e).__name__}: {str(e)[:900]}")
            if os.environ.get("TRACE"):
                traceback.print_exc()
    print(f"\n{len([f for f in RESULTS if flt in f.__name__]) - failed} passed, {failed} failed")
    return 1 if failed else 0

if __name__ == "__main__":
    sys.exit(main())
