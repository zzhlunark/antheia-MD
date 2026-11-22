//! 编辑器层的单元测试。
//!
//! 这些测试覆盖的是「按键/鼠标 → 文档操作」这一层的**意图**，不涉及
//! 像素。几何相关的测试在 `doc_view` 与 `antheia-layout` 里。
//!
//! 按主题分成若干组（IME、光标动画、表格焦点、纵向移动、粘贴吸附、
//! 剪贴板、滚动数学、行滑动、勾选）：每组都能独立阅读，改哪一块就
//! 跑哪一组。

use super::*;

#[cfg(test)]
mod ime_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        Document::new(text, LayoutParams::default())
    }

    /// ASCII：BMP 内，每个字符 1 个 UTF-16 code unit
    #[test]
    fn utf16_ascii_is_one_unit_per_byte() {
        let d = doc("hello");
        for (byte, _) in "hello".char_indices() {
            assert_eq!(
                byte_to_utf16(&d, byte),
                byte,
                "ASCII 下字节数就是 UTF-16 长度"
            );
        }
        assert_eq!(byte_to_utf16(&d, 5), 5);
        // 越界要钳住，不能 panic（IME 会传奇怪的值）
        assert_eq!(byte_to_utf16(&d, 99), 5);
    }

    /// 简体中文汉字：BMP 内，**1 字节 = 3 code unit**
    #[test]
    fn utf16_cjk_is_one_unit_per_char() {
        let d = doc("你好");
        assert_eq!(byte_to_utf16(&d, 0), 0);
        assert_eq!(byte_to_utf16(&d, 3), 1);
        assert_eq!(byte_to_utf16(&d, 6), 2);
        assert_eq!(utf16_to_byte(&d, 1), 3);
        assert_eq!(utf16_to_byte(&d, 2), 6);
    }

    /// emoji：不在 BMP，占**一对代理项** = 2 个 UTF-16 code unit，但 4 字节
    #[test]
    fn utf16_emoji_is_a_surrogate_pair() {
        let d = doc("a😀b");
        assert_eq!(byte_to_utf16(&d, 0), 0); // a
        assert_eq!(byte_to_utf16(&d, 1), 1); // 代理项高位
        assert_eq!(byte_to_utf16(&d, 5), 3); // 😀 占 2 个 unit → b 之前是 3
        assert_eq!(byte_to_utf16(&d, 6), 4);
        // 反向：unit 落在代理项**中间**时，钳到该字符的起点
        // （不劈开 emoji —— 半个代理项不是合法文本）
        assert_eq!(utf16_to_byte(&d, 1), 1);
        assert_eq!(utf16_to_byte(&d, 2), 1);
        assert_eq!(utf16_to_byte(&d, 3), 5, "代理项对之后就是 b");
    }

    /// **新旧实现对拍**：新实现走 ropey 的树查找，旧的走线性扫描。
    /// 两个在所有字符边界上必须给出同一个答案 —— 错一个，IME 的光标
    /// 就会偏，而那种偏移在界面上很难和「输入法自己错了」区分开。
    ///
    /// 这条测试是 `byte_to_utf16` 改成 O(log n) 的**唯一**安全依据：
    /// 它把「看着对」变成「逐点相等」。
    #[test]
    fn utf16_conversion_matches_the_linear_scan_reference() {
        // 覆盖：ASCII / CJK / emoji（代理对）/ 组合重音 / 高平面
        let text = "a你😀e\u{0301}🙂z";
        let d = doc(text);
        let rope = d.rope();

        // 参考实现 = 优化前那份，逐字符数
        fn ref_byte_to_utf16(rope: &ropey::Rope, byte: usize) -> usize {
            rope.byte_slice(..byte.min(rope.len_bytes()))
                .chars()
                .map(char::len_utf16)
                .sum()
        }
        fn ref_utf16_to_byte(rope: &ropey::Rope, unit: usize) -> usize {
            let mut remaining = unit;
            let mut byte = 0usize;
            for ch in rope.chars() {
                let n = ch.len_utf16();
                if remaining < n {
                    break;
                }
                remaining -= n;
                byte += ch.len_utf8();
            }
            byte.min(rope.len_bytes())
        }

        // 每个字符边界
        let mut boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        boundaries.push(text.len());
        for b in &boundaries {
            assert_eq!(
                byte_to_utf16(&d, *b),
                ref_byte_to_utf16(rope, *b),
                "byte={b} 处两个实现不一致"
            );
        }

        // 每个 UTF-16 code unit（含代理对中间位）
        for u in 0..=text.chars().map(char::len_utf16).sum::<usize>() {
            assert_eq!(
                utf16_to_byte(&d, u),
                ref_utf16_to_byte(rope, u),
                "utf16 unit={u} 处两个实现不一致"
            );
        }

        // 越界值也必须一致（IME 真会传越界的区间）
        for b in [text.len() + 1, text.len() * 2, usize::MAX] {
            assert_eq!(
                byte_to_utf16(&d, b),
                ref_byte_to_utf16(rope, b),
                "越界 byte={b} 不一致"
            );
        }
        for u in [text.chars().count() + 1, 999, usize::MAX] {
            assert_eq!(
                utf16_to_byte(&d, u),
                ref_utf16_to_byte(rope, u),
                "越界 unit={u} 不一致"
            );
        }
    }

    /// 往返一致：中英混排 + emoji + 组合字符
    #[test]
    fn utf16_roundtrip_on_mixed_text() {
        let text = "输入 nihao 👋 end";
        let d = doc(text);
        for (byte, _) in text.char_indices() {
            let unit = byte_to_utf16(&d, byte);
            assert_eq!(
                utf16_to_byte(&d, unit),
                byte,
                "byte={byte} 的往返必须回到原处"
            );
        }
        // 每个字符边界都能往返
        for (byte, ch) in text.char_indices() {
            let unit = byte_to_utf16(&d, byte);
            assert_eq!(
                utf16_to_byte(&d, unit + ch.len_utf16()),
                byte + ch.len_utf8()
            );
        }
    }

    /// 组合字符（e + 组合重音）不能被拆开
    #[test]
    fn utf16_keeps_combining_marks_with_base_char() {
        let text = "e\u{0301}x";
        let d = doc(text);
        // 'e' 1 字节 + 组合重音 2 字节 = 3 字节处，正好是两个 code point
        assert_eq!(
            byte_to_utf16(&d, 3),
            2,
            "两个 code point = 两个 UTF-16 unit"
        );
        assert_eq!(utf16_to_byte(&d, 2), 3, "反向也要能走回组合重音之后");
        // 不能把组合重音和后面的 'x' 合成一个 unit
        assert_eq!(byte_to_utf16(&d, 4), 3);
    }

    /// slice 用的是字节区间，中文要能切准
    #[test]
    fn slice_is_byte_exact_for_cjk() {
        let d = doc("你好世界");
        assert_eq!(d.slice(3..6), "好");
        assert_eq!(d.slice(0..6), "你好");
    }

    /// IME 的核心不变量：**提交前后组字串被整段替换**，不留下前缀残留。
    #[test]
    fn ime_composition_does_not_leave_prefix_behind() {
        let mut d = doc("");
        // 模拟：选中 [0,0)，组字 "ni"，再组字 "nihao"，最后提交 "你好"
        let sel = d.selection().range();
        assert_eq!(sel.start, 0);

        d.replace(sel.start, sel.end, "ni");
        let marked = sel.start..sel.start + 2;
        // 组字期间选区必须**覆盖组字串**
        d.set_selection_raw(Selection {
            anchor: marked.start,
            head: marked.end,
        });
        assert_eq!(d.selection().range(), marked, "组字期间选区要覆盖组字串");

        d.replace(marked.start, marked.end, "nihao");
        let marked = marked.start..marked.start + 5;
        d.set_selection_raw(Selection {
            anchor: marked.start,
            head: marked.end,
        });

        // 提交：整段替换
        d.replace(marked.start, marked.end, "你好");
        assert_eq!(d.slice(0..d.len()), "你好", "不能出现 nihao你好 这种残留");
        assert_eq!(d.len(), 6);
    }

    /// **回归（严重）**：组字**内部**的光标绝不能跑出组字串。
    ///
    /// 踩过的坑：`replace_and_mark_text_in_range` 把「组字串在文档里的
    /// **字节**起点」与「组字串内部的 **UTF-16** 下标」相加，再当成文档的
    /// UTF-16 下标去换算。文档越长这个值越离谱：在 74 万字节的文档中间，
    /// `start + 1` 早就越过了 UTF-16 总长，被钳到文末 ——
    /// 于是选区变成「组字串起点 → 文末」，下一个拼音字母把后面全部替换掉，
    /// 用户看到的就是「打一个字母会选中，然后后面的文字全部被替换」。
    ///
    /// 短文档里这个错误恰好落在「像样的」偏移上，所以一直没被发现。
    #[test]
    fn ime_cursor_stays_inside_the_composition() {
        let new_text = "nihao";
        // 关键：起点取一个**远大于组字串长度**的值（长文档中间）
        for start in [0usize, 37, 1_000, 300_000] {
            let (span, cursor) = marked_span(start, new_text, Some(3..3));
            assert_eq!(
                span,
                start..start + new_text.len(),
                "组字区间只能是组字串本身"
            );
            let cursor = cursor.expect("给了内部光标就该有值");
            assert!(
                cursor >= span.start && cursor <= span.end,
                "start={start}：组字内部的光标 {cursor} 跑到组字区间 {span:?} 外面了"
            );
            assert_eq!(
                cursor,
                start + 3,
                "「nihao」的第 3 个 UTF-16 下标 = 第 3 个字节"
            );
        }
        // 越界的下标只能钳到组字串末尾，不能跑到文档别处
        let (span, cursor) = marked_span(300_000, new_text, Some(99..99));
        assert_eq!(cursor, Some(span.end));
        // 中文组字串：UTF-16 下标与字节偏移**不等价**，必须按 UTF-16 算
        let (span, cursor) = marked_span(500, "你好", Some(1..1));
        assert_eq!(span, 500..506);
        assert_eq!(cursor, Some(503), "「你」占 3 字节 = 1 个 UTF-16 unit");
    }

    /// **回归**：组字/上屏时替换哪一段，只看**组字区间**，不看选区。
    ///
    /// Windows 的 gpui 后端在组字与上屏时一律传 `None`。早先我们退回读
    /// 「当前选区」—— 而选区会被点击、方向键、Ctrl+A 改动。一旦它变成了
    /// 一大段（比如 Ctrl+A 之后），组字就会把那一整段替换掉。
    #[test]
    fn ime_replace_range_comes_from_the_composition_not_the_selection() {
        let mut d = doc("aaa bbb ccc");
        let comp = 4..7; // "bbb"
        d.set_selection_raw(Selection {
            anchor: comp.start,
            head: comp.end,
        });

        // 组字区间在 → 用它（哪怕选区已经被改成别的）
        d.set_selection_raw(Selection {
            anchor: 0,
            head: d.len(),
        });
        assert_eq!(input_range(&d, None, Some(comp.clone())), comp);

        // 没有组字 → 才退回选区
        assert_eq!(input_range(&d, None, None), 0..d.len());

        // 显式区间（macOS / Linux 会传）优先级最高
        let utf16 = byte_to_utf16(&d, 8)..byte_to_utf16(&d, 11);
        assert_eq!(input_range(&d, Some(utf16), Some(comp)), 8..11);

        // 组字区间已经越界（文档被别的路径改短了）→ 不许用它
        assert_eq!(input_range(&d, None, Some(100..200)), d.selection().range());
    }
}

#[cfg(test)]
mod caret_anim_tests {
    use super::*;

    /// 打字之后必须立刻回到全亮，并在静默期内保持不透明
    #[test]
    fn typing_keeps_the_caret_solid_then_it_fades() {
        let mut a = CaretAnim::new();
        a.set_target(100.0, 50.0, 24.0);
        // 刚打完字：idle=0
        assert_eq!(a.alpha, 1.0);
        // 静默期内不该变暗
        let mut t = 0.0;
        while t < CARET_IDLE_MS - 20.0 {
            a.advance(16.0, true);
            t += 16.0;
        }
        assert!(a.alpha > 0.95, "静默期内应保持全亮，实际 {}", a.alpha);
        // 过了静默期就该开始淡出
        let mut faded = false;
        for _ in 0..200 {
            a.advance(16.0, true);
            if a.alpha < 0.6 {
                faded = true;
                break;
            }
        }
        assert!(faded, "静默期后应开始明灭，实际 alpha={}", a.alpha);
    }

    /// 第一次定位不能从 (0,0) 滑过来
    #[test]
    fn first_placement_is_immediate() {
        let mut a = CaretAnim::new();
        a.set_target(123.0, 45.0, 20.0);
        assert_eq!(a.x, 123.0, "首次应直接落位");
        assert_eq!(a.y, 45.0);
    }

    /// **空闲时不该一直要求重绘** —— 这是延迟高的根因。
    /// 旧实现是 60ms 死循环无条件 notify（每秒 16 次全窗口重绘）。
    #[test]
    fn idle_does_not_ask_for_repaint_every_step() {
        let mut a = CaretAnim::new();
        a.set_target(50.0, 50.0, 20.0);
        // 先跑到稳定状态（全亮、不移动）
        for _ in 0..60 {
            a.advance(16.0, false);
        }
        // 不闪烁时 alpha 恒为 1、位置不动 → 不该再要求重绘
        let mut repaints = 0;
        for _ in 0..100 {
            if a.advance(16.0, false) {
                repaints += 1;
            }
        }
        assert_eq!(
            repaints, 0,
            "未闪烁且光标不动时不该重绘，实际 {repaints} 次"
        );
    }

    /// 明灭时重绘频率要被 alpha 阈值限住，不能每帧都重绘
    #[test]
    fn blinking_repaint_rate_is_bounded() {
        let mut a = CaretAnim::new();
        a.set_target(10.0, 10.0, 20.0);
        a.idle_ms = CARET_IDLE_MS + 10.0;
        let steps = (CARET_BLINK_PERIOD_MS / 16.0) as usize;
        let mut repaints = 0;
        for _ in 0..steps {
            if a.advance(16.0, true) {
                repaints += 1;
            }
        }
        // 一个周期约 1100ms，按 16ms 步进是 ~68 步；
        // alpha 阈值 0.08 应把重绘压到 20 次以内。
        assert!(
            repaints < 20,
            "一个闪烁周期的重绘次数应受控，实际 {repaints}/{steps}"
        );
        assert!(repaints > 3, "明灭期间总得重绘几次，实际 {repaints}");
    }

    /// 位置平滑已移除：目标一变就落位，不再有「移动中」的密集排帧；
    /// 空闲时定时器仍须保持稀疏（旧实现每秒 16 次无条件重绘）。
    #[test]
    fn tick_interval_stays_sparse_without_position_animation() {
        let mut a = CaretAnim::new();
        a.set_target(0.0, 0.0, 20.0);
        a.advance(16.0, true);
        a.set_target(300.0, 0.0, 20.0);
        assert_eq!(a.x, 300.0, "位置平滑移除后应立即落位");
        assert!(a.next_tick_ms() > 16, "没有位置动画就不该密集排帧");
        for _ in 0..80 {
            a.advance(16.0, true);
        }
        let idle_tick = a.next_tick_ms();
        assert!(idle_tick >= 55, "静止时应变疏，实际 {idle_tick}ms");
    }
}

#[cfg(test)]
mod table_focus_tests {
    use super::*;

    /// **`cell_at` 按 x 区间判，不按中心距离判。**
    ///
    /// 早先 `offset_for_point` 用的是「离哪个格子的中心最近」。格子宽度
    /// 不等时（表格里很常见：长数字列会比短列宽好几倍），点窄格右半就会
    /// 跳到宽格上。生产行为由 `PaintedRow::cell_at` 的区间判定保证，
    /// 端到端覆盖见 `table_smoke` 的表格点击用例。
    /// `TableSelectionSpan::contains` 是矩形选区绘制的唯一判据。
    #[test]
    fn a_selection_span_covers_a_rectangle_in_any_drag_direction() {
        // 从右下往左上拖：head 在左上，focus 在右下
        let span = TableSelectionSpan {
            head_row: 1,
            focus_row: 3,
            head_col: 0,
            focus_col: 2,
        };
        for r in 1..=3 {
            for c in 0..=2 {
                assert!(span.contains(r, c), "({r},{c}) 应在矩形内");
            }
        }
        assert!(!span.contains(0, 0), "行在矩形外");
        assert!(!span.contains(2, 3), "列在矩形外");

        // 反向拖（左下 → 右上）给出同一个矩形
        let rev = TableSelectionSpan {
            head_row: 3,
            focus_row: 1,
            head_col: 2,
            focus_col: 0,
        };
        for r in 1..=3 {
            for c in 0..=2 {
                assert_eq!(rev.contains(r, c), span.contains(r, c));
            }
        }
    }
}

#[cfg(test)]
mod vertical_move_tests {
    use super::*;

    #[test]
    fn table_arrows_walk_graphemes_before_crossing_cells() {
        let doc = Document::new(
            "| a\u{301}bc | xy |\n| --- | --- |\n",
            antheia_layout::LayoutParams::default(),
        );
        let cells: Vec<_> = doc.layout().lines[0]
            .cells
            .iter()
            .enumerate()
            .map(|(col, c)| PaintedCell {
                col,
                src: c.src.clone(),
                text_at: c.text_at,
                x: 0.0,
                width: 100.0,
                align: antheia_markdown::Align::Left,
                lines: Rc::new(Vec::new()),
                formulas: Vec::new(),
            })
            .collect();
        let first = &cells[0].src;
        assert_eq!(
            table_character_target(&doc, &cells, first.start, "right", false, None),
            Some(first.start + 3)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "left", false, None),
            Some(first.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "left", false, None),
            Some(first.end - 1)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "right", false, None),
            Some(cells[1].src.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, cells[1].src.start, "left", false, None),
            Some(first.end)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "home", false, None),
            Some(first.start)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "end", false, None),
            Some(first.end)
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start + 3, "home", true, None),
            None
        );

        // ── 跨行 ─────────────────────────────────────────
        // 行尾最后一格按 → 要走到**下一行第一格**的开头，
        // 行首第一格按 ← 要退到**上一行最后一格**的末尾。
        // 早先这两步返回 `None`，于是落到 `move_caret` 的普通分支上，
        // 光标原地不动 —— 用户得先按 ↓ 再按 ← 才能到下一行。
        let last = cells.last().unwrap();
        let mk = |col: usize, src: Range<usize>| PaintedCell {
            col,
            src,
            text_at: 0,
            x: 0.0,
            width: 100.0,
            align: antheia_markdown::Align::Left,
            lines: Rc::new(Vec::new()),
            formulas: Vec::new(),
        };
        let prev_last = mk(1, 0..2);
        let next_first = mk(0, 40..43);
        assert_eq!(
            table_character_target(&doc, &cells, last.src.end, "right", false, Some(&next_first)),
            Some(next_first.src.start),
            "行尾 → 应跨到下一行第一格的开头"
        );
        assert_eq!(
            table_character_target(&doc, &cells, first.start, "left", false, Some(&prev_last)),
            Some(prev_last.src.end),
            "行首 ← 应跨到上一行最后一格的末尾"
        );
        // 本行还有邻居时，**优先本行**，不许被跨行抢走
        assert_eq!(
            table_character_target(&doc, &cells, first.end, "right", false, Some(&next_first)),
            Some(cells[1].src.start),
            "本行右边还有格子时不该跨行"
        );
    }

    /// **回归**：折行出来的视觉行必须能上下走到。
    ///
    /// 踩过的坑：`move_vertical` 按**逻辑行**走，而折行是 gpui 字形层内部
    /// 的事（`layout().lines` 与 `row_boxes` 里，一条逻辑行仍然只有一条）——
    /// 于是「一行字超出宽度折到下一行」之后，光标按 ↓ 直接跳到下一个
    /// 逻辑行，折行出来的那几行**永远到不了**。
    #[test]
    fn a_wrapped_line_is_walked_visual_row_by_visual_row() {
        // 一个逻辑行折成 3 个视觉行
        assert_eq!(vertical_target(true, 0, 3), VerticalTarget::SameLine(1));
        assert_eq!(vertical_target(true, 1, 3), VerticalTarget::SameLine(2));
        // 最后一行再按 ↓ 才跨到下一个逻辑行 —— 这正是原来缺的那一步
        assert_eq!(vertical_target(true, 2, 3), VerticalTarget::NextLine);
        // ↑ 对称
        assert_eq!(vertical_target(false, 2, 3), VerticalTarget::SameLine(1));
        assert_eq!(vertical_target(false, 1, 3), VerticalTarget::SameLine(0));
        assert_eq!(vertical_target(false, 0, 3), VerticalTarget::PrevLine);
    }

    /// 不折行（1 个视觉行）时行为与旧版一致：↓ 直接跨到下一逻辑行。
    #[test]
    fn single_row_lines_still_cross_lines() {
        assert_eq!(vertical_target(true, 0, 1), VerticalTarget::NextLine);
        assert_eq!(vertical_target(false, 0, 1), VerticalTarget::PrevLine);
    }

    /// 视觉行数异常（0）不能原地卡住 —— 宁可跨行。
    #[test]
    fn a_zero_visual_row_count_still_moves() {
        assert_eq!(vertical_target(true, 0, 0), VerticalTarget::NextLine);
        assert_eq!(vertical_target(false, 0, 0), VerticalTarget::PrevLine);
    }
}

#[cfg(test)]
mod edit_snapping_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        Document::new(text, LayoutParams::default())
    }

    /// **回归（严重）**：`Ctrl+A` 全选之后按退格必须删掉整篇。
    ///
    /// 踩过的坑：`backspace()` 先把选区塌成 `caret(head)` 再删 ——
    /// 于是「全选删除」变成「删掉最后一个字符」，用户看到的是
    /// 「全选之后删不掉」。
    #[test]
    fn select_all_is_not_collapsed_before_deleting() {
        let mut d = doc("hello **world**");
        d.set_selection_raw(Selection {
            anchor: 0,
            head: d.len(),
        });
        let sel = snap_for_edit(&d);
        assert!(!sel.is_empty(), "全选不能被塌成光标");
        assert_eq!(sel.range(), 0..d.len());
        // 用这个选区去删，整篇必须清空
        d.set_selection_raw(sel);
        assert!(d.delete_backward());
        assert_eq!(d.text(), "");
    }

    /// 空选区（光标）不能被变成选区，位置也不能丢。
    #[test]
    fn an_empty_selection_stays_a_caret() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection::caret(6));
        let sel = snap_for_edit(&d);
        assert!(sel.is_empty(), "光标还是光标");
        assert_eq!(sel.head, 6);
    }

    /// 反向选区（anchor > head）不能被「规范化」掉方向。
    #[test]
    fn a_reversed_selection_keeps_its_direction() {
        let mut d = doc("hello world");
        d.set_selection_raw(Selection { anchor: 9, head: 3 });
        let sel = snap_for_edit(&d);
        assert_eq!(sel.anchor, 9);
        assert_eq!(sel.head, 3);
        assert_eq!(sel.range(), 3..9);
    }

    /// **marker 隐藏时**，落在标记内部的偏移必须被拉出来。
    ///
    /// 光标所在的那个块标记是显示的（`gaps` 为空），所以这个场景只在
    /// 「光标在别的块」时出现 —— 也正因为如此，它才是最难发现的一类错位。
    ///
    /// 拉向**标记之后**（`g.src.end`）而不是之前：光标停在标记前时按
    /// 回车会把 `**` 剖开（上一行少了闭合标记，渲染时星号凭空出现），
    /// 用户会描述成「换行把最后一个字带走了」。详见
    /// `LinePlan::snap_out_of_gaps` 的注释。
    #[test]
    fn hidden_markers_are_snapped_out() {
        let mut d = doc("**bold**\n\nplain\n");
        // 光标放到第二段 → 第一段的标记隐藏，`gaps` 才有内容
        d.set_selection_raw(Selection::caret(d.len() - 2));
        let line = d.line_of(1).expect("第一段");
        assert!(!line.gaps.is_empty(), "非激活块的标记应当是隐藏的");
        let g = line.gaps[0].clone();
        let inside = g.src.start + 1; // 落在 `**` 内部
        assert!(line.is_marker(inside), "前提：{inside} 确实在标记里");
        assert_eq!(
            d.snap_offset(inside),
            g.src.end,
            "必须被拉到 marker **之后**（内容侧）"
        );
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    /// 只需要一个 Document —— 不需要真的起 App
    fn ed(text: &str, caret: usize) -> Document {
        let mut d = Document::new(text, LayoutParams::default());
        d.set_selection_raw(Selection::caret(caret.min(d.len())));
        d
    }

    fn clip(text: &str, caret: usize) -> String {
        clipboard_text(&ed(text, caret))
    }

    fn clip_sel(text: &str, anchor: usize, head: usize) -> String {
        let mut d = Document::new(text, LayoutParams::default());
        d.set_selection_raw(Selection { anchor, head });
        clipboard_text(&d)
    }

    /// 有选区 → 复制选区原文
    #[test]
    fn copy_takes_the_selection_verbatim() {
        assert_eq!(clip_sel("hello world", 0, 5), "hello");
    }

    /// **复制的是 Markdown 源码，不是渲染后的样子** —— Typora 就是这样，
    /// 粘到别处还是能编辑的 Markdown。
    #[test]
    fn copy_gives_source_not_rendered_text() {
        assert_eq!(
            clip_sel("**bold**", 0, 8),
            "**bold**",
            "要复制源码，星号不能丢"
        );
    }

    /// 没有选区 → 复制光标所在的整行（终端式行为，Typora 同款）
    #[test]
    fn copy_without_selection_takes_the_whole_line() {
        let text = "first\nsecond line\nthird";
        // 光标在第二行中间
        assert_eq!(clip(text, 9), "second line\n");
        // 光标正好在行首
        assert_eq!(clip(text, 6), "second line\n");
        // 光标在行尾（换行符之前）
        assert_eq!(clip(text, 17), "second line\n");
    }

    /// 光标在表格里且没有选区 → 复制**整张表**的源码。只复一行粘到
    /// 别处连分隔行都没有，拼不成表 —— 用户报的「复制不完整表格」。
    #[test]
    fn copy_in_a_table_without_selection_takes_the_whole_table() {
        let table = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n";
        let text = format!("前言。\n\n{table}\n末段。\n");
        // 光标落在数据行 "2" 里
        let caret = text.find("| 2 |").unwrap() + 4;
        assert_eq!(clip(&text, caret), table, "要含表头与分隔行");
        // 光标在表头也一样
        let caret = text.find("乙").unwrap();
        assert_eq!(clip(&text, caret), table);
        // 表格外的普通行不受影响
        let caret = text.find("前言").unwrap();
        assert_eq!(clip(&text, caret), "前言。\n");
    }

    /// 中文与 emoji 的选区按**字节**切，不能切坏 UTF-8
    #[test]
    fn copy_handles_multibyte() {
        // 「你」= 3 字节，切出前 6 字节应为「你好」
        assert_eq!(clip_sel("你好世界", 0, 6), "你好");
        // emoji = 4 字节 / 2 个 UTF-16 unit
        assert_eq!(clip_sel("a😀b", 1, 5), "😀");
    }

    /// 空文档复制不应 panic
    #[test]
    fn copy_on_empty_document() {
        assert_eq!(clip("", 0), "\n");
    }
}

#[cfg(test)]
mod scroll_math_tests {
    use super::scroll_offset_for_line;

    const VH: f32 = 600.0;
    const PAD: f32 = 44.0;

    /// 已经在视口里 → 不该动
    #[test]
    fn visible_line_does_not_scroll() {
        // 实际行坐标包含顶部留白：344..372，仍在 0..600 的视口里。
        assert_eq!(scroll_offset_for_line(300.0, 28.0, 0.0, VH, PAD), None);
    }

    /// 目标在**下面** → 平移量要变成负的（往下滚）
    #[test]
    fn line_below_viewport_scrolls_down() {
        let off = scroll_offset_for_line(5000.0, 28.0, 0.0, VH, PAD).expect("应该滚");
        assert!(off < 0.0, "往下滚时平移量必须是负的，实际 {off}");
        // 滚完之后这一行的**底**应贴在视口下沿内侧
        let row_top = PAD + off + 5000.0;
        let expect_top = VH - 28.0 * 0.5 - 28.0;
        assert!(
            (row_top - expect_top).abs() < 0.5,
            "滚完后行顶应在 {expect_top} 附近，实际 {row_top}"
        );
    }

    /// 上沿分支**绝不能返回正的平移量**。
    ///
    /// gpui 把平移量夹在 `[-max, 0]`，给正值会被夹回 0 ——
    /// 那样这一帧等于什么都没做，表现为「跳不过去」。
    #[test]
    fn never_requests_a_positive_offset() {
        // 文档开头、滚动在 0 时，y 很小的行会落在上沿余量之上
        let off = scroll_offset_for_line(10.0, 28.0, 0.0, VH, PAD);
        if let Some(v) = off {
            assert!(v <= 0.0, "平移量不能为正，实际 {v}");
        }
        // 给一个非法的正 offset，也不能变成正
        let off = scroll_offset_for_line(10.0, 28.0, 500.0, VH, PAD);
        if let Some(v) = off {
            assert!(v <= 0.0, "平移量不能为正，实际 {v}");
        }
    }

    // ── 平滑滚动 ─────────────────────────────────────────

    /// 幂等：已经在正确位置就不该反复调
    #[test]
    fn scroll_converges() {        let mut off = 0.0f32;
        for _ in 0..8 {
            match scroll_offset_for_line(4000.0, 28.0, off, VH, PAD) {
                Some(next) => off = next,
                None => break,
            }
        }
        assert_eq!(
            scroll_offset_for_line(4000.0, 28.0, off, VH, PAD),
            None,
            "反复调用应收敛到「不用滚」，实际停在 {off}"
        );
    }

    /// 视口无效时不要乱动
    #[test]
    fn degenerate_viewport_is_ignored() {
        assert_eq!(scroll_offset_for_line(100.0, 28.0, 0.0, 0.0, PAD), None);
        assert_eq!(scroll_offset_for_line(100.0, 0.0, 0.0, VH, PAD), None);
    }

    /// 折行很高的一行（一个段落折成 8 行）也能正确处理
    #[test]
    fn tall_wrapped_row_is_handled() {
        let h = 28.0 * 8.0;
        let off = scroll_offset_for_line(9000.0, h, 0.0, VH, PAD).expect("应该滚");
        let row_top = PAD + off + 9000.0;
        let row_bottom = row_top + h;
        assert!(row_top >= 0.0, "行顶应在上沿之下，实际 {row_top}");
        assert!(
            row_bottom <= VH + 0.5,
            "行底应在下沿之上，实际 {row_bottom}"
        );
    }
}
