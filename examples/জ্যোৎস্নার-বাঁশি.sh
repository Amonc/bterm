#!/usr/bin/env bash
# জ্যোৎস্নার বাঁশি — রঙিন ASCII সংস্করণ
#
# Written for bTerm: almost every word uses a letter combination that a
# terminal without Bangla shaping breaks (ে/ো on joined letters, আ before a
# letter, র্ with a vowel sign, joined letter + া/ী, ৃ). Run it with and
# without bTerm to see the difference.

R=$'\e[0m'; B=$'\e[1m'; D=$'\e[2m'; I=$'\e[3m'
GOLD=$'\e[38;5;220m'; ORANGE=$'\e[38;5;208m'; BROWN=$'\e[38;5;136m'
SKY=$'\e[38;5;117m'; BLUE=$'\e[38;5;39m'; GREEN=$'\e[38;5;114m'
PINK=$'\e[38;5;211m'; PURPLE=$'\e[38;5;141m'; GREY=$'\e[38;5;245m'
MOON=$'\e[38;5;230m'; FIRE=$'\e[38;5;190m'; RAIN=$'\e[38;5;75m'

line() { printf '%s%s%s\n' "$1" "  ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~ ~" "$R"; }

# --- বাঁশি ---
echo
printf '%s' "$GREY"
cat <<'EOF'
                    ♪          ♫            ♪
              ♫          ♪            ♫          ♪
EOF
printf '%s' "$BROWN"
cat <<'EOF'
   .------------------------------------------------------------.
  (  O    (o)   (o)   (o)   (o)   (o)   (o)                   )===
   '------------------------------------------------------------'
EOF
printf '%s' "$R"

# --- শিরোনাম ---
echo
printf '        %s%s✦  ✦  ✦   জ্যোৎস্নার বাঁশি   ✦  ✦  ✦%s\n' "$B" "$GOLD" "$R"
printf '              %s%s— স্রোতের ধারে প্রেমের সুর —%s\n' "$I" "$ORANGE" "$R"
echo
line "$BLUE"
echo

# --- স্থায়ী ---
chorus() {
  printf '  %s%s❀ স্থায়ী ❀%s\n' "$B" "$PINK" "$R"
  printf '  %s%s♪  ও বাঁশি, জ্যোৎস্না রাতে কে বাজায় তোরে?%s\n' "$B" "$GOLD" "$R"
  printf '  %s%s♫  স্রোতের টানে প্রাণ যে আমার ভেসে যায় দূরে।%s\n' "$B" "$GOLD" "$R"
  [ "$1" = full ] && printf '  %s%s♪  ও বাঁশি, জ্যোৎস্না রাতে কে বাজায় তোরে॥%s\n' "$B" "$GOLD" "$R"
  echo
}

verse() { # $1 = color, $2 = title, rest = lines
  local c=$1 t=$2; shift 2
  printf '  %s%s❁ %s ❁%s\n' "$B" "$c" "$t" "$R"
  for l in "$@"; do printf '  %s│%s  %s\n' "$c" "$R" "$l"; done
  echo
}

chorus full

# --- আষাঢ় ---
printf '%s' "$GREY"
cat <<'EOF'
          .--.             .--.
       .-(    ).        .-(    ).
      (___.__)__)      (___.__)__)
EOF
printf '%s' "$RAIN"
cat <<'EOF'
        '  '  '  '        '  '  '  '
       '  '  '  '        '  '  '  '
EOF
printf '%s' "$R"
verse "$RAIN" "অন্তরা ১ · আষাঢ়" \
  "আষাঢ় মেঘে আকাশ কালো, বৃষ্টি পড়ে টুপটাপ," \
  "ক্ষেতের আলে দাঁড়িয়ে দেখি কৃষ্ণচূড়ার ছাপ।" \
  "শ্রাবণ-স্রোতে ভাসিয়ে দিলাম কাগজ-নৌকা খানি," \
  "তোর সুরেতে ভেসে এলো আমার চোখের পানি॥"

printf '  %s%s♪  ও বাঁশি, জ্যোৎস্না রাতে কে বাজায় তোরে?%s\n\n' "$B" "$GOLD" "$R"

# --- কার্তিক ---
printf '%s' "$MOON"
cat <<'EOF'
                                     _.._
         *        .        *       .' .-'`
    .         *        .          /  /
         .         *        .     \  '.___.;
                                   '._  _.'
EOF
printf '%s' "$R"
verse "$PURPLE" "অন্তরা ২ · কার্তিক" \
  "কার্তিকের ওই জ্যোৎস্না রাতে আঁধার গেছে সরে," \
  "প্রেমের কথা বলবো বলে কৈশোর গেল ঝরে।" \
  "উজ্জ্বল চাঁদ দর্পণ হয়ে নদীর বুকে ভাসে," \
  "সন্ধ্যা-তারা চুপটি করে তোর সুরে রে হাসে॥"

chorus

# --- পৌষ ---
printf '%s' "$SKY"
cat <<'EOF'
                 \/          \/
        __/\__         \/
   ~~~~~\____/~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
     ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
EOF
printf '%s' "$R"
verse "$SKY" "অন্তরা ৩ · পৌষ" \
  "পৌষের ভোরে কুয়াশা ঢাকা স্রোতের ধারে মাঝি," \
  "তোর সুরেতে স্বপ্ন বোনে, ঘুম ভাঙে না আজি।" \
  "সূর্যের আলো ছড়িয়ে পড়ে ঘ্রাণে ভরা প্রাণে," \
  "বাঁশি রে তুই থামিস না আর, বাজিস আমার গানে॥"

# --- শেষ ---
printf '  %s%s❀ শেষ স্থায়ী ❀%s\n' "$B" "$PINK" "$R"
printf '  %s%s♪  ও বাঁশি, জ্যোৎস্না রাতে কে বাজায় তোরে?%s\n' "$B" "$GOLD" "$R"
printf '  %s%s♫  স্রোতের টানে প্রাণ যে আমার ভেসে যায় দূরে।%s\n' "$B" "$GOLD" "$R"
printf '  %s%s♪  ও বাঁশি... ও বাঁশি... জ্যোৎস্না রাতে॥%s\n' "$I$D" "$GOLD" "$R"
echo
line "$BLUE"
printf '%s                    ♪   ♫   ♪   ♫   ♪%s\n\n' "$GREY" "$R"
