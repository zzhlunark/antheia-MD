# 编辑行为规范

中文 · [English](editing.en.md)

这份文档管编辑视图里每一次按键的结果：光标停在哪里，打字、回车、删除、快捷键之后源码变成什么样。

## 怎么读

例子用一小段源码表示，`‸` 是光标，`«` 和 `»` 之间是选区。箭头旁边写着按下的键，下面是按键之后的源码：

```text
- 苹果‸
  ↓ Enter
- 苹果
- ‸
```

每条规则标有等级：

- **必须**：编辑器的承诺。改动它就是改变产品，需要先讨论，再改测试，最后改代码。
- **建议**：为了顺手而做的便利。以后可能调整，但调整时同样要先改测试。

每条规则下面写着验证它的测试。测试是最终标准，文档和测试对不上时，以测试为准。`scripts/check-spec.sh` 会检查这里写到的测试都确实存在。

在源码视图里，编辑器就是一个普通的文本编辑器：没有隐藏的标记，没有块边界，下面这些规则只有输入法和撤销两节仍然适用。

## 一、光标

### 标记只在光标旁边露出来 〔必须〕

光标碰到哪段带格式的文字，那段文字的标记才露出来；光标离开，标记就收起。标记露出与收起不改变行高，下方的内容不会跳动。

```text
前文 粗体 后文      光标在别处，看到的是排好的「粗体」
前文 **粗‸体** 后文  光标进入，露出 **
```

测试：`markers_reveal_only_when_caret_touches`、`heading_reveal_keeps_height_stable`

### 光标不停在外框里 〔必须〕

列表的序号和任务框、引用的 `>`、续行前的缩进，显示成编号、竖条和空白，光标不会停在它们中间。无论光标是用方向键、鼠标还是撤销到达的，最后都落在最近的可停位置上。

```text
> 引用
> ‸第二行          光标在 > 之后，不会停在 > 前面
```

测试：`caret_never_enters_list_markers`

### 列表之后的空行可以停 〔必须〕

列表结束后的空行是可以落笔的地方；松散列表中间的空行不是。

测试：`blank_lines_after_a_list_are_stops`

### 块之后的空行上，块保持排好的样子 〔必须〕

光标停在代码块、分隔线之后的空行上时，那一块不露出源码，光标就在块下面的这一行里。

测试：`blank_after_trailing_block_keeps_it_rendered`

### 方向键一下跨过一组标记 〔必须〕

`**`、`*`、`~~` 这样的标记，方向键一下就跨过去，不需要一个字符一个字符地按。点在两个星号之间时，光标靠到近的一边。

```text
前 ‸**粗体** 后
  ↓ →
前 **‸粗体** 后
```

测试：`arrows_cross_markers_in_one_step`

### 上下移动记住列 〔必须〕

连续按上下方向键时，光标保持同一个水平位置：穿过短行时贴着行尾，回到长行时回到原来的列。

测试：`vertical_move_keeps_goal_column`、`down_leaves_heading_and_table`、`up_leaves_table`

### Home 落在内容的起点 〔必须〕

在列表、引用和标题里按 Home，光标落在文字的开头，而不是标记前面。再按一次仍然停在这里。End 落在行尾。

```text
1. a
2. b
3. c‸
  ↓ Home
1. a
2. b
3. ‸c
```

测试：`home_goes_to_content_start`

### 按词移动 〔必须〕

Ctrl 加左右方向键按词移动，连续的空格算作一处。

测试：`word_moves_skip_runs`

## 二、行内格式

### Ctrl+B 作用于整个词 〔必须〕

没有选区时按 Ctrl+B，加粗光标所在的整个词；已经加粗的，再按一次取消。连续的汉字算一个词，标点不算。光标在词与词之间时，只插入一对空的标记，不擅自加粗旁边的词。

```text
这是中‸文，好
  ↓ Ctrl+B
**这是中‸文**，好
```

测试：`ctrl_b_expands_to_word`、`bold_toggles_on_selection`

### 加粗只写 `**` 〔必须〕

格式快捷键只写 Markdown 的标记，从不写 `<strong>` 之类的 HTML。紧挨着中文标点也照样成立。

```text
他说：«你好»。
  ↓ Ctrl+B
他说：**你好**。
```

测试：`bold_next_to_cjk_punctuation_stays_markdown`、`bold_next_to_punctuation_still_bold`

### 格式边缘的空格落在外面 〔必须〕

在格式文字的末尾打空格，空格落到标记外面；在开头打空格，同样落到外面。在格式文字中间打空格，空格留在里面。

```text
**粗体‸**
  ↓ 空格
**粗体** ‸
```

测试：`bold_trailing_space_outside`、`bold_leading_space_outside`、`space_inside_bold_stays_bold`

### 第二个星号成对 〔建议〕

打一个 `*` 得到一对 `*‸*`，再打一个得到 `**‸**`。在一对里打完字再打收尾的符号，光标直接跳过已有的那个，不会多出一个。

```text
x ‸
  ↓ 依次打 * * a b * *
x **ab**‸
```

测试：`second_star_makes_bold`、`auto_pair_skips_existing_closer`

### 括号与引号成对 〔建议〕

括号、引号、反引号成对输入；有选区时把选区包起来；英文单词里的撇号不配对。在一对空括号之间退格，两个一起删掉。这项可以在设置里关闭。

测试：`brackets_pair_skip_and_delete`、`wraps_selection_and_keeps_apostrophe`

### 分隔线与围栏不配对 〔必须〕

在行首打 `***` 或 ```` ``` ````，得到的就是这几个字符本身，不会被配对成别的东西。

测试：`auto_pair_leaves_rules_and_fences_alone`

### 智能标点 〔建议〕

`--` 变成破折号，`...` 变成省略号。这项可以在设置里关闭。

测试：`smart_dash_and_ellipsis`

## 三、块

### 回车续写，空项退出 〔必须〕

在列表项末尾回车，新起一项，有序列表的编号加一，任务列表带上空的任务框。在空项上回车，退出列表。

```text
1. a‸
  ↓ Enter
1. a
2. ‸
```

测试：`enter_continues_list_and_exits_on_empty_item`、`ordered_list_numbers_increment`、`list_enter_continues_then_exits`

### 引用里回车一次就换行 〔必须〕

在引用末尾回车，引用里新起一行；在空行上再回车，退出引用。

```text
> 你好世界‸
  ↓ Enter
> 你好世界
>
> ‸
```

测试：`quote_enter_is_one_press`、`quote_enter_continues_then_exits`、`quote_new_line_has_a_caret_spot`

### 回车之后退格，一下回到原样 〔必须〕

刚按下的回车，用一次退格就能撤回，不论是在标题、段落、列表还是引用里。

```text
# 你好‸世界
  ↓ Enter，再 Backspace
# 你好‸世界
```

测试：`one_key_joins_back`、`backspace_on_continued_quote_line_joins_back`

### 在列表中间分开列表 〔必须〕

在列表中间的空项上回车（或在某一项末尾连按两次回车），列表从这里断开，光标停在断口处的一个空段落上。这个段落只存在于屏幕上：打下第一个字，它才写进源码，前后成为两个列表，下半段的编号保持不变；什么也没打就离开，它就消失，列表合回原样。

```text
1. 你好
2. 你好‸
3. 你好
  ↓ Enter，Enter，打「中」
1. 你好
2. 你好

中‸

3. 你好
```

测试：`enter_twice_in_middle_of_list_splits_it`、`leaving_phantom_without_typing_leaves_text_clean`、`emptying_the_paragraph_between_lists_goes_back_to_phantom`

### 分隔线之后回车直接起新段 〔必须〕

在分隔线末尾回车，光标直接落到分隔线下方的新段落里。

测试：`enter_after_rule_starts_a_paragraph_at_once`

### 在分隔线上打字 〔必须〕

在分隔线末尾打字照常输入，分隔线变回普通文字。

```text
---‸
  ↓ 打 x
---x‸
```

测试：`typing_on_rule_shows_its_source`

### 全角符号起块 〔建议〕

在行首打全角的 `》` 再打空格，等同于 `> `，起一段引用。

测试：`fullwidth_quote_shorthand`

### Tab 缩进 〔必须〕

在列表项里按 Tab，这一项连同它的子项一起缩进一级；Shift+Tab 反过来。

测试：`tab_indents_list_item`、`indent_moves_children_too`

### 表格始终按表格显示 〔必须〕

表格在编辑时也按表格显示，不露出竖线和分隔行，只露出光标所在单元格里的格式标记。

测试：`inserted_table_shows_rendered`、`filled_table_with_caret_shows_rendered`、`caret_cell_reveals_marks`

### 在表格里移动 〔必须〕

左右方向键在单元格之间移动时跳过竖线和分隔行；Home、End 停在当前单元格内；Tab 走到下一格，在最后一格按 Tab 添加一行；在表格最后一行按下方向键，在表格下方起一个新段落。

测试：`right_arrow_jumps_to_next_cell`、`right_arrow_skips_delimiter_row_and_hidden_marks`、`home_end_stay_in_cell`、`tab_walks_table_cells_and_adds_row`、`down_at_end_of_table_adds_paragraph`、`caret_enters_table_in_a_cell`

### 单元格里的特殊字符 〔必须〕

在单元格里打 `|`，写进源码的是 `\|`，表格不会被打散；Shift+Enter 在格内换行，写成 `<br>`。

测试：`typed_pipe_in_cell_is_escaped`、`shift_enter_in_cell_inserts_br`

### 粘贴表格数据 〔建议〕

把制表符分隔的文字（比如从表格软件复制的内容）粘进单元格，按格填入，行不够时自动添加。

测试：`tsv_paste_fills_cells_and_adds_rows`

## 四、删除

### 删光格式文字，标记一起去掉 〔必须〕

退格时跨过标记删前面的字；格式里的字删光之后，两边的标记一并去掉，不留下空的 `****`。

```text
前 **粗**‸ 后
  ↓ Backspace
前 ‸ 后
```

测试：`backspace_skips_markers_and_drops_empty_pairs`、`backspace_after_marker_removes_it`

### 删不出块边界 〔必须〕

代码块、公式块、HTML 块、表格和分隔线有固定的骨架。在块里退格或 Delete，碰到边界就停下，不会把骨架删坏，也不会把外面的文字拉进来。

~~~text
```
‸code
```
  ↓ Backspace
（不变）
~~~

测试：`code_block_backspace_cannot_cross_fence`、`table_backspace_cannot_cross_boundary`、`backspace_at_cell_start_keeps_pipes`、`indented_code_is_a_wall`

### 从外面删一个块，要按两下 〔必须〕

在块的外面朝它退格或 Delete，第一下只把光标挪到块的边上，并用红框标出整块；第二下才删掉整块。删完之后，前后的段落仍各自独立。第一下之后按了别的键，就不再删除。

```text
上文

---

‸下文
  ↓ Backspace
上文

---‸

下文
  ↓ Backspace
上文

‸下文
```

测试：`table_backspace_two_step`、`table_delete_two_step`、`code_block_two_step_from_outside`、`horizontal_rule_two_step_delete`、`armed_block_disarms_on_other_keys`

### 空的块一下删掉 〔必须〕

块里没有内容时，退格一次就删掉整块。

测试：`empty_table_delete_once`、`empty_code_block_delete_once`

### 段落不会并进表格 〔必须〕

在表格下方的段落开头退格，段落不会变成表格的一行。

测试：`paragraph_never_merges_into_table`

### 删除表格里的选区 〔必须〕

表格里任何选区都能安全删除，删完能撤销回原样。整行选中时，红框标出的就是 Delete 会删掉的行，表头也可以删；选中整张表时删掉整张表。

测试：`deleting_any_selection_in_a_table_is_safe`、`deleting_selected_rows_removes_their_source`、`whole_table_selection_deletes_the_table`

## 五、选择

### 双击选词 〔必须〕

双击选中一个词。

测试：`double_click_selects_word`

### 跨块选择时显示排好的样子 〔必须〕

选区在一个块里时，这一块照常露出源码；选区跨过多个块时，整片保持排好的样子，便于看清选中了什么。

测试：`selection_inside_one_block_keeps_source_view`、`selection_across_blocks_keeps_rendered_view`

## 六、撤销

### 打字按词撤销 〔必须〕

连续打字合成一步撤销，撤销回到打字之前的样子；替换选区的输入也是如此。

测试：`typing_replaces_selection_and_undo_groups_word`

### 撤销恢复原样 〔必须〕

撤销之后，源码和显示都回到之前的样子，包括版面的高度。

测试：`undo_restores_layout_height`

## 七、输入法

### 组字时不写入格式 〔必须〕

输入法组字期间，拼音只是临时显示；上屏的文字替换掉拼音，光标落在上屏文字之后。不论输入法以什么顺序发消息，结果都一样。

测试：`result_string_replaces_pinyin`、`per_char_wm_char_replaces_pinyin`、`end_composition_before_result`、`empty_composition_then_result`

### 回车上屏的字母原样保留 〔必须〕

在输入法里按回车直接上屏字母时，这些字母原样写入，之后继续打字也不会吞掉它们。Esc 取消组字，什么也不写入。

测试：`enter_commits_letters_as_is`、`new_composition_after_letters_keeps_them`、`escape_cancels_composition`

### 在预备段落上组字 〔必须〕

在列表断口的空段落上用输入法打字，和直接打字一样，这个段落会写进源码。

测试：`composing_on_phantom_paragraph_makes_it_real`

## 八、源码一致

### 显示和源码始终一致 〔必须〕

无论怎样敲键，屏幕上的内容都从源码算出：不会露出不该露的列表序号或引用标记，局部重新解析的结果与整篇重新解析完全相同。随机按键测试用固定的种子反复验证这一点。

测试：`random_keys_keep_invariants`、`random_keys_never_panic`、`parse_stays_equal_to_full_after_edits`

### 源码视图逐字编辑 〔必须〕

在源码视图里，方向键逐字移动，退格逐字删除，没有块边界，表格就是普通文本。

测试：`source_mode_steps_through_markers`、`source_mode_has_no_walls`、`source_mode_edits_tables_as_plain_text`
