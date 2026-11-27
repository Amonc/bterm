# bterm-core

Bangla for any terminal: orthographic cluster segmentation, the cell-width
models programs actually use, and the mapping to the pre-shaped glyphs of the
*Bangla Terminal Mono* font. Used by the `bterm` terminal wrapper; usable on its
own by TUI programs.

```rust
use bterm_core::{encode, decode, WidthModel};

let shown = encode("বাংলা", &WidthModel::Wide);
assert_eq!(shown.chars().count(), 5); // five cells in, five glyphs out
assert_eq!(decode(&shown), "বাংলা");
```

The output only looks right with the font installed (`bterm font install`).
No native dependencies, no shaping at run time.

Licensed under MIT or Apache-2.0, at your option.
