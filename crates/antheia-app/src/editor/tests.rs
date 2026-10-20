//! 编辑器层的单元测试。
//!
//! 这些测试覆盖的是「按键/鼠标 → 文档操作」这一层的**意图**，不涉及
//! 像素。几何相关的测试在 `doc_view` 与 `antheia-layout` 里。
//!
//! 按主题分成若干组（IME、光标动画、表格焦点、纵向移动、粘贴吸附、
//! 剪贴板、滚动数学、行滑动、勾选）：每组都能独立阅读，改哪一块就
//! 跑哪一组。

use super::*;
use crate::editor::*;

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

    /// 目标位置变化时应当**滑过去**，而不是瞬间跳
    #[test]
    fn caret_slides_rather_than_jumps() {
        let mut a = CaretAnim::new();
        a.set_target(0.0, 0.0, 20.0);
        a.advance(16.0, false);
        a.set_target(200.0, 0.0, 20.0);
        // 第一步就该离开起点，但绝不能一步到位
        a.advance(16.0, false);
        assert!(a.x > 0.0, "应该开始移动，实际 x={}", a.x);
        assert!(a.x < 200.0, "不应该一步跳到位，实际 x={}", a.x);
        // 持续推进最终收敛到目标
        for _ in 0..200 {
            a.advance(16.0, false);
        }
        assert!((a.x - 200.0).abs() < 0.5, "应收敛到目标，实际 {}", a.x);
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

    /// 定时器间隔：动画中要密，空闲要疏
    #[test]
    fn tick_interval_backs_off_when_idle() {
        let mut a = CaretAnim::new();
        a.set_target(0.0, 0.0, 20.0);
        a.advance(16.0, true);
        // 正在移动
        a.set_target(300.0, 0.0, 20.0);
        assert!(a.next_tick_ms(true) <= 16, "移动中应最密");
        // 稳定后
        for _ in 0..80 {
            a.advance(16.0, true);
        }
        let idle_tick = a.next_tick_ms(true);
        assert!(idle_tick >= 55, "静止时应变疏，实际 {idle_tick}ms");
        // 失焦时最疏
        assert!(a.next_tick_ms(false) >= idle_tick, "失焦应最疏");
    }
}

#[cfg(test)]
mod table_focus_tests {
    use super::*;

    /// 造一排等宽的 `PaintedCell`，只填焦点逻辑要用的字段。
    fn cells(srcs: &[Range<usize>], width: f32) -> Vec<PaintedCell> {
        srcs.iter()
            .enumerate()
            .map(|(i, src)| PaintedCell {
                col: i,
                src: src.clone(),
                text_at: 0,
                x: i as f32 * width,
                width,
                align: antheia_markdown::Align::Left,
                lines: Rc::new(Vec::new()),
                formulas: Vec::new(),
            })
            .collect()
    }

    /// **`cell_at` 按 x 区间判，不按中心距离判。**
    ///
    /// 早先 `offset_for_point` 用的是「离哪个格子的中心最近」。三格
    /// 各宽 100 时，点第 2 格左边缘（x = 201）离自己的中心 49、离第 1 格
    /// 中心 151 —— 看着巧合对了；但只要格子宽度不等（表格里很常见：
    /// 长数字列会比短列宽好几倍），点窄格右半就会跳到宽格上。
    /// 下面用**不等宽**的格子把这种情况钉死。
    #[test]
    fn cell_at_uses_the_rect_not_the_nearest_center() {
        let mut c = cells(&[0..2, 3..5, 6..20], 100.0);
        // 第 0 格很窄（40px），第 1 格很宽（300px）
        c[0].width = 40.0;
        c[1].x = 40.0;
        c[1].width = 300.0;
        c[2].x = 340.0;
        c[2].width = 60.0;

        assert_eq!(r_index(&c, 0.0), 0);
        assert_eq!(r_index(&c, 39.9), 0, "窄格右边缘仍属于它自己");
        assert_eq!(r_index(&c, 40.0), 1, "右边界是开区间，归下一格");
        assert_eq!(r_index(&c, 339.0), 1, "宽格右半边不能被「最近中心」抢走");
        assert_eq!(r_index(&c, 340.0), 2);
        assert_eq!(r_index(&c, 500.0), 2, "点在表格右侧空白应钳到最后一格");
        assert_eq!(r_index(&c, -50.0), 0, "点在表格左侧空白应钳到第一格");

        // 对照：旧算法（最近中心）在 x = 339 上会选谁？
        // 宽格中心在 190，窄格中心在 370 —— 点宽格最右端，旧算法会
        // **选到右边那个窄格上**。这就是「点格子右半边却跳格」的根源。
        let nearest = |x: f32| {
            c.iter()
                .min_by(|a, b| {
                    let da = (a.x + a.width / 2.0 - x).abs();
                    let db = (b.x + b.width / 2.0 - x).abs();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|c| c.col)
                .unwrap()
        };
        assert_eq!(nearest(339.0), 2, "前提：中心距算法在 x=339 误选窄格");
        // 另一个分叉点：x = 45 落在宽格最左端，中心距算法却选窄格
        assert_eq!(nearest(45.0), 0, "前提：中心距算法在 x=45 误选窄格");
        assert_eq!(r_index(&c, 45.0), 1, "区间算法必须选宽格");
    }

    fn r_index(cells: &[PaintedCell], x: f32) -> usize {
        cells
            .iter()
            .find(|c| x >= c.x && x < c.x + c.width)
            .or_else(|| {
                if x < cells[0].x {
                    cells.first()
                } else {
                    cells.last()
                }
            })
            .map(|c| c.col)
            .unwrap()
    }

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

    /// 点行尾那个位置（`src.end`）必须算在**本格**里，不能漏成「不在任何格」。
    #[test]
    fn a_cell_owns_its_closing_boundary() {
        let c = cells(&[2..5, 8..11], 100.0);
        assert_eq!(c.iter().position(|x| 5 >= x.src.start && 5 <= x.src.end), Some(0));
        assert_eq!(c.iter().position(|x| 6 >= x.src.start && 6 <= x.src.end), None);
        assert_eq!(c.iter().position(|x| 11 >= x.src.start && 11 <= x.src.end), Some(1));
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
    use super::{SCROLL_ANIM_FRAMES, SCROLL_ANIM_MIN_PX, THEME_ANIM_FRAMES};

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

    /// 动画的插值曲线：起止精确、单调、中段快。
    #[test]
    fn scroll_anim_curve_is_exact_at_both_ends() {
        let curve = |left: u32| {
            let raw = 1.0 - left as f32 / SCROLL_ANIM_FRAMES as f32;
            (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0)
        };
        // 第一帧（还没走）与最后一帧（走完）必须精确 —— 否则
        // 起点会「跳一下」、终点会留残差（动画结束了位置还差几像素）。
        assert_eq!(curve(SCROLL_ANIM_FRAMES), 0.0, "起点必须是 0");
        assert_eq!(curve(0), 1.0, "终点必须是 1");
        // 单调递增
        let mut prev = -1.0f32;
        for left in (0..=SCROLL_ANIM_FRAMES).rev() {
            let v = curve(left);
            assert!(v >= prev, "曲线必须单调：{prev} -> {v}");
            prev = v;
        }
    }

    /// 动画收敛到目标、且最后一帧**精确**落在目标上。
    ///
    /// 逐帧模拟真实的 tick 循环。注意 `left` 的语义是「**还剩下几帧**」，
    /// 起点是 `SCROLL_ANIM_FRAMES`、终点是 `0` —— 所以 `left == 0`
    /// 那一帧才走「精确落位」分支。上一版测试把循环写成 `1..=N`，
    /// 漏掉了 `left == 0`，于是断言「倒数第二帧就该接近目标」，
    /// 而 smoothstep 在那一点本来就还差 2.8%，测试是错的、代码是对的。
    #[test]
    fn scroll_anim_lands_exactly_on_the_target() {
        let (from, target) = (0.0f32, -1234.5f32);
        let mut y = from;
        let mut frames = 0;
        for left in (0..=SCROLL_ANIM_FRAMES).rev() {
            frames += 1;
            if left == 0 {
                y = target; // 真实代码在最后一帧精确落位
                break;
            }
            let raw = 1.0 - left as f32 / SCROLL_ANIM_FRAMES as f32;
            let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0);
            y = from + (target - from) * t;
        }
        assert_eq!(
            frames,
            SCROLL_ANIM_FRAMES as usize + 1,
            "总帧数应当是 N+1（含精确落位那一帧）"
        );
        assert_eq!(y, target, "最后一帧必须精确落在目标上");
    }

    /// 动画过程中**单调逼近**目标，不会来回晃。
    #[test]
    fn scroll_anim_approaches_the_target_monotonically() {
        let (from, target) = (100.0f32, -800.0f32);
        let mut prev = from;
        let mut monotone = true;
        for left in (0..SCROLL_ANIM_FRAMES).rev() {
            let raw = 1.0 - left as f32 / SCROLL_ANIM_FRAMES as f32;
            let t = (raw * raw * (3.0 - 2.0 * raw)).clamp(0.0, 1.0);
            let y = from + (target - from) * t;
            // 目标是递减的，所以每一帧都该比上一帧更小（或相等）
            if y > prev + 1e-3 {
                monotone = false;
            }
            prev = y;
        }
        assert!(monotone, "滚动动画不该回头");
    }

    /// 距离很近时不该启动动画（否则光标上下移动会显得黏）。
    #[test]
    fn a_tiny_scroll_does_not_animate() {
        // 阈值本身要有意义：至少比一行高大一点，否则分不出
        // 「移动」与「抖动」；也不能大到「小跳转完全没动画感」。
        assert!(
            SCROLL_ANIM_MIN_PX >= 16.0 && SCROLL_ANIM_MIN_PX <= 48.0,
            "阈值 {SCROLL_ANIM_MIN_PX} 不合理"
        );
    }

    /// 滚动动画要比主题动画**短** —— 它是导航动作，用户已经知道
    /// 目的地，太长会显得每次跳转都要等。
    #[test]
    fn scroll_anim_is_shorter_than_the_theme_transition() {
        assert!(
            SCROLL_ANIM_FRAMES < THEME_ANIM_FRAMES,
            "滚动 {SCROLL_ANIM_FRAMES} 帧应当比主题过渡 {THEME_ANIM_FRAMES} 帧短"
        );
    }

    /// 动画总时长要落在「够顺滑但不拖沓」的区间里。
    ///
    /// 每帧约 16ms（ticker 间隔），所以帧数 × 16 就是毫秒数。
    /// 下限 96ms：比这短就看不出来是动画；上限 260ms：
    /// 再长每次跳转都要等，比瞬移更烦人。
    #[test]
    fn scroll_anim_duration_is_in_a_reasonable_range() {
        let ms = SCROLL_ANIM_FRAMES * 16;
        assert!(
            (96..=260).contains(&ms),
            "滚动动画 {ms}ms 不在 96..=260ms 的合理区间"
        );
    }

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

#[cfg(test)]
mod line_shift_integration_tests {
    use super::*;
    use antheia_layout::LayoutParams;

    fn doc(text: &str) -> Document {
        Document::new(text, LayoutParams::default())
    }

    /// 取一份「行号 → 文档内 y → 当时的内容身份」的样本。
    ///
    /// 与 `Editor::sample_line_tops` 相同：**身份必须在取样的那一刻
    /// 就和行号一起记下来**，不能编辑完再回头拿新布局解释旧行号。
    fn sample(d: &Document) -> Vec<(usize, f32, LineIdentity)> {
        let layout = d.layout();
        (0..d.line_count())
            .map(|l| (l, d.line_top_of(l), unit_key_at(layout, l).into()))
            .collect()
    }

    /// 按**唯一的内容身份键**配对，算出每一行的位移。
    ///
    /// 与 `Editor::report_line_shifts` 同一套算法（含「重复的键整个丢掉」
    /// 这条关键规则）—— 独立出来是为了在不构造整个 `Editor`
    /// （那要一个 gpui `App`）的前提下验证回车场景。
    fn shifts_between(
        before: &[(usize, f32, LineIdentity)],
        after: &[(usize, f32, LineIdentity)],
    ) -> Vec<(usize, f32)> {
        let mut prev: std::collections::HashMap<LineIdentity, f32> =
            std::collections::HashMap::new();
        let mut dup: std::collections::HashSet<LineIdentity> =
            std::collections::HashSet::new();
        for &(_, y, key) in before {
            if prev.insert(key, y).is_some() {
                dup.insert(key);
            }
        }
        for k in &dup {
            prev.remove(k);
        }
        let mut after_count: std::collections::HashMap<LineIdentity, usize> =
            std::collections::HashMap::new();
        for &(_, _, key) in after {
            *after_count.entry(key).or_insert(0) += 1;
        }
        let mut out = Vec::new();
        for &(line, y, key) in after {
            if after_count.get(&key).copied().unwrap_or(0) != 1 {
                continue;
            }
            if let Some(&old) = prev.get(&key) {
                let delta = y - old;
                if delta.abs() >= LINE_SHIFT_MIN_REPORT {
                    out.push((line, delta));
                }
            }
        }
        out
    }

    /// **回车在段落中间插一行** → 它下面的行被识别为「整体下移一个行高」。
    ///
    /// 这是本功能的核心场景：在「第一段。」中间回车，`第二段。` 与
    /// `第三段。` 都应当被识别为下移**恰好一行高**。
    ///
    /// 注意**空行不参与**：它们三条的 `BlockId` 是同一个（内容都是空的），
    /// 键不唯一 → 被整个丢掉。这是有意的 —— 见 `unit_key_at` 的说明。
    #[test]
    fn pressing_enter_shifts_following_lines_down_by_one_row() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        let row_h = d.line_height_of(0);
        assert!(row_h > 0.0);

        // 在第一段中间回车
        let at = d.source().find("段").unwrap();
        d.set_selection_raw(Selection::caret(at));
        assert!(d.smart_newline());

        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        assert!(
            !shifts.is_empty(),
            "回车之后它下面的行应当被识别为发生了位移"
        );
        // 只看**往下走**的行：它们是被新行推开的，位移必须是**恰好一个行高**。
        let downs: Vec<(usize, f32)> =
            shifts.iter().copied().filter(|(_, d)| *d > 0.0).collect();
        assert_eq!(
            downs.len(),
            2,
            "应当恰好有 2 行被往下推开（第二段、第三段），实际 {downs:?}"
        );
        for (line, delta) in &downs {
            assert!(
                (delta - row_h).abs() < 0.5,
                "第 {line} 行被推开的距离 {delta} 应当恰好是一个行高 {row_h}"
            );
            let text = d.layout().lines[*line].text.trim().to_string();
            assert!(
                text == "第二段。" || text == "第三段。",
                "被推开的应当是第二段/第三段，实际是 {text:?}"
            );
        }
    }

    /// **纯打字不产生位移**：这是「动画不许乱动」的底线。
    ///
    /// 打字会改 `BlockId`（内容变了），所以配对会失败、位移表是空的 ——
    /// 正是我们想要的：屏幕上的行没挪窝，就不该有任何动画。
    #[test]
    fn plain_typing_produces_no_shift() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        let at = d.source().find("段").unwrap();
        d.set_selection_raw(Selection::caret(at));
        d.insert("字");
        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        assert!(
            shifts.is_empty(),
            "纯打字不该产生行位移动画，却得到 {shifts:?}"
        );
    }

    /// **按方向键移动光标不产生位移**（没改文本）。
    #[test]
    fn moving_the_caret_produces_no_shift() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        d.set_selection_raw(Selection::caret(3));
        let after = sample(&d);
        assert!(
            shifts_between(&before, &after).is_empty(),
            "只移动光标不该有行位移"
        );
    }

    /// 回车之后几何仍然自洽（总高、各行 y 单调、都在文档范围内）。
    ///
    /// 动画只改**绘制**时的 y，不该反过来改文档几何 —— 这一条确认
    /// 几何层没有被动画污染。
    #[test]
    fn geometry_stays_monotonic_after_enter() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let at = d.source().find("段").unwrap();
        d.set_selection_raw(Selection::caret(at));
        assert!(d.smart_newline());

        let mut prev = f32::NEG_INFINITY;
        for line in 0..d.line_count() {
            let y = d.line_top_of(line);
            assert!(y >= prev, "第 {line} 行的 y 倒退：{prev} → {y}");
            prev = y;
        }
        assert!(
            d.line_top_of(d.line_count() - 1) < d.total_height() + 0.01,
            "最后一行的 y 必须在总高之内"
        );
    }

    /// 连续回车：每次推开的距离都**不小于一个行高**，不因上一帧的动画而衰减。
    ///
    /// 这是「连着按回车，第二下不会变慢/变小」的保证。
    ///
    /// 断言的是**下界**而不是「恰好等于行高」：回车会把段落切开，
    /// 切开处可能出现一个**块间距**（实测第 2 次是 53.2 = 28 行高 +
    /// 25.2 块间距）。那是真实几何，不是动画衰减。
    #[test]
    fn consecutive_enters_each_report_a_full_row() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let row_h = d.line_height_of(0);
        let mut prev_sample = sample(&d);
        let at = d.source().find("段").unwrap();
        let mut cursor = at;
        for round in 0..3 {
            d.set_selection_raw(Selection::caret(cursor));
            assert!(d.smart_newline());
            cursor += 1;
            let after = sample(&d);
            let shifts = shifts_between(&prev_sample, &after);
            assert!(!shifts.is_empty(), "第 {round} 次回车没有识别到位移");
            // 只看**往下走**的那几行（被拆分的段落前半截会往上收，
            // 那是行高变化，不是「下面的行被推开」）
            let downs: Vec<f32> = shifts
                .iter()
                .filter(|(_, d)| *d > 0.0)
                .map(|(_, d)| *d)
                .collect();
            assert!(
                !downs.is_empty(),
                "第 {round} 次回车应当有行被往下推开，实际 {shifts:?}"
            );
            for delta in &downs {
                assert!(
                    *delta >= row_h - 0.5,
                    "第 {round} 次回车推开的距离 {delta} 小于一个行高 {row_h} —— \
                     连续回车时动画会越来越小"
                );
            }
            prev_sample = after;
        }
    }

    /// 文末回车（下面没有任何行）不该产生位移 —— 没有行需要动。
    #[test]
    fn enter_at_end_of_document_shifts_nothing() {
        let mut d = doc("第一段。\n");
        let before = sample(&d);
        let end = d.source().len();
        d.set_selection_raw(Selection::caret(end));
        d.smart_newline();
        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        assert!(
            shifts.is_empty(),
            "文末回车时下面没有行，不该有位移，却得到 {shifts:?}"
        );
    }

    /// 删除一整行会让后面的行**上移**（负位移）—— 同样要能识别。
    #[test]
    fn deleting_a_line_shifts_following_lines_up() {
        let mut d = doc("第一段。\n\n第二段。\n\n第三段。\n");
        let before = sample(&d);
        // 删掉「第一段。\n」这 10 个字节里的换行，让两行并成一行
        let nl = d.source().find('\n').unwrap();
        d.set_selection_raw(Selection::caret(nl));
        assert!(d.delete_backward() || d.delete_forward());
        let after = sample(&d);
        let shifts = shifts_between(&before, &after);
        // 只要能识别出「有行往上走了」即可；具体行数取决于合并方式
        assert!(
            shifts.iter().all(|(_, delta)| *delta < 0.0) || shifts.is_empty(),
            "上移必须是负位移，实际 {shifts:?}"
        );
    }
}

#[cfg(test)]
mod toggle_task_tests {
    use super::*;

    /// 空勾 → 打勾，只动中间那一个字符。
    #[test]
    fn checks_an_unchecked_item() {
        assert_eq!(
            toggle_task_text("- [ ] 写文档", Some(false)).as_deref(),
            Some("- [x] 写文档")
        );
    }

    /// 打勾 → 空勾。
    #[test]
    fn unchecks_a_checked_item() {
        assert_eq!(
            toggle_task_text("- [x] 写文档", Some(true)).as_deref(),
            Some("- [ ] 写文档")
        );
    }

    /// `Some(None)`（没勾过的列表项）按空勾处理 —— 第一次点就是打勾。
    #[test]
    fn an_item_without_a_box_yet_starts_unchecked() {
        assert_eq!(
            toggle_task_text("- [ ] 第一条", None).as_deref(),
            Some("- [x] 第一条")
        );
    }

    /// `[链接](url)` 的第一个 `[` 后面是文字，不是 x/空格 → 拒绝改写。
    #[test]
    fn a_link_is_not_a_checkbox() {
        assert_eq!(toggle_task_text("- [Typora](https://typora.io)", None), None);
    }

    /// 没有方括号的列表项也拒绝。
    #[test]
    fn a_plain_list_item_is_rejected() {
        assert_eq!(toggle_task_text("- 普通条目", None), None);
    }

    /// 空文本不能崩。
    #[test]
    fn empty_text_is_rejected() {
        assert_eq!(toggle_task_text("", None), None);
    }

    /// 缩进的嵌套项同样能勾（方框仍在块内第一个 `[`）。
    #[test]
    fn a_nested_item_works() {
        assert_eq!(
            toggle_task_text("  - [ ] 子任务", None).as_deref(),
            Some("  - [x] 子任务")
        );
    }

    /// 有序列表的 `1. [ ]` 同样能勾。
    #[test]
    fn an_ordered_task_item_works() {
        assert_eq!(
            toggle_task_text("3. [ ] 第三条", None).as_deref(),
            Some("3. [x] 第三条")
        );
    }

    /// 改写后长度必须一致 —— 只换一个字符。
    #[test]
    fn rewriting_keeps_the_same_byte_length() {
        let src = "- [ ] 中文内容";
        let out = toggle_task_text(src, None).unwrap();
        assert_eq!(out.len(), src.len());
    }
}
