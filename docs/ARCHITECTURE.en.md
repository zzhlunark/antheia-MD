# Architecture

[中文](ARCHITECTURE.md) · English

This document explains how the Antheia-MD code is layered, how data flows through it, and a few ideas worth knowing before you read the code.

## One pipeline

A document goes from keystroke to screen along a single path:

```text
keys, mouse, input method
      ↓
  antheia-view     turns input into editing commands
      ↓
  antheia-engine   runs the commands and edits the source
      ↓
  antheia-text     the source in a rope, the only truth
      ↓
  antheia-md       parses it incrementally into blocks and inline text
      ↓
  antheia-typeset  lays out each block as items to draw
      ↓
  antheia-view     draws them; caret, selection and clicks all query the same layout
```

Everything on screen is computed from the source. The layout can be thrown away and rebuilt; the source cannot. So whenever the screen and the saved file disagree, the cause is in one of these steps and nowhere else.

## What each layer does

**antheia-text** is the text core. It holds the document as a rope, along with undo history and the selection. Every change is wrapped in a transaction that reports the range it touched, so later layers only redo the affected part. Positions in the document are written one way only: UTF-8 byte offsets.

**antheia-md** understands Markdown. It parses CommonMark and GFM with pulldown-cmark, adds the common extensions (math, Mermaid, callouts, pandoc tables and so on), and produces blocks that keep their source ranges. It also offers the pure functions editing needs: which marks to reveal near the caret, how Enter and Backspace continue or close lists and quotes, and how inline formatting toggles.

**antheia-typeset** does layout. It turns blocks into items to draw: text, backgrounds, borders, images, formulas, diagrams. It asks the caller for glyph widths through the `Measure` trait, so it knows nothing about windows or font libraries and runs in tests with a fake measure.

**antheia-engine** is the whole state of one document. It ties the three layers above together: it takes an editing command, changes the source, reparses locally, reuses layout block by block, and answers questions like "where should the caret stop" or "which character did this click hit". All editing behavior lives here; the rules are in the [editing spec](editing.en.md).

**antheia-view** draws the engine and feeds keyboard, mouse and input-method events back to it. Measuring and drawing use the same glyph widths, so the caret lines up exactly with the text.

**antheia-app** is the application: window, tabs, sidebar, toolbar, settings, command palette, find and replace, version history, export and session recovery. Every command is defined once in `shell/commands.rs`, and shortcuts, menus, the toolbar and the palette all read from it; shortcuts the user changed in settings are layered on top of the defaults by `shell/keymap.rs`. The program ships no fonts: the interface, body text and code all use fonts installed on the computer.

A few more crates each do one job: **antheia-theme** holds the design tokens (colors, sizes, motion), **antheia-io** handles encodings, line endings, atomic writes and file watching, **antheia-media** reads and decodes images, and **antheia-export** uses the same parsing and layout to produce HTML and PDF.

Dependencies only point downward. text, md, theme, io and media depend on no other antheia crate; typeset depends only on md; engine depends on text, md and typeset. The UI library cpui appears only in view and app, and file access only in io, media and app. `scripts/check-boundaries.sh` checks these rules.

## A few ideas

**The current block.** The block holding the caret is shown as source, with its Markdown marks visible; every other block is shown laid out. When the caret leaves, the block closes again. The engine lays out the current block on its own and reuses the layout of the others by content.

**Stops.** Some places in the source are not meant for the caret: list numbers and task boxes, the `>` of a quote, the indent before a continuation line. They show up as numbers, bars and blank space, not as places to type. The engine works out where the caret may stop in each block, and after every move, click or delete the caret lands on one of those stops.

**Block walls.** Code blocks, math blocks, HTML blocks, tables and horizontal rules have a fixed frame. Deleting from inside stops at the wall. Deleting from outside first moves the caret to the edge and outlines the whole block; only the second press removes it. Afterwards the paragraphs on either side stay separate.

**The placeholder paragraph.** Markdown cannot express "an empty paragraph between two lists". When you press Enter on an empty item in the middle of a list, the editor puts an empty paragraph at the break that exists only on screen, and the caret waits there. It is written to the source when you type the first character; if you leave without typing, it disappears, the list joins back together, and nothing extra ends up in the file.

## Conventions

- Positions are always UTF-8 byte offsets, converted to UTF-16 only at the input-method boundary.
- In memory there are only LF line endings. The original encoding and line endings are recorded when a file is read and restored when it is written.
- Saving always uses an atomic write, after checking whether the file was changed elsewhere.
- Text committed by an input method with Enter is kept exactly as typed, with no automatic formatting.
- Colors come only from theme tokens and motion only from `antheia_theme::motion`; see the [design notes](DESIGN.en.md).

## Where the tests are

Each lower crate keeps its tests in its own `src/tests/`, one file per topic. Engine tests describe documents with a small notation: `‸` marks the caret and `«»` a selection, so each test reads like the before and after of a rule. The engine also has randomized key tests that press keys with a fixed seed and check that source and display always agree; to reproduce a failure, pass it the same seed.
