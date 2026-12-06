# AGENTS.md

Antheia-MD is a lightweight Markdown editor written in Rust. The block under the caret shows its Markdown source; everything else is shown typeset. The UI is drawn on the CPU by cpui.

## Map

| Path | What it owns | Notes |
|---|---|---|
| `crates/antheia-text` | Rope buffer, edit transactions, undo grouping, selections | All positions are UTF-8 byte offsets |
| `crates/antheia-md` | Markdown parsing, source ranges, incremental reparse, which markers show | Never rewrites user source |
| `crates/antheia-typeset` | Lays blocks out into drawable items and caret geometry | Glyphs measured through `Measure`; advances stay f32 |
| `crates/antheia-engine` | Document state, caret stops, every editing command, undo | Behavior spec: `docs/editing.md`; tests in `src/tests/` |
| `crates/antheia-view` | Draws engine output with cpui; routes keys, mouse and IME back | Key map: `src/keys.rs` |
| `crates/antheia-app` | Window, tabs, sidebar, settings, command palette, export, session recovery | Every action has at least two entry points; overlays are modal |
| `crates/antheia-theme` | Design tokens: colors, sizes, motion | Spec: `docs/DESIGN.md` |
| `crates/antheia-io` | Encoding, line endings, atomic writes, file watching | The only place besides app/media that touches disk |
| `crates/antheia-media` | Image loading and decoding | Runs off the UI thread |
| `crates/antheia-export` | HTML and PDF export | Verify PDFs with an external reader |
| `vendor/` | cpui and three Winc crates | See `vendor/UPSTREAM.md`; Winc is now GPL-3.0 upstream, copy nothing new from it |
| `docs/` | Human-facing specs, each in Chinese (`*.md`) and English (`*.en.md`) | Tests win over docs when they disagree; keep both languages in sync |
| `tests/fixtures/` | Sample Markdown documents | Used by smoke scripts and manual checks |

A directory may carry its own AGENTS.md with local detail; the nearest one wins.

## How to work

- Write plain, concise, coherent prose and code. No filler comments.
- No defensive programming. Don't imagine risks; rely on existing contracts and fix root causes.
- Source text is the single source of truth. Rendering, layout and caret positions are derived from it.
- Byte offsets everywhere; convert to UTF-16 only at the IME boundary. Memory holds LF only.
- Dependencies point downward: text, md, theme, io, media → typeset → engine → view → app. Lower crates never use cpui or touch the disk.
- Colors come from theme tokens; motion comes from `antheia_theme::motion`.
- Keep a source file under ~500 lines. Exceed it only when splitting would scatter one idea, and start the file with `//! 超过 500 行：<reason>`.
- Before removing a mechanism, check that no feature goes with it.
- Saving always goes through atomic write and the external-change check.

## Testing

- Test only what you changed: run the tests for the crate and feature you touched.
- Run the full suite only when wrapping up a finished piece of work:

```bash
cargo test -p antheia-text -p antheia-md -p antheia-typeset -p antheia-engine -p antheia-io -p antheia-theme
bash scripts/check-boundaries.sh
bash scripts/check-spec.sh
bash scripts/check-windows.sh
```

## Commits and changelog

- Commit messages and code comments are in Chinese by default; English is fine too.
- Commit message: `scope: summary`. Scope is a crate short name (text, md, typeset, engine, view, app, theme, io, media, export), or docs, scripts, ci, vendor.
- Every significant change or PR adds a line under "Unreleased" in `CHANGELOG.md`.
