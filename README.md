# bTerm — Bangla in any terminal

Most terminals cannot shape Bangla: conjuncts fall apart, vowel signs land on
the wrong side of their letter, and columns drift. **bTerm** fixes that
without changing your terminal or your programs. Run your shell inside it and
everything — `ls`, `cat`, `git log`, `vim`, `less`, scripts, any CLI — shows
correct Bangla.

![bTerm demo](docs/images/demo.png)

It works like [bicon](https://github.com/behdad/bicon) does for Arabic: bTerm
sits between your programs and the terminal (like tmux), shapes the text itself,
and hands the terminal simple, pre-drawn glyphs from its own font, **Bangla
Terminal Mono**, one glyph per cell. The terminal only has to draw fixed-width
pictures, which every terminal can do.

## Install

Build from source (Rust 1.80 or newer):

```sh
cargo install --path crates/bterm      # or: cargo build --release
bterm font install                     # puts Bangla Terminal Mono in your user font folder
```

Then **restart your terminal app** so it sees the new font, and check:

```sh
bterm demo
bterm doctor     # what bterm detected, and how to fix the usual problems
```

Most terminals use installed fonts as a fallback automatically (Terminal.app,
GNOME Terminal, Konsole, kitty). For iTerm2, WezTerm, Ghostty and VS Code,
`bterm doctor` prints the one setting to change.

## Use

```sh
bterm                  # your shell, with Bangla rendering
bterm -- vim notes.md  # one program
```

Inside bTerm, press **Ctrl-]** and then:

| key | does |
|-----|------|
| `[` | copy mode: move with arrows or `hjkl`, `v` select, `V` lines, `y` copy, `q` quit |
| `m` | switch between bTerm's glyphs and plain Unicode |
| `w` | cycle the width model |
| `r` | redraw the screen |
| `?` | show the keys |
| `Ctrl-]` | send a literal Ctrl-] |

**Copy and paste.** Copying with the mouse gives real Bangla text: while bTerm
runs it watches the clipboard and replaces its glyphs with the Unicode text
they stand for. Over SSH, use copy mode (it copies through the terminal with
OSC 52), or fix a copied text afterwards with `pbpaste | bterm decode`.

Other commands:

```sh
bterm encode "বাংলা"        # Unicode -> terminal glyphs (also reads stdin)
bterm decode                # terminal glyphs -> Unicode (reads stdin)
bterm fix-clipboard         # convert glyphs already on the clipboard
bterm font status|install|uninstall|export DIR
```

## How it works

![a song with ASCII art, drawn by bTerm](docs/images/song.png)

1. **Clusters.** Text is split into Bangla orthographic clusters (Unicode 15.1
   rules plus the `অ্যা` extension HarfBuzz uses).
2. **Cells.** Every program decides on its own how many cells a cluster takes,
   and they disagree: glibc, vim, less and git give vowel signs like া ি ে their
   own cell; macOS's C library and zsh do not. bTerm follows the program in
   front, so columns never drift:
   * on Linux it asks the C library, like the programs do;
   * on macOS it draws every vowel sign in its own cell (the readable layout)
     and translates the cursor movements of shells, which count the other way.
3. **Glyphs.** Each cluster maps to private-use code points in Bangla Terminal
   Mono that draw it across exactly that many cells.

### The font

Bangla Terminal Mono is a pixel font generated from the centre lines of Noto
Sans Bengali, redrawn with one fixed pen. Every letter has the same stroke
weight, the same headline and the same height, and a letter keeps the same
width wherever it appears. Spare room in a cell is shared evenly, so lines have
a steady rhythm. It covers about 6,300 clusters (99.99 % of real-world Bangla
text) in Regular and Bold.

The font contains no ordinary Bangla characters and is only useful with bTerm.

## Limits

* The terminal gives each vowel sign its own cell, so words with vowel signs
  look a little airier than in print.
* The longest stacked conjuncts (ন্ত্র, স্ত্রী) keep a little space around them.
* `ls -C` on macOS pads its columns by the narrow count, so multi-column
  listings of Bangla file names can be slightly uneven.
* Very short-lived programs started from a shell (under ~20 ms) may be laid out
  with the shell's width model instead of their own.
* Windows is not supported.

## Library

`crates/bterm-core` is a dependency-light Rust library with the segmentation,
width models, encoder and decoder. TUI programs can use it directly to print
Bangla that lines up in any terminal with the font installed:

```rust
use bterm_core::{encode, decode, WidthModel};
let shown = encode("বাংলা", &WidthModel::Wide);
assert_eq!(decode(&shown), "বাংলা");
```

## Development

```text
crates/bterm-core   clusters, widths, cluster map, encode/decode   (Rust)
crates/bterm        the wrapper: pty, terminal emulator, renderer   (Rust)
pixelfont/          the pixel font generator                       (Python)
fontgen/            shared Bangla data, corpus counts, code points  (Python)
tests/e2e/          end-to-end checks against real programs        (Python)
```

```sh
cargo test --workspace                                        # unit tests
cd tests/e2e && uv run --with pyte python run.py              # end-to-end
cd fontgen && uv run python -I ../pixelfont/build.py          # rebuild the fonts (~3 min)
```

After rebuilding the fonts, regenerate the cross-check vectors
(`uv run python -I -m bterm_fontgen.vectors data/cluster_freq.tsv
../crates/bterm-core/tests/vectors.tsv`), compress the fonts into
`crates/bterm/assets/` with Brotli, and rebuild bterm. `scripts/release.sh`
does all of it.

## Licence

* Code: MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT),
  [LICENSE-APACHE](LICENSE-APACHE)).
* Font: SIL Open Font License 1.1 ([fonts/OFL.txt](fonts/OFL.txt)). The glyphs
  are traced from Noto Sans Bengali by the Noto Project Authors.
