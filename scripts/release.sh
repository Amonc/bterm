#!/usr/bin/env bash
# Build a bTerm release.
#
#   scripts/release.sh            test, build and package for this machine
#   scripts/release.sh --fonts    also regenerate the pixel fonts first (~3 min)
#   scripts/release.sh --linux    also build Linux arm64 + x86_64 packages (needs Docker)
#
# Output: dist/bterm-<version>-<target>.tar.gz (+ .sha256)
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
export PATH="$HOME/.cargo/bin:$PATH"
FONTS=0; LINUX=0
for a in "$@"; do
  case $a in
    --fonts) FONTS=1 ;;
    --linux) LINUX=1 ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
  esac
done
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p dist
# the npm package downloads the release with the same version
sed -i.bak 's/"version": "[^"]*"/"version": "'"$VERSION"'"/' npm/package.json && rm -f npm/package.json.bak

step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

if [ $FONTS = 1 ]; then
  step "fonts"
  (cd fontgen && uv run python -I ../pixelfont/build.py --styles Regular,Bold)
fi

step "embed fonts and refresh test vectors"
(cd fontgen && uv run python -I - <<'PY'
import brotli
from pathlib import Path
for style in ("Regular", "Bold"):
    src = Path(f"../fonts/BanglaTerminalMono-{style}.ttf")
    if not src.exists():
        raise SystemExit(f"{src} is missing: run with --fonts")
    Path(f"../crates/bterm/assets/BanglaTerminalMono-{style}.ttf.br").write_bytes(
        brotli.compress(src.read_bytes(), quality=11, lgwin=24))
PY
uv run python -I -m bterm_fontgen.vectors data/cluster_freq.tsv ../crates/bterm-core/tests/vectors.tsv 1500)

step "tests"
cargo test --workspace --quiet
(cd tests/e2e && uv run --quiet --with pyte python run.py)

package() { # $1 = target name, $2 = path to the bTerm binary
  local name="bterm-$VERSION-$1" dir
  dir=$(mktemp -d)/$name
  mkdir -p "$dir/fonts"
  cp "$2" "$dir/bterm"
  cp README.md LICENSE-MIT LICENSE-APACHE "$dir/"
  cp fonts/BanglaTerminalMono-Regular.ttf fonts/BanglaTerminalMono-Bold.ttf fonts/OFL.txt "$dir/fonts/"
  tar -C "$(dirname "$dir")" -czf "dist/$name.tar.gz" "$name"
  (cd dist && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
  echo "dist/$name.tar.gz"
}

step "build for this machine"
cargo build --release --quiet
HOST=$(rustc -vV | sed -n 's/host: //p')
package "$HOST" target/release/bterm

# On an Apple Silicon Mac, also build for Intel Macs when that target is installed
# (rustup target add x86_64-apple-darwin).
if [ "$HOST" = aarch64-apple-darwin ] && rustup target list --installed | grep -q x86_64-apple-darwin; then
  step "build for Intel Macs"
  cargo build --release --quiet --target x86_64-apple-darwin
  package x86_64-apple-darwin target/x86_64-apple-darwin/release/bterm
fi

if [ $LINUX = 1 ]; then
  for arch in arm64 amd64; do
    step "build for linux/$arch (Docker)"
    docker run --rm --platform "linux/$arch" -v "$ROOT":/src:ro -v "$ROOT/dist":/out rust:1-bookworm bash -c '
      set -e
      mkdir /work && cd /src && tar --exclude=./target --exclude=./fontgen/.venv --exclude=./dist -cf - . | tar -xf - -C /work
      cd /work && cargo build --release --quiet
      cp target/release/bterm /out/bterm-linux-'"$arch"
    case $arch in arm64) t=aarch64-unknown-linux-gnu ;; amd64) t=x86_64-unknown-linux-gnu ;; esac
    package "$t" "dist/bterm-linux-$arch"
    rm -f "dist/bterm-linux-$arch"
  done
fi

step "done"
ls -lh dist/*.tar.gz
