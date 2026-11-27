# Changelog

## 0.2.0 — 2026-11-28

- **Windows, natively.** bTerm runs programs on a Windows pseudo console
  (ConPTY) and draws on Windows Terminal (1.21 or newer, with
  `Cascadia Mono, Bangla Terminal Mono` as the font face). Measured on
  Windows: the console counts every Bangla character, signs included, as one
  column; bTerm translates its cursor movement and line wrapping.
  Install with `irm https://raw.githubusercontent.com/Amonc/bterm/main/install.ps1 | iex`
  or `npm install -g bterm-cli`. Font install, clipboard fixing, copy mode and
  `bterm autostart` (PowerShell profile) all work on Windows.
- Tested on Windows Server 2022 and 2025 in CI, end to end inside a real
  ConPTY, plus Windows Terminal screenshots.
- Internals: a platform layer (`sys/`) under the event loop; cursor-position
  reports and column counting now count every character of a cluster the
  program's way. `BTERM_TRACE=<file>` records what the program sends, for
  bug reports.

## 0.1.3 — 2026-11-28

- Fixed: resizing the window with Bangla text at the zsh prompt left copies
  of the prompt and the text behind. macOS shells count Bangla narrower than
  bTerm draws it, so a line could wrap without the shell knowing, and the
  shell then redrew a row too low. bTerm now keeps track of those extra rows
  and moves the cursor the way the shell expects.

## 0.1.2 — 2026-11-28

- `bterm autostart on` starts bTerm in every new terminal (`off` undoes it,
  `status` reports it). Works for zsh, bash and fish. The install script
  offers to turn it on.
- Fixed: with the font not installed, the screen stayed frozen for four
  seconds behind the "font not installed" notice. Notices no longer pause
  drawing or hide the cursor.

## 0.1.1 — 2026-11-28

- One-line installer: `curl -fsSL https://raw.githubusercontent.com/Amonc/bterm/main/install.sh | sh`
- Homebrew: `brew install amonc/tap/bterm`
- Download for Intel Macs
- npm: `npm install -g bterm-cli`

## 0.1.0 — 2026-11-28

First release.

- **bterm**: a terminal wrapper that shows correct Bangla in any terminal:
  conjuncts, vowel signs, aligned columns, in `ls`, `git`, `vim`, `less` and
  everything else, with no changes to the terminal or the programs.
- **Bangla Terminal Mono**: a pixel font of about 6,300 pre-shaped clusters in
  Regular and Bold, with one stroke weight, fixed letter widths and even
  spacing.
- Native scrollback, resize with re-wrapping, colours and styles preserved.
- Copy and paste as real Unicode: clipboard fixing for mouse copy, a copy mode
  (`Ctrl-]` `[`), `bterm decode` and `bterm fix-clipboard`.
- Per-program width models (vim, less, git, man) and cursor translation for
  shells on macOS.
- `bterm demo`, `bterm doctor`, `bterm font install`.
- **bterm-core**: the segmentation, width models, encoder and decoder as a
  dependency-light Rust library.
- Tested on macOS and Linux.
