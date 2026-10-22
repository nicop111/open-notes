# opennotes-math

Renders the inline formulas of Open Notes documents (`math` spans, LaTeX in KaTeX syntax, decision
[0007](../../spec/decisions/0007-inline-formulas-latex-ratex.md)) to transparent PNG images with
their baseline, using [RaTeX](https://github.com/erweixin/RaTeX) and embedded KaTeX fonts. It's a
separate crate so `opennotes-core` and the Wasm build stay small.

Used by the desktop editor directly and by Android through `opennotes-ffi` (`renderFormula`).

```bash
cargo test -p opennotes-math
```
