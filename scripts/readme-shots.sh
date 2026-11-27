#!/bin/sh
# Retake the README comparison images: real Terminal.app screenshots of the
# same commands, without and with bTerm (macOS only; needs bterm on PATH and
# screen-recording permission for the terminal running this script).
#
#   scripts/readme-shots.sh            writes docs/images/{without,with}-bterm.png
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
W=$(mktemp -d /tmp/bterm-shots.XXXXXX)
DIR="$W/কবিতা"
mkdir -p "$DIR"

# --- the sample folder ------------------------------------------------------
cat > "$DIR/আমার-সোনার-বাংলা.txt" <<'TXT'
আমার সোনার বাংলা, আমি তোমায় ভালোবাসি।
চিরদিন তোমার আকাশ, তোমার বাতাস, আমার প্রাণে
ও মা, আমার প্রাণে বাজায় বাঁশি॥
ও মা, ফাগুনে তোর আমের বনে ঘ্রাণে পাগল করে,
মরি হায়, হায় রে—
                        — রবীন্দ্রনাথ ঠাকুর
TXT
touch "$DIR/গোধূলির-গল্প.md" "$DIR/শ্রাবণ-সন্ধ্যা.txt" "$DIR/ক্ষেতের-কোণে.txt"
(
  cd "$DIR"
  git init -q
  git config user.name bTerm
  git config user.email bterm@example.invalid
  git add -A && git commit -q -m "প্রথম খসড়া: সোনার বাংলার শুরু"
  echo >> গোধূলির-গল্প.md && git commit -qam "ছন্দ ঠিক করা হলো, শ্রাবণের অনুচ্ছেদ যোগ"
  echo >> ক্ষেতের-কোণে.txt && git commit -qam "বানান সংশোধন: ভালোবাসি, তোমায়, ঘ্রাণে"
)

# --- what runs in the window --------------------------------------------------
cat > "$W/demo.sh" <<EOF2
#!/bin/zsh -f
cd "$DIR"
p() { print -n "\e[38;5;114mকবিতা\e[0m \e[38;5;245m%\e[0m "; print -r -- "\$1"; }
clear
p "ls"; ls -C
p "cat আমার-সোনার-বাংলা.txt"; cat আমার-সোনার-বাংলা.txt
p "git log --oneline"; git -c color.ui=always log --oneline | cat
print -n "\e[38;5;114mকবিতা\e[0m \e[38;5;245m%\e[0m \e[?25l"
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
  set number of columns of t to 84
  set number of rows of t to 19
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
for mode in ("without", "with"):
    im = Image.open(f"{src}/{mode}.png").convert("RGBA")
    w, h = im.size
    px = im.load()
    bg = px[w // 2, h - 30]
    near = lambda p, t=10: all(abs(a - b) < t for a, b in zip(p[:3], bg[:3]))
    ink = [y for y in range(TITLE, h - 10) if any(not near(px[x, y]) for x in range(20, w - 20, 3))]
    out = im.crop((0, TITLE, w, ink[-1] + 22))
    mask = Image.new("L", out.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, out.size[0] - 1, out.size[1] - 1), 22, fill=255)
    out.putalpha(mask)
    out.save(f"{dst}/{mode}-bterm.png", optimize=True)
    print(f"{dst}/{mode}-bterm.png")
PY
rm -rf "$W"
