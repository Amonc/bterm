#!/bin/sh
# bTerm installer for macOS and Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/Amonc/bterm/main/install.sh | sh
#
# Downloads the latest release for this machine, checks its checksum, installs
# the `bterm` command and the Bangla Terminal Mono font.
#
#   BTERM_INSTALL_DIR=/some/bin   install the command there
#   BTERM_VERSION=v0.1.0          install a specific release
#   BTERM_AUTOSTART=1 (or 0)      start bTerm in every new terminal, without asking
set -eu

REPO="Amonc/bterm"
say() { printf '%s\n' "$*"; }
fail() { printf 'bterm install: %s\n' "$*" >&2; exit 1; }

command -v curl >/dev/null 2>&1 || fail "curl is required"
command -v tar >/dev/null 2>&1 || fail "tar is required"

case "$(uname -s)" in
  Darwin) os=apple-darwin ;;
  Linux) os=unknown-linux-gnu ;;
  *) fail "unsupported system $(uname -s); bTerm runs on macOS and Linux" ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) cpu=aarch64 ;;
  x86_64 | amd64) cpu=x86_64 ;;
  *) fail "unsupported processor $(uname -m)" ;;
esac
target="$cpu-$os"

version="${BTERM_VERSION:-}"
if [ -z "$version" ]; then
  version=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" |
    sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -1)
  [ -n "$version" ] || fail "could not find the latest release"
fi
name="bterm-${version#v}-$target"
url="https://github.com/$REPO/releases/download/$version/$name.tar.gz"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
say "Downloading bTerm $version for $target ..."
curl -fsSL -o "$tmp/$name.tar.gz" "$url" || fail "no download for $target in release $version"
curl -fsSL -o "$tmp/$name.tar.gz.sha256" "$url.sha256" || fail "could not download the checksum"

want=$(cut -d' ' -f1 "$tmp/$name.tar.gz.sha256")
if command -v shasum >/dev/null 2>&1; then
  got=$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d' ' -f1)
else
  got=$(sha256sum "$tmp/$name.tar.gz" | cut -d' ' -f1)
fi
[ "$want" = "$got" ] || fail "checksum mismatch: the download is damaged"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"

# Where to put the command: a directory you can write to that is on PATH.
dir="${BTERM_INSTALL_DIR:-}"
if [ -z "$dir" ]; then
  if [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
    dir=/usr/local/bin
  elif [ -d /opt/homebrew/bin ] && [ -w /opt/homebrew/bin ]; then
    dir=/opt/homebrew/bin
  else
    dir="$HOME/.local/bin"
  fi
fi
mkdir -p "$dir"
install -m 755 "$tmp/$name/bterm" "$dir/bterm"
say "Installed $dir/bterm"

"$dir/bterm" font install >/dev/null && say "Installed the Bangla Terminal Mono font"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) say ""
     say "Add this to your shell profile so the command is found:"
     say "  export PATH=\"$dir:\$PATH\"" ;;
esac

# Start bTerm in every new terminal? Ask, unless BTERM_AUTOSTART says.
auto="${BTERM_AUTOSTART:-}"
if [ -z "$auto" ] && [ -r /dev/tty ] && [ -w /dev/tty ]; then
  printf '\nStart bTerm automatically in every new terminal? [Y/n] ' >/dev/tty
  read -r answer </dev/tty || answer=n
  case "$answer" in n* | N*) auto=0 ;; *) auto=1 ;; esac
fi
started=0
case "$auto" in
  1 | y* | Y* | on | true) "$dir/bterm" autostart on >/dev/null && started=1 ;;
esac

say ""
if [ "$started" = 1 ]; then
  say "Done. Restart your terminal app: bTerm now starts in every new terminal."
  say "  bterm demo            check that the font is in use"
  say "  bterm autostart off   stop starting it automatically"
else
  say "Done. Restart your terminal app, then run:"
  say "  bterm demo            check that the font is in use"
  say "  bterm                 start your shell with Bangla rendering"
  say "  bterm autostart on    start it in every new terminal from now on"
fi
