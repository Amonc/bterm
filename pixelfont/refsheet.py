"""Reference sheet: real letterforms (Noto Sans Bengali, condensed) over the 12x24 pixel grid."""
import base64, html, subprocess, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
S = 9                                   # screen px per design px
letters = sys.argv[2].split() if len(sys.argv) > 2 else "ক খ গ ঘ ঙ চ ছ জ ঝ ঞ ট ঠ ড ঢ ণ ত থ দ ধ ন প ফ ব ভ ম য র ল শ ষ স হ ড় ঢ় য় ৎ".split()
font = base64.b64encode((ROOT / "fontgen/sources/noto/NotoSansBengali-VF.ttf").read_bytes()).decode()
em = 13 / 0.622 * S                      # headline top on grid row 13
cells = []
for ch in letters:
    w = 12 * S
    grid = "".join(f'<line x1="{x*S}" y1="0" x2="{x*S}" y2="{24*S}" stroke="{"#6a3b3b" if x%12==0 else "#2a2f39"}"/>' for x in range(13))
    grid += "".join(f'<line x1="0" y1="{y*S}" x2="{w}" y2="{y*S}" stroke="{"#8a4a4a" if y in (18,5,7) else "#2a2f39"}"/>' for y in range(25))
    # baseline = 18 rows from the top; headline top should land on row 5 (y=13)
    cells.append(f'''<svg class=cell width="{w}" height="{24*S}"><rect width="100%" height="100%" fill="#1b1f27"/>{grid}
<text x="{w/2}" y="{18*S}" text-anchor="middle" font-size="{em}" fill="#e8ecf3" fill-opacity=".8">{html.escape(ch)}</text></svg>''')
doc = f"""<!doctype html><meta charset=utf-8><style>
@font-face{{font-family:N;src:url(data:font/ttf;base64,{font})}}
body{{background:#14171d;margin:16px;display:flex;flex-wrap:wrap;gap:14px}}
.cell{{position:relative;background:#1b1f27}}
text{{font-family:N;font-variation-settings:'wdth' 62.5,'wght' 380}}
.lab{{position:absolute;bottom:-14px;left:2px;color:#777;font:11px sans-serif}}
</style>{''.join(cells)}<script>document.fonts.ready.then(()=>document.body.dataset.ready=1)</script>"""
out = Path(sys.argv[1]).resolve()
page = out.with_suffix(".html"); page.write_text(doc, encoding="utf-8")
subprocess.run(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome","--headless=new","--disable-gpu","--hide-scrollbars",
  "--virtual-time-budget=5000",f"--screenshot={out}","--window-size=1500,1100","--force-device-scale-factor=1",f"file://{page}"],check=True,capture_output=True)
print(out)
