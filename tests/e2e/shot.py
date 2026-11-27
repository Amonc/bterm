"""Screenshot a scripted bTerm session, drawn the way a terminal that cannot
shape text draws it: one glyph per cell from the fonts in ../../fonts.

    uv run --with pyte python tests/e2e/shot.py OUT.png
"""
import base64, html, os, subprocess, sys, tempfile
from pathlib import Path
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import ROOT, Session, bterm

PALETTE = {"black": "#1d1f21", "red": "#e06c75", "green": "#98c379", "brown": "#e5c07b", "blue": "#61afef",
           "magenta": "#c678dd", "cyan": "#56b6c2", "white": "#d8dee9", "default": None,
           "brightblack": "#5c6370", "brightred": "#e06c75", "brightgreen": "#98c379", "brightbrown": "#e5c07b",
           "brightblue": "#61afef", "brightmagenta": "#c678dd", "brightcyan": "#56b6c2", "brightwhite": "#ffffff"}

def colour(name, fallback):
    if name in PALETTE:
        return PALETTE[name] or fallback
    return "#" + name if len(name) == 6 else fallback

def screen_html(session, title):
    rows = []
    scr = session.screen
    for y in range(scr.lines):
        cells = []
        x = 0
        while x < scr.columns:
            ch = scr.buffer[y][x]
            fg, bg = colour(ch.fg, "#d8dee9"), colour(ch.bg, None)
            if ch.reverse:
                fg, bg = (bg or "#16191f"), fg
            css = [f"color:{fg}"]
            if bg: css.append(f"background:{bg}")
            if ch.bold: css.append("font-weight:700")
            if ch.underscore: css.append("text-decoration:underline")
            if (x, y) == (scr.cursor.x, scr.cursor.y) and not scr.cursor.hidden:
                css.append("outline:1.5px solid #e5c07b;outline-offset:-1.5px")
            cells.append(f"<span class=c style=\"{';'.join(css)}\">{html.escape(ch.data or ' ')}</span>")
            x += 1
        rows.append("<div class=row>" + "".join(cells) + "</div>")
    return f"<div class=win><div class=bar><i></i><i></i><i></i><b>{html.escape(title)}</b></div><div class=t>{''.join(rows)}</div></div>"

def render(panes, out, size=22):
    loads = []
    for style, weight in (("Regular", 400), ("Bold", 700)):
        b64 = base64.b64encode((ROOT / f"fonts/BanglaTerminalMono-{style}.ttf").read_bytes()).decode()
        loads.append(f"new FontFace('BTM','url(data:font/ttf;base64,{b64})',{{weight:'{weight}'}}).load()")
    body = "".join(panes)
    doc = f"""<!doctype html><meta charset=utf-8><style>
body{{background:#0d0f13;margin:22px;display:flex;flex-direction:column;gap:22px;align-items:flex-start}}
.win{{background:#16191f;border-radius:10px;box-shadow:0 10px 30px #0008;overflow:hidden}}
.bar{{height:30px;background:#21252b;display:flex;align-items:center;padding:0 12px;gap:7px;font:13px -apple-system,sans-serif;color:#8a93a3}}
.bar i{{width:11px;height:11px;border-radius:50%;background:#3b4048}} .bar b{{font-weight:500;margin-left:10px}}
.t{{font-family:Menlo,'BTM',monospace;font-size:{size}px;line-height:1.25;white-space:pre;color:#d8dee9;padding:10px 14px}}
.row{{height:1.25em}} .c{{display:inline-block;width:.6em;height:1.25em;overflow:visible;vertical-align:top}}
</style><div id=root></div><template id=src>{body}</template><script>
Promise.all([{','.join(loads)}]).then(fs=>{{fs.forEach(f=>document.fonts.add(f));
document.getElementById('root').outerHTML=document.getElementById('src').innerHTML;}});
</script>"""
    out = Path(out).resolve()
    page = out.with_suffix(".html")
    page.write_text(doc, encoding="utf-8")
    subprocess.run(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "--headless=new", "--disable-gpu",
                    "--hide-scrollbars", "--virtual-time-budget=9000", "--run-all-compositor-stages-before-draw",
                    f"--screenshot={out}", f"--window-size={WIDTH},{HEIGHT}", "--force-device-scale-factor=1",
                    f"file://{page}"], check=True, capture_output=True)
    page.unlink()
    return out

WIDTH, HEIGHT = 1180, 1500

def main():
    out = sys.argv[1]
    tmp = tempfile.mkdtemp(prefix="bterm-shot-")
    work = os.path.join(tmp, "প্রকল্প")
    os.makedirs(work)
    for name, text in [("কবিতা.txt", "আমার সোনার বাংলা, আমি তোমায় ভালোবাসি।\nচিরদিন তোমার আকাশ, তোমার বাতাস, আমার প্রাণে বাজায় বাঁশি॥\nও মা, ফাগুনে তোর আমের বনে ঘ্রাণে পাগল করে,\nমরি হায়, হায় রে—\n"),
                       ("হিসাব-২০২৬.csv", "নাম,পরিমাণ\nচাল,১২০\n"), ("নথিপত্র.md", "# নথিপত্র\n"), ("README.md", "# demo\n")]:
        open(os.path.join(work, name), "w").write(text)
    git = ["git", "-C", work, "-c", "user.name=রহিম", "-c", "user.email=r@example.com"]
    subprocess.run(["git", "init", "-q", work], check=True)
    for msg in ["প্রথম কমিট: কবিতা যোগ করা হলো", "হিসাবের ফাইল হালনাগাদ", "বানান সংশোধন ও নথিপত্র"]:
        subprocess.run(git + ["add", "-A"], check=True)
        subprocess.run(git + ["commit", "-q", "--allow-empty", "-m", msg], check=True)

    env = dict(os.environ)
    env.update(PS1=r"\[\e[32m\]প্রকল্প\[\e[0m\] $ ", HISTFILE="/dev/null", BASH_SILENCE_DEPRECATION_WARNING="1",
               GIT_PAGER="cat", CLICOLOR="1", LSCOLORS="exfxcxdxbxegedabagacad")
    s = bterm("--", "/bin/bash", "--norc", "--noprofile", rows=17, cols=74, env=env)
    s.pump(0.5)
    s.send(f"cd {work}\r", quiet=0.3)
    s.send("clear\r", quiet=0.3)
    s.send("ls -1\r", quiet=0.4)
    s.send("git log --oneline --format='%C(yellow)%h%Creset %<(34)%s %C(cyan)%an%Creset'\r", quiet=0.6)
    s.send("grep --color=always -n বাংলা কবিতা.txt\r", quiet=0.4)
    s.send("echo \"ক্ষ জ্ঞ ন্ত্র স্ত্রী শ্রু র্ক হৃদয়\"\r", quiet=0.4)
    shell_pane = screen_html(s, "bTerm — bash, ls, git log, grep")
    s.send("vim -u NONE -i NONE -N -n +'set nu' +'syntax off' কবিতা.txt\r", quiet=0.9)
    s.send("2GA নতুন\x1b", quiet=0.5)
    vim_pane = screen_html(s, "bTerm — vim editing a Bangla file")
    s.send(":q!\r", quiet=0.4)
    s.send("exit\r"); s.wait(); s.close()
    print(render([shell_pane, vim_pane], out))

if __name__ == "__main__":
    main()
