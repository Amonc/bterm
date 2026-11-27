"""Render terminal output the way a terminal that cannot shape text would:
one glyph per cell, fixed grid, no ligatures. stdin = text with SGR escapes.

    termshot.py OUT.png [font_px] [cols]

Used for the README images: `without bTerm` is the raw output, `with bTerm` is
the same output piped through `bterm encode`.
"""
import base64, html, os, re, subprocess, sys, unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
out = Path(sys.argv[1]).resolve()
size = int(sys.argv[2]) if len(sys.argv) > 2 else 26
cols = int(sys.argv[3]) if len(sys.argv) > 3 else 100
data = sys.stdin.read()

PAL = ["#1d1f21","#cc6666","#b5bd68","#f0c674","#81a2be","#b294bb","#8abeb7","#c5c8c6"]
def xterm(n):
    if n < 8: return PAL[n]
    if n < 16: return PAL[n - 8]
    if n < 232:
        n -= 16; v = [0, 95, 135, 175, 215, 255]
        return "#%02x%02x%02x" % (v[n // 36], v[n // 6 % 6], v[n % 6])
    g = 8 + (n - 232) * 10
    return "#%02x%02x%02x" % (g, g, g)

def width(ch):
    if 0x100000 <= ord(ch) <= 0x10FFFD: return 1
    if unicodedata.combining(ch) or unicodedata.category(ch) in ("Mn","Me","Cf","Mc"): return 0
    return 2 if unicodedata.east_asian_width(ch) in ("W","F") else 1

rows = []
for line in data.split("\n"):
    cells = []; st = {}
    pos = 0
    for m in re.finditer(r"\x1b\[([0-9;]*)m|(.)", line, re.S):
        if m.group(2) is None:
            ps = [int(x or 0) for x in (m.group(1) or "0").split(";")]
            i = 0
            while i < len(ps):
                p = ps[i]
                if p == 0: st = {}
                elif p == 1: st["b"] = 1
                elif p == 2: st["d"] = 1
                elif p == 3: st["i"] = 1
                elif p == 4: st["u"] = 1
                elif p == 7: st["r"] = 1
                elif 30 <= p <= 37: st["fg"] = PAL[p-30]
                elif p == 38 and i + 2 < len(ps) and ps[i+1] == 5:
                    st["fg"] = xterm(ps[i+2]); i += 2
                elif p == 38 and i + 4 < len(ps) and ps[i+1] == 2:
                    st["fg"] = "#%02x%02x%02x" % tuple(ps[i+2:i+5]); i += 4
                i += 1
            continue
        ch = m.group(2)
        w = width(ch)
        if w == 0 and cells:
            cells[-1][0] += ch; continue
        cells.append([ch, dict(st), max(w,1)])
    rows.append(cells)

def cell_html(ch, st, w):
    css = [f"width:{0.6*w}em"]
    fg, bg = st.get("fg", "#d8dee9"), "transparent"
    if st.get("r"): fg, bg = "#16191f", st.get("fg", "#d8dee9")
    css.append(f"color:{fg}")
    if bg != "transparent": css.append(f"background:{bg}")
    if st.get("b"): css.append("font-weight:700")
    if st.get("d"): css.append("opacity:.55")
    if st.get("i"): css.append("font-style:italic")
    if st.get("u"): css.append("text-decoration:underline")
    return f"<span class=c style=\"{';'.join(css)}\">{html.escape(ch)}</span>"

body = "".join("<div class=row>" + "".join(cell_html(*c) for c in r) + "</div>" for r in rows)
loads = []
for style, weight in (("Regular", 400), ("Bold", 700)):
    b64 = base64.b64encode((ROOT / f"fonts/BanglaTerminalMono-{style}.ttf").read_bytes()).decode()
    loads.append(f"new FontFace('BTM','url(data:font/ttf;base64,{b64})',{{weight:'{weight}'}}).load()")
# Fonts are loaded through the Font Loading API and the text is only inserted
# afterwards; otherwise headless Chrome paints the first glyph of each face
# before the face is ready.
doc = f"""<!doctype html><meta charset=utf-8><style>
body{{background:#16191f;margin:14px}}
.t{{font-family:Menlo,'BTM',monospace;font-size:{size}px;line-height:1.25;white-space:pre;color:#d8dee9}}
.row{{height:1.25em}} .c{{display:inline-block;height:1.25em;overflow:visible;vertical-align:top}}
</style><div class=t id=t></div><template id=src>{body}</template><script>
Promise.all([{','.join(loads)}]).then(fs=>{{fs.forEach(f=>document.fonts.add(f));
document.getElementById('t').innerHTML=document.getElementById('src').innerHTML;}});
</script>"""
page = out.with_suffix(".html"); page.write_text(doc, encoding="utf-8")
h = int(len(rows) * size * 1.25 + 40); w = int(cols * size * 0.6 + 40)
subprocess.run(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome","--headless=new","--disable-gpu","--hide-scrollbars",
  "--virtual-time-budget=9000","--run-all-compositor-stages-before-draw",f"--screenshot={out}",f"--window-size={w},{h}",
  "--force-device-scale-factor=1",f"file://{page}"],check=True,capture_output=True)
print(out)
