#!/bin/sh
# Retake the README comparison images: real Terminal.app screenshots of
# examples/জ্যোৎস্নার-বাঁশি.sh, without and with bTerm (macOS only; needs bterm on PATH and
# screen-recording permission for the terminal running this script).
#
#   scripts/readme-shots.sh            writes docs/images/{without,with}-bterm.png
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
W=$(mktemp -d /tmp/bterm-shots.XXXXXX)

# --- what runs in the window: the top of the poem (flute, title, chorus, first verse)
cat > "$W/demo.sh" <<EOF2
#!/bin/zsh -f
clear
bash "$ROOT/examples/জ্যোৎস্নার-বাঁশি.sh" | sed -n 2,28p
print -n "\e[?25l"
read -s
print -n "\e[?25h"
EOF2
chmod +x "$W/demo.sh"

# --- one window each, screenshot ---------------------------------------------
shot() { # $1 = without | with
  if [ "$1" = with ]; then run="clear; bterm -- $W/demo.sh; exit"
  else run="clear; BTERM= $W/demo.sh; exit"; fi
  wid=$(osascript <<OSA
tell application "Terminal"
  set t to do script ""
  set w to (first window whose selected tab is t)
  set number of columns of t to 76
  set number of rows of t to 29
  delay 2
  -- If bTerm autostarts in new windows, leave it for the plain screenshot
  -- (exit code 97 makes the shell carry on without bTerm).
  if "$1" is "without" then
    do script "[ -n \"\${BTERM:-}\" ] && exit 97" in t
    delay 2
  end if
  do script "$run" in t
  return id of w
end tell
OSA
)
  sleep 5
  screencapture -o -x -l "$wid" "$W/$1.png"
  osascript -e "tell application \"Terminal\" to close (every window whose id is $wid)" >/dev/null 2>&1 || true
}
shot without
shot with

# --- crop the title bar, round the corners -------------------------------------
cd "$ROOT/fontgen" && uv run --quiet --with pillow python -I - "$W" "$ROOT/docs/images" <<'PY'
import sys
from PIL import Image, ImageDraw
src, dst = sys.argv[1], sys.argv[2]
TITLE = 65  # Terminal.app title bar at 2x
ims, bottoms = {}, []
for mode in ("without", "with"):
    im = Image.open(f"{src}/{mode}.png").convert("RGBA")
    w, h = im.size
    px = im.load()
    bg = px[w // 2, h - 30]
    near = lambda p, t=10: all(abs(a - b) < t for a, b in zip(p[:3], bg[:3]))
    # A thin stray line in the left margin between rows (the mouse pointer
    # parked over the window) is not part of the output: paint it over.
    for y in range(TITLE + 2, h - 2):
        run = [x for x in range(10, 60) if not near(px[x, y], 25)]
        if len(run) >= 8 and all(near(px[x, y - 2], 25) and near(px[x, y + 2], 25) for x in run):
            for x in run:
                for dy in (-1, 0, 1):
                    px[x, y + dy] = bg
    ink = [y for y in range(TITLE, h - 10) if any(not near(px[x, y]) for x in range(20, w - 20, 3))]
    ims[mode] = im
    bottoms.append(ink[-1] + 22)
bottom = max(bottoms)  # same height for both, so they line up side by side
for mode, im in ims.items():
    out = im.crop((0, TITLE, im.size[0], bottom))
    mask = Image.new("L", out.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, out.size[0] - 1, out.size[1] - 1), 22, fill=255)
    out.putalpha(mask)
    out.save(f"{dst}/{mode}-bterm.png", optimize=True)
    print(f"{dst}/{mode}-bterm.png", out.size)
PY
rm -rf "$W"
