# Contributing

[中文](CONTRIBUTING.md) · English

This guide is for anyone who wants to help with Antheia-MD: how to build it, how to test it, and what to keep in mind when you send a change.

Bug reports, typo fixes and new features are all welcome.

## Reporting a problem

Open an [issue](https://github.com/zzhlunark/antheia-MD/issues) and describe what you saw and what you expected. For editing problems, a short piece of Markdown with the caret position and the keys you pressed usually lets us reproduce it quickly.

## Building

You need Rust 1.85 or newer (Rust 2024). On Windows, use the MSVC toolchain:

```powershell
git clone https://github.com/zzhlunark/antheia-MD.git
cd antheia-MD
cargo build -p antheia-app --release
```

The program ends up in `target/release/antheia-md.exe`. Release builds use full link-time optimization, so the first one takes a while.

Apart from antheia-app and antheia-view, no crate depends on a window, so they build and test on any platform. On Linux or macOS, `bash scripts/check-windows.sh` checks that the Windows target still compiles.

## Before you start

Read the [architecture notes](docs/ARCHITECTURE.en.md) first to see which layer your change belongs to. For editing behavior, follow the [editing spec](docs/editing.en.md); for the interface and motion, follow the [design notes](docs/DESIGN.en.md).

A few rules we keep:

- **Layers depend downward.** Lower crates do not touch the UI library and do not read or write files. `scripts/check-boundaries.sh` checks this.
- **Colors come from design tokens.** Don't hard-code color values; take them from the theme. Motion works the same way, through `antheia_theme::motion`.
- **Keep files short.** A source file usually stays under 500 lines, split by responsibility. If splitting would scatter one idea across many files, it may go longer; say why on its first line: `//! Over 500 lines: reason`.
- **Only the user edits the source.** The editor may help complete or continue what you type, but it must never quietly rewrite parts the user didn't touch, or leave stray blank lines in the file.

## Testing

Run the tests for what you changed:

```bash
cargo test -p antheia-engine          # use the crate you changed
```

When a piece of work is finished and ready to commit, run the full check once:

```bash
cargo test -p antheia-text -p antheia-md -p antheia-typeset -p antheia-engine -p antheia-io -p antheia-theme
bash scripts/check-boundaries.sh
bash scripts/check-spec.sh
bash scripts/check-windows.sh
```

When fixing an editing bug, first write a test that reproduces it in `crates/antheia-engine/src/tests/`. Tests mark the caret with `‸` and a selection with `«»`, for example:

```rust
#[test]
fn enter_continues_list() {
    let mut e = at("- apples‸");
    e.enter(false);
    assert_eq!(shown(&e), "- apples\n- ‸");
}
```

Tests are the final word on behavior. When the spec and a test disagree, the test wins and the document gets fixed.

## Commits

Write commit messages as `scope: summary`. The scope is a crate's short name (text, md, typeset, engine, view, app, theme, io, media, export), or docs, scripts, ci or vendor. For example:

```text
engine: leave the list when pressing Enter on an empty item
```

Commit messages and code comments are usually in Chinese; English is fine too.

For larger changes and every pull request, add a line under "未发布" (Unreleased) in [CHANGELOG.md](CHANGELOG.md), describing what users will notice.

## License

Code you contribute is released under the [Apache License 2.0](LICENSE).
