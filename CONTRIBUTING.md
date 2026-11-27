# Contributing to bTerm

Thanks for helping. Bug reports, terminal compatibility reports and fixes are
all welcome.

## Reporting a problem

Please include:

- the output of `bterm doctor`
- your terminal app and its version
- the exact text that draws wrongly (as text, not only a screenshot)
- what you expected to see

If a cluster is drawn badly, say which one. If a program's columns are off, say
which program: it probably counts Bangla cells differently and needs a width
profile.

## Working on the code

```sh
cargo test --workspace                              # unit tests
cargo build --release
cd tests/e2e && uv run --with pyte python run.py    # end-to-end, needs zsh, vim, less, git
```

- `crates/bterm-core` must stay free of native dependencies.
- Terminal behaviour changes need an end-to-end test in `tests/e2e/run.py`.
- The emulator has a randomized test (`random_sessions_never_panic_and_stay_in_sync`);
  if it fails, the message includes the seed and the sequence that broke it.

## Working on the font

The font is generated; do not edit the `.ttf` files.

```sh
cd fontgen
uv run python -I ../pixelfont/zoom.py /tmp/preview.png 3 "আমার সোনার বাংলা"   # preview some text
uv run python -I ../pixelfont/build.py                                        # rebuild both weights
```

`scripts/release.sh --fonts` rebuilds the fonts, embeds them in bTerm,
refreshes the cross-check vectors and runs every test.

Code points are assigned in `fontgen/data/codepoints.tsv`. That file is
append-only: never edit or reorder existing lines, because installed fonts
depend on them.

## Licence

By contributing you agree that your code is licensed under MIT or Apache-2.0,
and font changes under the SIL Open Font License 1.1.
