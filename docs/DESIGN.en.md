# Design notes (v0.3)

[中文](DESIGN.md) · English

This document covers how Antheia-MD looks and feels: design tokens, motion, and the style shared across the interface.

## Principles

**Beautiful like a flower.** Good looks come from proportion, space and the right color, not from decoration. Before adding something, ask whether it can be left out.

**Light.** The interface stays quiet and the text is the only star. Toolbar, sidebar and hints stay in the background and step forward only when needed. Motion is short and soft, stops when it is done, and never runs idle.

**Easy on the hands.** Respect habits people already have: common shortcuts keep their common meaning, and menus are where you expect them. Every action has at least two ways in; an icon button is a shortcut, never the only path.

**Steady.** No interaction should make the caret jump, the text shake or the selection disappear.

## Design tokens

Tokens are defined in `antheia-theme`. Interface code refers to them and never writes literal values.

**Colors.** Every theme provides the same set of named colors: page and panels (`bg`, `surface`, `surface_alt`), three levels of text (`text`, `text_muted`, `text_faint`), the accent (`accent`, plus its text and soft variants), states (`success`, `warning`, `danger`, `info`), and the colors the document needs for headings, quotes, code, links, tables, callouts and so on. When the interface needs a new color, add a named token to the theme first, then use it.

**Spacing.** Five steps: 4, 8, 14, 22, 36. All padding and margins come from these.

**Corner radius.** 5 for small controls, 7 for regular controls and menus, 10 for dialogs and large cards.

**Sizes.** Regular controls are 30 high, small controls and list rows 26; interface text is 13, secondary text 12.

**Fonts.** The program ships no fonts. The interface, body text and code each have a list of fonts commonly installed on each platform; the one the user picks in settings goes first, and missing characters fall through to the next. The script wordmark on the welcome page and in "About" is a prepared image, so it does not depend on any font.

**Icons.** Lucide line icons, single color, following the text color. Every icon comes from the icon table in `shell/look.rs`.

## Themes

There are a light and a dark theme for now. Both use the same tokens with different values. More official themes will come later, and after that, custom themes.

Within a theme, body text must reach WCAG AA contrast against its background. The theme tests check this.

## Motion

Durations and curves are defined only in `antheia_theme::motion`:

| Token | Duration | Used for |
|---|---|---|
| `MICRO` | 90 ms | hover backgrounds, presses, short exits |
| `FAST` | 140 ms | overlays, menus and toasts entering; settings page changes; switch knobs; folders expanding; tabs switching, coming and going |
| `BASE` | 200 ms | sidebar opening and closing, outline and callout folding |
| `SLOW` | 260 ms | view switches, smooth scrolling |

The main curve is `ease_out_cubic`: quick to start, soft to stop. Overlays rise 4 pixels as they come in.

A few rules:

- **Most changes deserve motion.** Appearing, disappearing, expanding, collapsing, switching: whenever a position or state changes, give the eye a short transition.
- **Exits are faster than entrances.** An exit takes 2/3 of its entrance (`motion::exit`). Something closed is gone at once as far as logic goes; keyboard and focus never wait for the animation. What you see is only a quickly fading trace.
- **Lists arrive in order.** When a folder opens its chevron turns 90°, its children unfold under a clip and fade in 16 ms apart, never more than 120 ms in total; on collapse they fade out together.
- **Continue from where it is.** When an animation changes target halfway, it turns from its current position instead of jumping back to the start.
- **Move pixels, not layout.** Motion changes opacity and offset, never the geometry of the document, so it never reflows the text.
- **Stop when done.** After an animation ends, no more frames are requested.
- **The caret's position is never animated.** It is always drawn where it really is; after resting a moment it starts to breathe slowly, and any input makes it solid again.

### Reduce motion

With "Reduce motion" turned on in settings, every duration becomes zero: overlays appear at once, scrolling lands immediately, and the caret stops breathing. Responses must not get slower because of it; nobody should ever wait for an animation they can't see.

## Interface style

**List rows.** Lists in the sidebar, menus, command palette and settings follow one rule: a row paints only one background. The current item uses a soft accent background, the keyboard selection one shade deeper than hover, and hover appears only on idle rows. All three share the same radius and inset and differ only in color.

**Overlays.** Menus, the command palette, settings and dialogs are modal: the interface behind them ignores clicks, and `Esc` closes them.

**Context menus.** Each item is "icon, name, shortcut". Width follows the content and is not trimmed too far. Dangerous actions (delete) use the `danger` color and go in the last group.

**Toasts.** A small card at the bottom center with one line of text. It fades in while rising slightly, stays a little over two seconds, then fades out while sinking.

**Tooltips.** Only "action · shortcut", no long explanations. They fade in after the pointer rests on the same control for about 0.6 s, and moving restarts the wait. A click hides them until the pointer leaves and comes back. Within half a second after one closes, moving to a neighboring control shows its tooltip at once. They never appear while a menu or popup is open, while dragging, or within a second of typing.

**Shortcuts.** A key combination is drawn as a row of keycaps, one per key: rounded, a 1px border and a 2px lip slightly darker than the face, with a gap between keys and no "+". While recording, the row gets the accent tint and the keycaps become a pulsing "Press a shortcut…"; a conflict is named inline in `warning` color. Hovering a changed row shows a small "Restore default" button at its end.

**Code copy.** Hovering a laid-out code block (mermaid diagrams included) fades in a small copy button at its top-right, with the tip "复制代码"; it covers the language label and never shifts layout. It copies the code itself, without fences or the language line; a diagram copies its source. After a click the icon turns into a check for about 1.2 s, then fades back. No button while the caret is inside the block and its source shows.

**Empty states.** One short phrase, such as "No recent files".

**Tables.** Grid lines are exactly one device pixel, the outer frame has rounded corners, and the header row has a soft background and semi-bold text. Tables always show as tables while editing, never as pipes and separator rows.
