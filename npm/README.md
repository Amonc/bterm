# bTerm

Readable Bangla text in any terminal. bTerm wraps your shell, shapes Bangla itself and draws it with its own font, one glyph per cell, so vim, less, git and your prompt all line up.

```sh
npm install -g bterm-cli
bterm font install
```

Restart your terminal app, then:

```sh
bterm demo    # check that the font is in use
bterm         # start your shell with Bangla rendering
```

To have bTerm in every new terminal without typing it: `bterm autostart on` (undo with `bterm autostart off`).

This package downloads the bTerm program for your machine (macOS, Linux or Windows; arm64 or x64) from the matching [GitHub release](https://github.com/Amonc/bterm/releases) and checks its checksum.

Full documentation, screenshots and other ways to install: **https://github.com/Amonc/bterm**

Licence: MIT or Apache-2.0. The font is under the SIL Open Font License 1.1.
