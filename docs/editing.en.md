# Editing behavior

[中文](editing.md) · English

This document covers the result of every key press in the editing view: where the caret stops, and what the source looks like after typing, Enter, deleting or a shortcut.

## How to read it

Examples are short pieces of source. `‸` is the caret and the text between `«` and `»` is selected. The key pressed is written next to the arrow, and the source after the key is below it:

```text
- apples‸
  ↓ Enter
- apples
- ‸
```

Every rule has a level:

- **Must**: a promise the editor makes. Changing it changes the product, so discuss it first, then change the tests, then the code.
- **Should**: a convenience that makes editing smoother. It may change later, but the tests still change first.

Below each rule are the tests that verify it. Tests are the final word: when this document and a test disagree, the test wins. `scripts/check-spec.sh` checks that every test named here exists.

In the source view the editor is a plain text editor: no hidden marks and no block walls. Of the rules below, only the sections on input methods and undo still apply there.

## 1. The caret

### Marks show only next to the caret 〔Must〕

The marks of a formatted run show up only when the caret touches it, and hide again when the caret leaves. Showing and hiding marks never changes the line height, so nothing below jumps.

```text
before bold after      caret elsewhere: you see "bold" laid out
before **bo‸ld** after  caret inside: ** shows up
```

Tests: `markers_reveal_only_when_caret_touches`, `heading_reveal_keeps_height_stable`

### The caret stays out of frames 〔Must〕

List numbers and task boxes, the `>` of a quote and the indent before a continuation line show up as numbers, bars and blank space, and the caret never stops inside them. However the caret got there (arrow keys, mouse or undo), it ends up on the nearest place it may stop.

```text
> quote
> ‸second line      the caret stops after >, never before it
```

Tests: `caret_never_enters_list_markers`

### The blank line after a list is a stop 〔Must〕

The blank line after a list is a place to start writing; blank lines inside a loose list are not.

Tests: `blank_lines_after_a_list_are_stops`

### A block stays laid out while the caret is on the blank line after it 〔Must〕

With the caret on the blank line after a code block or a horizontal rule, the block does not turn back into source; the caret sits on that line below it.

Tests: `blank_after_trailing_block_keeps_it_rendered`

### Arrow keys cross a group of marks in one step 〔Must〕

Marks such as `**`, `*` and `~~` are crossed with a single arrow press, not one character at a time. A click between two asterisks moves the caret to the nearer side.

```text
before ‸**bold** after
  ↓ →
before **‸bold** after
```

Tests: `arrows_cross_markers_in_one_step`

### Up and down remember the column 〔Must〕

Pressing up or down repeatedly keeps the caret at the same horizontal position: it hugs the end of short lines and returns to its column on long ones.

Tests: `vertical_move_keeps_goal_column`, `down_leaves_heading_and_table`, `up_leaves_table`

### Home goes to where the content starts 〔Must〕

In lists, quotes and headings, Home puts the caret at the start of the text, not in front of the marks. Pressing it again keeps it there. End goes to the end of the line.

```text
1. a
2. b
3. c‸
  ↓ Home
1. a
2. b
3. ‸c
```

Tests: `home_goes_to_content_start`

### Moving by word 〔Must〕

Ctrl with the left and right arrows moves by word; a run of spaces counts as one stop.

Tests: `word_moves_skip_runs`

## 2. Inline formatting

### Ctrl+B applies to the whole word 〔Must〕

With no selection, Ctrl+B bolds the whole word around the caret, and pressing it again on bold text removes the bold. A run of Chinese characters counts as one word; punctuation does not. With the caret between words, it inserts only an empty pair of marks and leaves the neighboring words alone.

```text
这是中‸文，好
  ↓ Ctrl+B
**这是中‸文**，好
```

Tests: `ctrl_b_expands_to_word`, `bold_toggles_on_selection`

### Bold writes only `**` 〔Must〕

Formatting shortcuts write Markdown marks only, never HTML such as `<strong>`. This holds right next to Chinese punctuation too.

```text
他说：«你好»。
  ↓ Ctrl+B
他说：**你好**。
```

Tests: `bold_next_to_cjk_punctuation_stays_markdown`, `bold_next_to_punctuation_still_bold`

### Spaces at the edge of formatting go outside 〔Must〕

A space typed at the end of formatted text lands outside the marks, and so does one typed at its start. A space typed in the middle stays inside.

```text
**bold‸**
  ↓ Space
**bold** ‸
```

Tests: `bold_trailing_space_outside`, `bold_leading_space_outside`, `space_inside_bold_stays_bold`

### A second asterisk makes a pair 〔Should〕

Typing one `*` gives the pair `*‸*`; typing another gives `**‸**`. After typing inside a pair, typing the closing mark steps over the one already there instead of adding another.

```text
x ‸
  ↓ type * * a b * *
x **ab**‸
```

Tests: `second_star_makes_bold`, `auto_pair_skips_existing_closer`

### Brackets and quotes come in pairs 〔Should〕

Brackets, quotes and backticks are typed in pairs; with a selection they wrap it; an apostrophe inside an English word does not pair. Backspace between an empty pair deletes both. This can be turned off in settings.

Tests: `brackets_pair_skip_and_delete`, `wraps_selection_and_keeps_apostrophe`

### Rules and fences don't pair 〔Must〕

Typing `***` or ```` ``` ```` at the start of a line gives exactly those characters; they are never paired into something else.

Tests: `auto_pair_leaves_rules_and_fences_alone`

### Smart punctuation 〔Should〕

`--` becomes a dash and `...` an ellipsis. This can be turned off in settings.

Tests: `smart_dash_and_ellipsis`

## 3. Blocks

### Enter continues, an empty item leaves 〔Must〕

Enter at the end of a list item starts a new item; ordered lists count up, and task lists get an empty box. Enter on an empty item leaves the list.

```text
1. a‸
  ↓ Enter
1. a
2. ‸
```

Tests: `enter_continues_list_and_exits_on_empty_item`, `ordered_list_numbers_increment`, `list_enter_continues_then_exits`

### Enter in a quote is one press 〔Must〕

Enter at the end of a quote starts a new line inside the quote; Enter again on the empty line leaves it.

```text
> hello world‸
  ↓ Enter
> hello world
>
> ‸
```

Tests: `quote_enter_is_one_press`, `quote_enter_continues_then_exits`, `quote_new_line_has_a_caret_spot`

### Backspace right after Enter undoes it in one press 〔Must〕

An Enter just pressed is taken back with a single Backspace, in headings, paragraphs, lists and quotes alike.

```text
# hello‸ world
  ↓ Enter, then Backspace
# hello‸ world
```

Tests: `one_key_joins_back`, `backspace_on_continued_quote_line_joins_back`

### Splitting a list in the middle 〔Must〕

Enter on an empty item in the middle of a list (or Enter twice at the end of an item) breaks the list there, and the caret waits in an empty paragraph at the break. That paragraph exists only on screen: typing the first character writes it to the source, the two halves become two lists, and the numbers of the lower half stay as they were. Leaving without typing makes it disappear and the list joins back together.

```text
1. one
2. two‸
3. three
  ↓ Enter, Enter, type "x"
1. one
2. two

x‸

3. three
```

Tests: `enter_twice_in_middle_of_list_splits_it`, `leaving_phantom_without_typing_leaves_text_clean`, `emptying_the_paragraph_between_lists_goes_back_to_phantom`

### Enter after a horizontal rule starts a paragraph at once 〔Must〕

Enter at the end of a horizontal rule puts the caret straight into a new paragraph below it.

Tests: `enter_after_rule_starts_a_paragraph_at_once`

### Typing on a horizontal rule 〔Must〕

Typing at the end of a horizontal rule works as usual, and the rule turns back into plain text.

```text
---‸
  ↓ type x
---x‸
```

Tests: `typing_on_rule_shows_its_source`

### Full-width shorthand 〔Should〕

Typing a full-width `》` at the start of a line followed by a space works like `> ` and starts a quote.

Tests: `fullwidth_quote_shorthand`

### Tab indents 〔Must〕

Tab in a list item indents it one level together with its children; Shift+Tab does the reverse.

Tests: `tab_indents_list_item`, `indent_moves_children_too`

### Tables always look like tables 〔Must〕

Tables stay laid out while you edit them: no pipes and no separator row, only the formatting marks in the cell holding the caret.

Tests: `inserted_table_shows_rendered`, `filled_table_with_caret_shows_rendered`, `caret_cell_reveals_marks`

### Moving in a table 〔Must〕

Left and right arrows skip the pipes and the separator row when moving between cells; Home and End stay inside the current cell; Tab goes to the next cell and adds a row from the last one; down from the last row starts a new paragraph below the table.

Tests: `right_arrow_jumps_to_next_cell`, `right_arrow_skips_delimiter_row_and_hidden_marks`, `home_end_stay_in_cell`, `tab_walks_table_cells_and_adds_row`, `down_at_end_of_table_adds_paragraph`, `caret_enters_table_in_a_cell`

### Special characters in cells 〔Must〕

Typing `|` in a cell writes `\|` to the source, so the table stays intact; Shift+Enter breaks the line inside the cell and writes `<br>`.

Tests: `typed_pipe_in_cell_is_escaped`, `shift_enter_in_cell_inserts_br`

### Pasting table data 〔Should〕

Tab-separated text (such as cells copied from a spreadsheet) pasted into a cell fills the cells one by one, adding rows when needed.

Tests: `tsv_paste_fills_cells_and_adds_rows`

## 4. Deleting

### Emptying formatted text removes its marks 〔Must〕

Backspace steps over marks to delete the character before them; once the formatted text is empty, both marks go too, leaving no empty `****`.

```text
before **b**‸ after
  ↓ Backspace
before ‸ after
```

Tests: `backspace_skips_markers_and_drops_empty_pairs`, `backspace_after_marker_removes_it`

### You can't delete through a block wall 〔Must〕

Code blocks, math blocks, HTML blocks, tables and horizontal rules have a fixed frame. Backspace or Delete inside a block stops at its wall: it neither breaks the frame nor pulls outside text in.

~~~text
```
‸code
```
  ↓ Backspace
(unchanged)
~~~

Tests: `code_block_backspace_cannot_cross_fence`, `table_backspace_cannot_cross_boundary`, `backspace_at_cell_start_keeps_pipes`, `indented_code_is_a_wall`

### Deleting a block from outside takes two presses 〔Must〕

Backspace or Delete toward a block from outside first moves the caret to its edge and outlines the whole block in red; the second press deletes the block. Afterwards the paragraphs on either side stay separate. Any other key after the first press cancels the delete.

```text
above

---

‸below
  ↓ Backspace
above

---‸

below
  ↓ Backspace
above

‸below
```

Tests: `table_backspace_two_step`, `table_delete_two_step`, `code_block_two_step_from_outside`, `horizontal_rule_two_step_delete`, `armed_block_disarms_on_other_keys`

### An empty block goes in one press 〔Must〕

When a block has no content, one Backspace deletes the whole block.

Tests: `empty_table_delete_once`, `empty_code_block_delete_once`

### A paragraph never merges into a table 〔Must〕

Backspace at the start of a paragraph below a table does not turn the paragraph into a table row.

Tests: `paragraph_never_merges_into_table`

### Deleting a selection in a table 〔Must〕

Any selection in a table can be deleted safely and undone back to the original. When whole rows are selected, the red outline marks exactly the rows Delete removes, header included; selecting the whole table deletes the table.

Tests: `deleting_any_selection_in_a_table_is_safe`, `deleting_selected_rows_removes_their_source`, `whole_table_selection_deletes_the_table`

## 5. Selecting

### Double-click selects a word 〔Must〕

Double-clicking selects one word.

Tests: `double_click_selects_word`

### Selections across blocks stay laid out 〔Must〕

A selection inside one block shows that block as source as usual; a selection across several blocks keeps everything laid out, so it is easy to see what is selected.

Tests: `selection_inside_one_block_keeps_source_view`, `selection_across_blocks_keeps_rendered_view`

## 6. Undo

### Typing undoes by word 〔Must〕

Consecutive typing forms one undo step, and undo returns to how things were before typing; the same holds for typing that replaces a selection.

Tests: `typing_replaces_selection_and_undo_groups_word`

### Undo restores everything 〔Must〕

After undo, both the source and the display return to how they were, including the height of the page.

Tests: `undo_restores_layout_height`

## 7. Input methods

### No formatting while composing 〔Must〕

While an input method is composing, the pinyin is only shown temporarily; the committed text replaces it, and the caret lands after the committed text. The result is the same whatever order the input method sends its messages in.

Tests: `result_string_replaces_pinyin`, `per_char_wm_char_replaces_pinyin`, `end_composition_before_result`, `empty_composition_then_result`

### Letters committed with Enter are kept as typed 〔Must〕

When Enter in an input method commits the raw letters, they are written exactly as typed, and further typing never swallows them. Esc cancels the composition and writes nothing.

Tests: `enter_commits_letters_as_is`, `new_composition_after_letters_keeps_them`, `escape_cancels_composition`

### Composing on the placeholder paragraph 〔Must〕

Typing with an input method on the empty paragraph at a list break works like typing directly: the paragraph is written to the source.

Tests: `composing_on_phantom_paragraph_makes_it_real`

## 8. Source and display agree

### The display always matches the source 〔Must〕

Whatever keys are pressed, what is on screen is computed from the source: no list numbers or quote marks show up where they shouldn't, and a local reparse gives exactly the same result as reparsing the whole document. Randomized key tests with fixed seeds check this over and over.

Tests: `random_keys_keep_invariants`, `random_keys_never_panic`, `parse_stays_equal_to_full_after_edits`

### The source view edits character by character 〔Must〕

In the source view, arrows move one character, Backspace deletes one character, there are no block walls, and tables are plain text.

Tests: `source_mode_steps_through_markers`, `source_mode_has_no_walls`, `source_mode_edits_tables_as_plain_text`
