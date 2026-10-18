# 0007 – Inline formulas: LaTeX source in a `math` span, rendered by RaTeX in the core

- Status: decided
- Date: 2026-10-18

## Context

The owner wants mathematical formulas in notes; inline formulas are enough. Every client (Android,
desktop, later Apple and web) must store them the same way and should render them alike.

## Decision

- **Format:** a new span type `math` whose covered text is the formula's LaTeX source (KaTeX
  syntax, without `$`); see `spec/FORMAT.md`. Additive, no version bump: older clients drop the
  unknown span and show the source as text; search, title and tags see the source. Touching
  `math` spans are not merged (each is one formula). Markdown export: `$source$`.
- **Rendering:** in the core, crate `core/opennotes-math`, using
  [RaTeX](https://github.com/erweixin/RaTeX) (pure Rust, KaTeX compatible, embedded KaTeX fonts
  under the OFL). It returns a transparent PNG plus width, height and baseline; clients place the
  image on the text baseline and cache it. Android calls it through `opennotes-ffi`
  (`renderFormula`, `formulaError`); the desktop uses the crate directly.
- **Editing:** a formula behaves like one character in the text; clicking/tapping it opens a
  dialog with the source and a live preview. Clients never type into a formula's source inline.

## Consequences

- One renderer for all clients: formulas look identical, no WebView/JavaScript/C++.
- Adds about 1.5 MB (code + 0.6 MB fonts) per native library; the Wasm build does not include it
  yet (the web client can use the same crate or KaTeX later).
- RaTeX is young (0.1.x); its syntax errors are shown to the user, and invalid sources fall back
  to showing the source text. Pinning and updating it is a normal dependency bump.
