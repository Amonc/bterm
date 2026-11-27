<h1 align="center">bTerm</h1>

<p align="center">
  <b>Bangla that works in any terminal.</b><br>
  Correct conjuncts, vowel signs in the right place, columns that stay aligned.<br>
  No changes to your terminal or your programs.
</p>

<p align="center">
  <a href="https://github.com/Amonc/bterm/releases/latest"><img alt="release" src="https://img.shields.io/github/v/release/Amonc/bterm?color=2ea44f"></a>
  <a href="https://github.com/Amonc/bterm/actions/workflows/ci.yml"><img alt="tests" src="https://github.com/Amonc/bterm/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="platforms" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-blue">
  <img alt="licence" src="https://img.shields.io/badge/licence-MIT%20%2F%20Apache--2.0-lightgrey">
</p>

<table>
  <tr>
    <th width="50%">Without bTerm</th>
    <th width="50%">With bTerm</th>
  </tr>
  <tr>
    <td><img src="docs/images/without-bterm.png" alt="A colourful Bangla poem in Terminal.app without bTerm: vowel signs split off, letters overlap, words break apart with gaps"></td>
    <td><img src="docs/images/with-bterm.png" alt="The same poem with bTerm: every word is shaped correctly and evenly spaced"></td>
  </tr>
  <tr>
    <td>Vowel signs split off their letters (জ্যোৎস্না becomes "(জাৎস্না"), letters vanish under আ (আষাঢ়, আমার), words break apart with gaps (ক্ষেতের, বৃষ্টি, প্রেমের).</td>
    <td>Every cluster is shaped correctly and takes exactly the cells the program expects.</td>
  </tr>
</table>

<p align="center"><sub>
  Real screenshots of macOS Terminal.app (title bar cropped) running
  <a href="examples/জ্যোৎস্নার-বাঁশি.sh"><code>examples/জ্যোৎস্নার-বাঁশি.sh</code></a>, without and with bTerm:
  a poem written so that nearly every word uses a letter combination terminals break.
  Retake them with <a href="scripts/readme-shots.sh"><code>scripts/readme-shots.sh</code></a>.
</sub></p>

## Contents

- [Why](#why)
- [Install](#install)
- [Quick start](#quick-start)
- [Using bTerm](#using-bterm)
- [How it works](#how-it-works)
- [Terminal support](#terminal-support)
- [Troubleshooting](#troubleshooting)
- [Limits](#limits)
- [For developers](#for-developers)
- [Licence](#licence)

## Why

Terminals draw one glyph per cell. Bangla does not work that way: `ক্ষ` is one
shape built from three characters, the `ি` of `কি` is drawn *before* its
letter, and programs disagree about how many cells a word takes. Most terminals
get some or all of this wrong, so Bangla file names, commit messages and CLI
output come out broken.

bTerm fixes it from the outside. You run your shell inside bTerm, the same way
you would use tmux, and everything in it shows correct Bangla: `ls`, `cat`,
`git log`, `vim`, `less`, your own scripts.

| | Without bTerm | With bTerm |
|---|---|---|
| Conjuncts (`ক্ষ`, `ন্ত্র`, `স্ত্রী`) | split into separate letters | drawn as one shape |
| Vowel signs (`ি`, `ে`, `ো`) | wrong side, or on top of the next letter | in the right place |
| Tables and columns | drift out of line | stay aligned |
| Cursor while editing Bangla | lands in the wrong place | follows the text |
| Copy and paste | depends on the terminal | real Unicode Bangla |
| Your terminal and programs | — | unchanged |

<details>
<summary><b>What breaks, exactly?</b> Measured in macOS Terminal.app</summary>

| Pattern | Examples | Without bTerm |
|---|---|---|
| `ে`/`ো` on a joined letter | ক্ষেত, প্রেম, স্রোত, জ্যোৎস্না | the sign splits into a `(` in front and the word falls apart |
| Two `ে`/`ো` in one word | মেঘের, ভোরের, দেখেছি, কৈশোর | the second sign detaches or goes missing |
| `আ` followed by a letter | আমার, আকাশ, আঁধার, আষাঢ় | the next letter disappears under `আ` |
| `র্` (reph) with a vowel sign | কর্মে, সূর্যের, কার্তিক, দর্পণ | wide gaps open inside the word |
| Joined letter + `া`/`ী` | প্রাণে, ঘ্রাণে, সন্ধ্যা, স্ত্রী | `া`/`ী` drifts off on its own |
| `ৃ` with a joined letter | বৃষ্টি, দৃষ্টি | the word splits in two |

Simple letters with one vowel sign (কি, মা, সুর) mostly survive, which is why
broken Bangla in a terminal often looks *almost* right until a real sentence
comes along.
[`examples/জ্যোৎস্নার-বাঁশি.sh`](examples/জ্যোৎস্নার-বাঁশি.sh) uses these
patterns in nearly every word.

</details>

## Install

Pick one way for your system:

| System | Recommended | Also works |
|---|---|---|
| **macOS** | [Homebrew](#homebrew-macos-and-linux) | [install script](#install-script-macos-and-linux), [npm](#npm-macos-linux-and-windows) |
| **Linux** | [install script](#install-script-macos-and-linux) | [Homebrew](#homebrew-macos-and-linux), [npm](#npm-macos-linux-and-windows) |
| **Windows** | [PowerShell one-liner](#windows) | [npm](#npm-macos-linux-and-windows), [manual download](#manual-download) |

Installing with more than one leaves several copies of `bterm` around; the
first one on your `PATH` wins.

### Windows

In PowerShell (no administrator rights needed):

```powershell
irm https://raw.githubusercontent.com/Amonc/bterm/main/install.ps1 | iex
```

It downloads the latest release, checks its checksum, installs `bterm.exe` for
your user, adds it to `PATH` and installs the font. Then one setting in
**Windows Terminal 1.21 or newer**:

> Settings › Profiles › Defaults › Appearance › Font face:
> `Cascadia Mono, Bangla Terminal Mono`

Open a new tab and run `bterm demo`. Needs Windows 10 (version 2004) or
Windows 11 with Windows Terminal; `npm install -g bterm-cli` works too.

<table>
  <tr>
    <th width="50%">Windows Terminal without bTerm</th>
    <th width="50%">With bTerm</th>
  </tr>
  <tr>
    <td><img src="docs/images/windows-without-bterm.png" alt="Bangla in Windows Terminal without bTerm: vowel signs detached and letters overlapping"></td>
    <td><img src="docs/images/windows-with-bterm.png" alt="The same text in Windows Terminal with bTerm: every word shaped correctly"></td>
  </tr>
</table>

### Homebrew (macOS and Linux)

```sh
brew install amonc/tap/bterm
bterm font install
```

### Install script (macOS and Linux)

```sh
curl -fsSL https://raw.githubusercontent.com/Amonc/bterm/main/install.sh | sh
```

It downloads the latest release for your machine, verifies its checksum, and
installs the `bterm` command and the font.

### npm (macOS, Linux and Windows)

```sh
npm install -g bterm-cli
bterm font install
```

The package is named `bterm-cli`; the command is `bterm`.

### Manual download

Get the archive for your machine from the
[latest release](https://github.com/Amonc/bterm/releases/latest):

| File | For |
|---|---|
| `bterm-<version>-aarch64-apple-darwin.tar.gz` | macOS, Apple Silicon |
| `bterm-<version>-x86_64-apple-darwin.tar.gz` | macOS, Intel |
| `bterm-<version>-x86_64-unknown-linux-gnu.tar.gz` | Linux, Intel/AMD 64-bit |
| `bterm-<version>-aarch64-unknown-linux-gnu.tar.gz` | Linux, ARM 64-bit |
| `bterm-<version>-x86_64-pc-windows-msvc.zip` | Windows, Intel/AMD 64-bit |
| `bterm-<version>-aarch64-pc-windows-msvc.zip` | Windows, ARM 64-bit |

Each has a `.sha256` file next to it. On macOS and Linux:

```sh
tar xzf bterm-*.tar.gz
cd bterm-*/
sudo install bterm /usr/local/bin/     # or copy it anywhere on your PATH
bterm font install                     # installs the Bangla Terminal Mono font for your user
```

On macOS, a binary downloaded with a browser is blocked until you clear the
quarantine flag: `xattr -d com.apple.quarantine /usr/local/bin/bterm`.

On Windows, unzip it, put `bterm.exe` in a folder on your `PATH`, and run
`bterm font install`.

### From source

Needs Rust 1.80 or newer (on Windows, with the MSVC build tools).

```sh
git clone https://github.com/Amonc/bterm
cd bterm
cargo install --path crates/bterm
bterm font install
```

### After installing

**Restart your terminal app** (on Windows, open a new Windows Terminal tab) so
it sees the new font, then run:

```sh
bterm demo
```

If the "With bTerm" lines show boxes instead of Bangla, see
[Troubleshooting](#troubleshooting).

### Start it automatically

By default you type `bterm` to start a session. To have it in every new
terminal instead:

```sh
bterm autostart on       # undo with: bterm autostart off
```

This adds a small marked block to your shell's start-up file: `~/.zshrc`,
`~/.bashrc` (`~/.bash_profile` on macOS) or fish's `conf.d`, and on Windows
your PowerShell profile. If bTerm cannot start, you get your normal shell.
`bterm autostart status` shows where it is. Both install scripts ask whether to
turn this on.

### Update

| Installed with | Update with |
|---|---|
| Homebrew | `brew upgrade bterm` |
| Install script (macOS, Linux) | run the same `curl ... \| sh` line again |
| PowerShell one-liner (Windows) | run the same `irm ... \| iex` line again |
| npm | `npm install -g bterm-cli@latest` |

After an update that changes the font, `bterm font status` says so: run
`bterm font install` and restart the terminal.

### Uninstall

First `bterm autostart off` (if you turned it on) and `bterm font uninstall`,
then:

| Installed with | Remove with |
|---|---|
| Homebrew | `brew uninstall bterm` |
| Install script (macOS, Linux) | `rm "$(command -v bterm)"` |
| PowerShell one-liner (Windows) | delete `%LOCALAPPDATA%\Programs\bterm` and remove it from your user `PATH` |
| npm | `npm uninstall -g bterm-cli` |

## Quick start

```sh
bterm                    # start your shell inside bTerm
```

Now use the terminal as you always do:

```sh
echo "আমার সোনার বাংলা"
ls                       # Bangla file names
git log                  # Bangla commit messages
vim কবিতা.txt
```

On Windows the same works in PowerShell or cmd:

```powershell
echo "আমার সোনার বাংলা"
Get-ChildItem            # or: dir
git log
Get-Content কবিতা.txt
```

Type `exit` to leave. On Windows bTerm starts PowerShell 7 if it is installed,
otherwise Windows PowerShell; set `BTERM_SHELL` to choose another (for example
`cmd.exe`), or start one directly: `bterm -- cmd.exe`.

## Using bTerm

### Commands

| Command | What it does |
|---|---|
| `bterm` | Run your shell with Bangla rendering |
| `bterm -- <program> [args]` | Run one program, for example `bterm -- vim notes.md` |
| `bterm demo` | Print a sample to check the font is in use |
| `bterm doctor` | Report what bTerm detected and how to fix common problems |
| `bterm autostart on` | Start bTerm in every new terminal (`off`, `status` also exist) |
| `bterm font install` | Install the font for your user (`uninstall`, `status`, `export DIR` also exist) |
| `bterm encode [text]` | Turn Unicode Bangla into terminal glyphs (reads stdin without arguments) |
| `bterm decode [text]` | Turn copied glyphs back into Unicode Bangla |
| `bterm fix-clipboard` | Convert glyphs that are on the clipboard right now |

### Keys inside bTerm

Press **Ctrl-]**, then:

| Key | Action |
|---|---|
| `[` | Copy mode (see below) |
| `m` | Switch between bTerm's glyphs and plain Unicode, to compare |
| `w` | Cycle the width model |
| `r` | Redraw the screen |
| `?` | Show this list |
| `Ctrl-]` | Send a real Ctrl-] to the program |

The prefix key can be changed: `bterm --prefix ctrl-b`.

### Copy and paste

- **Mouse copy just works.** While bTerm runs it watches the clipboard and
  replaces its own glyphs with the Unicode text they stand for, so what you
  paste elsewhere is real Bangla.
- **Copy mode** (`Ctrl-]` then `[`) selects from bTerm's own screen and history:
  move with the arrow keys or `hjkl`, `v` to select, `V` for whole lines, `y` to
  copy, `q` to quit. It also works over SSH.
- **After the fact:** `bterm fix-clipboard` converts glyphs you copied while
  bTerm was not running, on every system. Text can also be decoded by hand:
  `pbpaste | bterm decode` (macOS), `xclip -o -selection clipboard | bterm decode`
  (Linux).

### Options

| Option | Meaning |
|---|---|
| `-w, --width MODEL` | How programs count Bangla cells: `system`, `wide`, `narrow`, `grapheme` |
| `-m, --mode MODE` | `font` (bTerm's glyphs), `passthrough` (plain Unicode, columns kept aligned), `auto` |
| `--profile NAME=MODEL` | Width model for one program, for example `--profile nvim=grapheme` |
| `--no-profiles` | Use one width model for every program |
| `--history N` | Lines kept for copy mode (default 10000) |
| `--exact-cursor` | Do not move the cursor to the start of a cluster |

You should not normally need any of these.

## How it works

It is the idea behind [bicon](https://github.com/behdad/bicon), which does the
same for Arabic, applied to Bangla.

```text
 your programs (zsh, vim, git ...)   write ordinary Unicode Bangla
            │
      ┌─────▼──────┐   1. split the text into Bangla clusters
      │   bTerm    │   2. count cells the way the program in front counts them
      │            │   3. replace each cluster with pre-drawn glyphs,
      └─────┬──────┘      one glyph per cell
            │
 your terminal + Bangla Terminal Mono   only draws simple fixed-width glyphs
```

1. **Clusters.** Text is split into Bangla orthographic clusters (Unicode 15.1
   rules, plus the `অ্যা` form HarfBuzz also accepts).
2. **Cells.** Programs decide for themselves how many cells a cluster takes, and
   they disagree. glibc, vim, less and git give vowel signs such as `া ি ে`
   their own cell; macOS's C library and zsh do not. bTerm follows the program
   in front, so columns never drift. On macOS it also translates the cursor
   movements of shells, which count the narrow way. On Windows every program
   reaches bTerm through the console (ConPTY), which counts every character,
   vowel signs and hasanta included, as one column; bTerm lays the text out
   compactly and translates the console's cursor movement and line wrapping.
3. **Glyphs.** Each cluster maps to private-use code points in the font, drawn
   across exactly that many cells. Unicode has no ready-made presentation forms
   for Bangla, so bTerm ships its own.

### The font: Bangla Terminal Mono

A pixel font made for the terminal grid. The letter shapes are traced from the
centre lines of Noto Sans Bengali and redrawn with one fixed pen, so every
letter has the same stroke weight, headline and height, and keeps the same width
wherever it appears.

- About 6,300 clusters, covering 99.99 % of Bangla text in a 30-million-cluster
  corpus of Wikipedia, news and subtitles
- Regular and Bold
- No ordinary Bangla characters inside: it is only useful together with bTerm

## Terminal support

bTerm needs a terminal that can use an installed font as a fallback.

| Terminal | Fallback font |
|---|---|
| Terminal.app (macOS) | automatic |
| GNOME Terminal, Konsole | automatic after `bterm font install` |
| kitty | usually automatic; otherwise `symbol_map U+100000-U+10FFFD Bangla Terminal Mono` |
| iTerm2 | Settings › Profiles › Text › "Use a different font for non-ASCII text" |
| WezTerm | `font = wezterm.font_with_fallback { 'Your Font', 'Bangla Terminal Mono' }` |
| Ghostty | add a second `font-family = Bangla Terminal Mono` line |
| VS Code terminal | `"terminal.integrated.fontFamily": "Your Font, 'Bangla Terminal Mono'"` |
| Windows Terminal (1.21+) | Font face: `Cascadia Mono, Bangla Terminal Mono` |

Tested end to end on macOS (Terminal.app), in Debian Linux, and on Windows
(Windows Terminal 1.25 on Windows Server 2025; the test suite also runs on
Windows Server 2022). The other
settings above come from each terminal's documentation; `bterm doctor` prints
the one for the terminal you are in. Reports for more terminals are welcome.

## Troubleshooting

| Symptom | Fix |
|---|---|
| Boxes or `?` instead of Bangla | Run `bterm font install`, then fully quit and reopen the terminal app. If it persists, set the fallback font from the table above. |
| Letters look like an older version of the font | The terminal cached the old font: quit and reopen it. |
| `bterm doctor` says glyphs are 2 cells wide | Set the terminal's "ambiguous width" option to narrow (single). |
| A program's columns are off | Give it a width model: `bterm --profile program=wide` (or `narrow`, `grapheme`). |
| Pasted text is glyph codes, not Bangla | bTerm was not running when you copied: run `bterm fix-clipboard`. |
| Windows: boxes instead of Bangla | Set Windows Terminal's font face to `Cascadia Mono, Bangla Terminal Mono` (needs Windows Terminal 1.21 or newer: `winget upgrade Microsoft.WindowsTerminal`), then open a new tab. |
| Windows: `bterm` is not found | Open a new terminal: the installer added it to your user `PATH`, which only new terminals see. |
| Windows: vowel signs vanish while typing | That is Windows PowerShell 5's line editor. Install PowerShell 7 (`winget install Microsoft.PowerShell`); bTerm uses it automatically. |

`bterm doctor` checks the font, locale, width model and terminal in one go.

## Limits

- The terminal gives each vowel sign its own cell, so words with vowel signs
  look a little airier than in print.
- The longest stacked conjuncts (`ন্ত্র`, `স্ত্রী`) keep a little space around them.
- `ls -C` on macOS pads columns by the narrow count, so multi-column listings of
  Bangla file names can be slightly uneven.
- A program that runs for less than about 20 ms from a shell may be laid out
  with the shell's width model instead of its own.
- Windows: the classic console window (`conhost`) cannot use a fallback font,
  so use Windows Terminal. Windows PowerShell 5's line editor drops vowel signs
  from Bangla you *type* (output is fine); PowerShell 7 does not, and bTerm
  starts it when it is installed (`winget install Microsoft.PowerShell`).
- Windows: where the console wraps a long line in the middle of a word, the
  rest of the word continues on the next row, as the console itself lays it
  out.

## For developers

### Use the library

[`bterm-core`](crates/bterm-core) has the segmentation, width models, encoder
and decoder, with no native dependencies. A TUI program can use it to print
Bangla that lines up in any terminal with the font installed:

```rust
use bterm_core::{encode, decode, WidthModel};

let shown = encode("বাংলা", &WidthModel::Wide);
assert_eq!(shown.chars().count(), 5);      // five cells in, five glyphs out
assert_eq!(decode(&shown), "বাংলা");
```

### Repository layout

```text
crates/bterm-core   clusters, widths, cluster map, encode/decode     Rust
crates/bterm        the wrapper: terminal emulator, renderer         Rust
crates/bterm/src/sys   pty + poll (Unix), ConPTY + threads (Windows)
pixelfont/          the pixel font generator                         Python
fontgen/            Bangla data, corpus counts, code point table     Python
tests/e2e/          end-to-end checks against real programs          Python
crates/bterm/tests/ Windows end-to-end checks inside a real ConPTY    Rust
tests/windows/      Windows Terminal screenshots (CI)                PowerShell
scripts/            release build, README screenshots
```

### Build and test

```sh
cargo test --workspace                                # unit tests
cd tests/e2e && uv run --with pyte python run.py      # bash, zsh, vim, less, git ...
scripts/release.sh                                    # test, build and package
scripts/release.sh --fonts --linux                    # also rebuild fonts and Linux packages
```

The end-to-end suite drives bTerm inside a scripted terminal and compares it
with running the same programs directly. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

- **Code:** MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT),
  [LICENSE-APACHE](LICENSE-APACHE)).
- **Font:** SIL Open Font License 1.1 ([fonts/OFL.txt](fonts/OFL.txt)). The
  glyphs are traced from Noto Sans Bengali by the Noto Project Authors.
