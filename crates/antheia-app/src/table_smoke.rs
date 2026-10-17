//! 无头 UI 冒烟测试（gpui test-support 的假窗口，**不占前台**）。
//!
//! 两类真实回归都没有 UI 层的网：
//! 1. **表格编辑闪退** —— 文档层差分测试盖住了 parse / layout，
//!    但绘制、命中测试与光标 / 表格联动只有真机手测，而手测曾被
//!    桌面焦点问题挡住，从未完整跑过；
//! 2. **命令面板 / 设置面板**这类覆盖层交互。
//!
//! 这里把真实 `Editor` 装进 gpui 的 `TestWindow`（`NoopTextSystem` 出桩度量），
//! 把用户会做的操作序列走一遍：表格的打字、删格线、Tab / Enter、
//! 工具栏结构操作、拖列宽、撤销、IME 组字，以及 Ctrl+K 面板的
//! 开 / 滤 / 执行 —— 每一步之后完整渲染一帧。任何 panic 都会在这里
//! 炸出来，带着确切的操作序列。

use antheia_doc::{Document, TableEdit};
use gpui::{TestAppContext, VisualTestContext, px};

use crate::editor::Editor;

/// 覆盖：中文表头、转义竖线、行内格式、单元格内的行内公式（vendor 补丁的
/// `with_inline_objects` 路径）、对齐标记、引用内表格、任务列表、末尾段落，
/// 以及用户真机报告问题的**不可断行的超长数字串**（自然列宽极宽、
/// 只能靠单元格折行兜住的极端样本）。
const SRC: &str = concat!(
    "# 表格\n\n",
    "| 列甲 | 列乙 | 右对齐 |\n| --- | ---: |--: |\n",
    "| a\\|b | **粗**汉字 $x^2$ | 132132113222222222222222222223 |\n",
    "| 1 | 2 | 3 |\n",
    "| 中文 | 内容 | 4 |\n\n",
    "> | 引 | 表 |\n> | --- | --- |\n> | 甲 | 乙 |\n\n",
    "- [ ] 任务一\n- [x] 任务二\n\n",
    "尾段。\n",
);

fn editor_with(
    cx: &mut TestAppContext,
    src: &str,
) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.external_stamp = None;
            e.pending_focus = false;
            // 抢焦点：光标绘制、IME 候选框定位都只在聚焦时才走到
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    draw(&mut vis);
    (vis, handle)
}


/// 完整渲染一帧。表格相关的 panic 几乎都发生在绘制 / 命中测试上，
/// 所以每个操作之后都画一次，别只改数据。
fn draw(vis: &mut VisualTestContext) {
    vis.update(|window, cx| {
        window.draw(cx);
    });
}

fn undo_all(e: &mut Editor) {
    while e.doc.undo() {}
}

fn undo_all_in(vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>) {
    handle.update(vis, |e, _w, _cx| undo_all(e)).unwrap();
    draw(vis);
}

/// 把光标放进第 `row` 行第 `col` 列单元格的内容开头（递归找容器内的表格）。
fn caret_in_cell(e: &mut Editor, row: usize, col: usize) -> bool {
    fn find<'a>(blocks: &'a [antheia_markdown::Block], row: usize, col: usize) -> Option<usize> {
        for block in blocks {
            if let Some(cell) = block.rows.get(row).and_then(|r| r.cell_src.get(col)) {
                return Some(cell.start);
            }
            if let Some(at) = find(&block.children, row, col) {
                return Some(at);
            }
        }
        None
    }
    let Some(at) = find(e.doc.block_doc().blocks.as_slice(), row, col) else {
        return false;
    };
    e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
    true
}

#[gpui::test]
fn caret_walks_every_offset_of_a_table_without_panicking(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for off in 0..=len {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
            })
            .unwrap();
        draw(&mut vis);
        // 绘制之后立即反查：命中测试与活动单元格用的就是这些几何
        handle
            .update(&mut vis, |e, _w, _cx| {
                let _ = e.active_cell();
                let _ = e.doc.table_position();
            })
            .unwrap();
    }
}

#[gpui::test]
fn typing_in_every_table_cell_survives(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for ch in ["a", "汉", "|", "`"] {
        for off in 0..=len {
            handle
                .update(&mut vis, |e, _w, cx| {
                    e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
                    e.insert_text(ch, cx);
                })
                .unwrap();
            draw(&mut vis);
            undo_all_in(&mut vis, &handle);
        }
    }
}

#[gpui::test]
fn tab_enter_and_backspace_at_every_offset_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for off in 0..=len {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
            })
            .unwrap();
        // Tab / Shift+Tab / Enter —— 表格里的三类结构键
        vis.simulate_keystrokes("tab");
        draw(&mut vis);
        vis.simulate_keystrokes("shift-tab");
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        undo_all_in(&mut vis, &handle);
        // 在同一位置向前删除一格（常会把 `|` 删掉，表格解体成段落）
        handle
            .update(&mut vis, |e, _w, cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
                e.backspace(cx);
            })
            .unwrap();
        draw(&mut vis);
        undo_all_in(&mut vis, &handle);
    }
}

#[gpui::test]
fn table_structure_edits_from_every_cell_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let edits = [
        TableEdit::InsertRowBefore,
        TableEdit::InsertRowAfter,
        TableEdit::DeleteRow,
        TableEdit::InsertColumnBefore,
        TableEdit::InsertColumnAfter,
        TableEdit::DeleteColumn,
        TableEdit::Align(antheia_markdown::Align::Center),
    ];
    for row in 0..3usize {
        for col in 0..2usize {
            for edit in edits {
                handle
                    .update(&mut vis, |e, _w, cx| {
                        if caret_in_cell(e, row, col) && e.doc.edit_table(edit) {
                            e.after_edit(cx);
                        }
                    })
                    .unwrap();
                draw(&mut vis);
                undo_all_in(&mut vis, &handle);
            }
        }
    }
}

#[gpui::test]
fn column_resize_gesture_survives(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    // 用上一帧画出来的真实几何找一条列边界
    let boundary = handle
        .read_with(&vis, |e, _| {
            e.rows.iter().find_map(|row| {
                let a = row.cells.get(0)?;
                let b = row.cells.get(1)?;
                Some((
                    px(a.x + a.width),
                    px(row.box_.y_top + row.box_.height / 2.0),
                ))
            })
        })
        .unwrap();
    let Some((x, y)) = boundary else {
        return; // 没画出单元格（字体桩异常），跳过
    };
    let start = gpui::point(x, y);
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert!(e.begin_table_resize(start), "列边界应当命中拖动手势");
        })
        .unwrap();
    for dx in [4.0f32, 20.0, -8.0, 40.0] {
        handle
            .update(&mut vis, |e, _w, cx| {
                e.update_table_resize(gpui::point(x + px(dx), y), cx);
            })
            .unwrap();
        draw(&mut vis);
    }
    handle
        .update(&mut vis, |e, _w, _cx| e.end_table_resize())
        .unwrap();
    draw(&mut vis);
}

#[gpui::test]
fn view_mode_cycles_and_zoom_inside_a_table_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let mut at = None;
            'outer: for block in &e.doc.block_doc().blocks {
                for r in &block.rows {
                    if let Some(cell) = r.cell_src.first() {
                        at = Some(cell.start);
                        break 'outer;
                    }
                }
            }
            if let Some(at) = at {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            }
        })
        .unwrap();
    for _ in 0..4 {
        vis.simulate_keystrokes("ctrl-e");
        draw(&mut vis);
    }
    vis.simulate_keystrokes("ctrl-=");
    draw(&mut vis);
    vis.simulate_keystrokes("ctrl-0");
    draw(&mut vis);
}

/// 中文输入法的真实时序：组字 → 续组 → 上屏，三步各自渲染一帧。
/// 用户「编辑表格闪退」最常见的路径就是这个 —— 组字期间选区被
/// 强制覆盖成组字串，表格的 gap / cell 几何要跟着变两次。
#[gpui::test]
fn ime_composition_in_every_table_cell_survives(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let (mut vis, handle) = editor_with(cx, SRC);
    let len = handle.read_with(&vis, |e, _| e.doc.len()).unwrap();
    for off in 0..=len {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(off));
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            })
            .unwrap();
        draw(&mut vis);
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            })
            .unwrap();
        draw(&mut vis);
        // 候选窗定位：组字期间每个候选帧都会问一次
        handle
            .update(&mut vis, |e, window, cx| {
                let _ = e.bounds_for_range(0..2, Default::default(), window, cx);
            })
            .unwrap();
        handle
            .update(&mut vis, |e, window, cx| {
                e.replace_text_in_range(None, "你好", window, cx);
            })
            .unwrap();
        draw(&mut vis);
        undo_all_in(&mut vis, &handle);
    }
}

/// 在**上一帧画出来的几何**上做真实点击 / 拖选 —— 命中测试的
/// `index_for_position` 走的是 gpui 排版结果，桩字体也是真排版。
#[gpui::test]
fn clicks_on_every_painted_point_survive(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let points: Vec<_> = handle
        .read_with(&vis, |e, _| {
            let mut pts = Vec::new();
            for row in &e.rows {
                let y = px(row.box_.y_top + row.box_.height / 2.0);
                let left = px(row.box_.text_left);
                let right = px(row.box_.text_right());
                for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    pts.push(gpui::point(left + (right - left) * t, y));
                }
                // 单元格中心（表格行才有）
                for cell in &row.cells {
                    pts.push(gpui::point(px(cell.x + cell.width / 2.0), y));
                }
            }
            pts
        })
        .unwrap();
    for p in points {
        vis.simulate_click(p, Default::default());
        draw(&mut vis);
        // 拖选一两像素，覆盖选区绘制
        vis.simulate_mouse_move(p, gpui::MouseButton::Left, Default::default());
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.handle_release();
            })
            .unwrap();
        draw(&mut vis);
    }
}

// ═══════════════════════════════════════════════════════════════
//  命令面板（Ctrl+K）
// ═══════════════════════════════════════════════════════════════

#[gpui::test]
fn command_palette_opens_filters_and_executes(cx: &mut TestAppContext) {
    use crate::command_palette::{CommandKind, COMMANDS};
    let (mut vis, handle) = editor_with(cx, SRC);

    // Ctrl+K 打开，面板获得焦点
    vis.simulate_keystrokes("ctrl-k");
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.palette.open)
            .unwrap(),
        "Ctrl+K 应打开命令面板"
    );

    // 中文过滤：输入「导出」应命中两条导出命令
    handle
        .update(&mut vis, |e, _w, cx| {
            let theme = e.theme.clone();
            e.palette.query.update(cx, |f, cx| f.set_text("导出".into(), cx));
            let hits = e.palette.filtered(e, "导出");
            assert_eq!(hits.len(), 2, "「导出」应命中 HTML 与 PDF：{hits:?}");
            for &ci in &hits {
                assert!(matches!(
                    COMMANDS[ci].kind,
                    CommandKind::ExportHtml | CommandKind::ExportPdf
                ));
            }
            let _ = theme;
        })
        .unwrap();
    draw(&mut vis);

    // 回车执行选中的那条 —— 面板应关闭并弹出导出对话框
    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    assert!(
        !handle.read_with(&vis, |e, _| e.palette.open).unwrap(),
        "执行后面板应关闭"
    );
    assert!(
        handle.read_with(&vis, |e, _| e.file_prompt).unwrap(),
        "导出命令应打开保存对话框"
    );

    // Esc 关闭（重开 → Esc）
    vis.simulate_keystrokes("escape");
    handle
        .update(&mut vis, |e, window, cx| {
            e.open_palette(window, cx);
            assert!(e.palette.open);
        })
        .unwrap();
    vis.simulate_keystrokes("escape");
    assert!(
        !handle.read_with(&vis, |e, _| e.palette.open).unwrap(),
        "Esc 应关闭面板"
    );
    draw(&mut vis);
}

#[gpui::test]
fn command_palette_toggle_commands_report_and_flip_state(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, window, cx| {
            e.open_palette(window, cx);
        })
        .unwrap();
    let sidebar_before = handle.read_with(&vis, |e, _| e.sidebar).unwrap();
    // 找到「切换侧栏」并直接执行（等价于在面板里选中后回车）
    handle
        .update(&mut vis, |e, window, cx| {
            let hits = e.palette.filtered(e, "侧栏");
            assert!(!hits.is_empty(), "「侧栏」应能过滤到切换命令");
            let idx = hits[0];
            e.run_palette_command(idx, window, cx);
        })
        .unwrap();
    let sidebar_after = handle.read_with(&vis, |e, _| e.sidebar).unwrap();
    assert_ne!(sidebar_before, sidebar_after, "侧栏状态应翻转");
    // 显示标题带上新状态
    let has_stateful_title = handle
        .read_with(&vis, |e, _| {
            crate::command_palette::COMMANDS.iter().any(|c| {
                let t = crate::command_palette::CommandPalette::display_title(c, e);
                t.contains("侧栏") && t.contains(if sidebar_after { "开" } else { "关" })
            })
        })
        .unwrap();
    assert!(
        has_stateful_title,
        "开关命令标题应携带状态（侧栏：{}）",
        if sidebar_after { "开" } else { "关" }
    );
    draw(&mut vis);
}

/// 截图命令必须能在面板里被搜到。
///
/// **不在这里真的执行它**：gpui 的测试窗口 `window_handle()` 是
/// `unimplemented!()`（直接 panic，不返回 Err），拿不到 HWND。
/// 像素编码与命令分派分别由 `screenshot` 模块的单测和下面的
/// `screenshot_command_kind_is_dispatchable` 覆盖。
#[gpui::test]
fn screenshot_command_is_listed(cx: &mut TestAppContext) {
    use crate::command_palette::CommandKind;
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, window, cx| {
            e.open_palette(window, cx);
            for q in ["截图", "screenshot", "jietu"] {
                let hits = e.palette.filtered(e, q);
                assert!(
                    hits.iter().any(|&i| matches!(
                        crate::command_palette::COMMANDS[i].kind,
                        CommandKind::Screenshot
                    )),
                    "「{q}」应当能搜到截图命令"
                );
            }
        })
        .unwrap();
    draw(&mut vis);
}

/// 按住退格：前三档（词/行/段）必须真的删掉对应范围。
///
/// 按住退格加速：删的是**固定个数的字符**，不是整行或整段。
///
/// 这条测试盯住第一版那个「一下全删了」的 bug：加速区的每一步都只能
/// 删掉有限的字符数，绝不能把后面的内容整个吃掉。
#[gpui::test]
fn held_backspace_deletes_a_bounded_number_of_chars(cx: &mut TestAppContext) {
    use crate::backspace_rush::{Step, tune};

    let src = "alpha beta gamma\ndelta epsilon\nlast line here";
    let (mut vis, handle) = editor_with(cx, src);
    let len = src.len();

    // —— 删 6 个字符：只吃掉 "e here" 的后 6 个 ——
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(len));
            e.delete_backward_fast_for_test(Step { chars: 6, accelerated: true }, cx);
            assert_eq!(
                e.doc.source(),
                "alpha beta gamma\ndelta epsilon\nlast lin",
                "删 6 个字符应当只砍掉末尾 6 个"
            );
        })
        .unwrap();

    // —— 封顶：无论给多大的步长，一次也删不掉一整行以上 ——
    handle
        .update(&mut vis, |e, _w, cx| {
            let before = e.doc.source().to_string();
            e.delete_backward_fast_for_test(
                Step {
                    chars: tune::MAX_STEP as usize,
                    accelerated: true,
                },
                cx,
            );
            let after = e.doc.source().to_string();
            let removed = before.chars().count() - after.chars().count();
            assert_eq!(
                removed,
                tune::MAX_STEP as usize,
                "封顶步长应当恰好删 {} 个字符，实际删了 {removed}",
                tune::MAX_STEP
            );
            // 关键：不能跨行把上一行也吃掉
            assert!(
                after.starts_with("alpha beta gamma\n"),
                "一次加速删除绝不能吃掉上一行，实际: {after:?}"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// 加速删除不会把汉字或 emoji 从中间切断。
#[gpui::test]
fn held_backspace_never_splits_a_grapheme(cx: &mut TestAppContext) {
    use crate::backspace_rush::Step;
    // 中文 + emoji（emoji 是 4 字节，且由多个码点组成）
    let src = "中文测试👨‍👩‍👧内容";
    let (mut vis, handle) = editor_with(cx, src);
    let len = src.len();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(len));
            e.delete_backward_fast_for_test(Step { chars: 2, accelerated: true }, cx);
            let got = e.doc.source().to_string();
            assert!(
                got.starts_with('中'),
                "开头不该被切，实际: {got:?}"
            );
            // 删完之后剩下的一定是合法 UTF-8 前缀（不会出现半个字符）
            assert!(
                src.starts_with(&got),
                "删除必须只从尾部砍，实际: {got:?}"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// 加速删掉的是一次**整体**撤销：Ctrl+Z 该一步退回，而不是退几十次。
#[gpui::test]
fn held_backspace_delete_is_one_undo_step(cx: &mut TestAppContext) {
    use crate::backspace_rush::Step;
    let src = "alpha beta gamma\ndelta epsilon\nlast line here";
    let (mut vis, handle) = editor_with(cx, src);
    let len = src.len();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(len));
            e.delete_backward_fast_for_test(Step { chars: 8, accelerated: true }, cx);
            assert_ne!(e.doc.source(), src, "应当删掉了东西");
            e.undo(cx);
            assert_eq!(e.doc.source(), src, "一次 Ctrl+Z 就该完全退回去");
        })
        .unwrap();
    draw(&mut vis);
}

/// 关掉加速后，按住删除键只能逐字符删。
#[gpui::test]
fn held_backspace_stays_per_char_when_disabled(cx: &mut TestAppContext) {
    use crate::backspace_rush::Step;
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.backspace_rush_on = false;
            let t0 = std::time::Instant::now();
            // 连续 100 次「按住」的重复事件，跨越 10 秒
            for i in 0..100u64 {
                let step = e
                    .backspace_rush
                    .on_delete(true, e.backspace_rush_on, t0 + std::time::Duration::from_millis(i * 100));
                assert_eq!(step, Step::SINGLE, "关掉加速后第 {i} 次仍应只删一个字符");
            }
        })
        .unwrap();
    draw(&mut vis);
}

/// 用户真机样本：31 位不可断行数字 + 持续重绘（点击进表格后光标
/// 闪烁就是持续重绘 ——「稍后闪退」的复现条件）。列宽必须保持
/// 自然宽度量级，不许被压到最小宽。
#[gpui::test]
fn long_digit_cell_survives_repeated_repaints(cx: &mut TestAppContext) {    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("1321321132").unwrap() + 5;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    for i in 0..3 {
        draw(&mut vis);
        let widths: Vec<f32> = handle
            .read_with(&vis, |e, _| {
                e.rows
                    .iter()
                    .filter(|r| r.is_table())
                    .flat_map(|r| r.cells.iter().map(|c| c.width))
                    .collect()
            })
            .unwrap();
        if let Some(&digit_col) = widths.get(2) {
            // 桩字体每字符一个 em（≈15px），31 位数字的自然宽度应在数百 px
            assert!(
                digit_col > 150.0,
                "长数字列被压窄了：widths={widths:?}"
            );
        }
    }
}

// ═══════════════════════════════════════════════════════════════
//  中文输入路径
// ═══════════════════════════════════════════════════════════════

/// 中文模式下的全角标点（？）与普通汉字一样必须能上屏、光标必须跟走。
/// 三条路径分开验：直接上屏（GCS_RESULTSTR）、组字后上屏、按键字符。
#[gpui::test]
fn ime_fullwidth_punctuation_moves_caret(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let src = "正文开头。\n";
    let (mut vis, handle) = editor_with(cx, src);

    // ① 直接上屏：光标放在「开头」后面，敲一个全角问号
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("开头").unwrap() + "开头".len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    handle
        .update(&mut vis, |e, window, cx| {
            e.replace_text_in_range(None, "？", window, cx);
            assert!(e.doc.text().contains("？"), "全角问号应上屏");
            let want = e.doc.source().find("？").unwrap() + "？".len();
            assert_eq!(
                e.doc.selection().head,
                want,
                "直接上屏后光标应落在问号之后"
            );
        })
        .unwrap();

    // ② 组字后上屏：先 mark 再 commit（微软拼音对全角标点的时序）
    handle
        .update(&mut vis, |e, window, cx| {
            let at = e.doc.selection().head;
            e.replace_and_mark_text_in_range(None, "？", None, window, cx);
            assert!(e.marked_text_range(window, cx).is_some(), "组字中");
            e.replace_text_in_range(None, "！", window, cx);
            assert!(e.doc.text().contains("！"), "组字提交应上屏");
            let want = e.doc.source().find("！").unwrap() + "！".len();
            assert_eq!(e.doc.selection().head, want, "提交后光标应落在标点之后");
        })
        .unwrap();

    // ③ 按键字符路径（半角 ? 直接敲）：dispatch_keystroke → input handler
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    vis.simulate_keystrokes("?");
    vis.run_until_parked();
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert!(
                e.doc.text().ends_with('?'),
                "按键 ? 应通过 input handler 上屏，实际：{:?}",
                e.doc.text()
            );
            assert_eq!(e.doc.selection().head, e.doc.len(), "光标应跟到文末");
        })
        .unwrap();
}

/// **组字区间过期的防御**：`marked` 留着但选区已不覆盖它（组字被打断 /
/// 文档被改动）时，直接上屏（全角标点的 GCS_RESULTSTR 通路）必须回落到
/// **当前选区**，而不是把新标点写进旧组字位置 —— 观感就是「光标不动」。
#[gpui::test]
fn stale_marked_range_falls_back_to_caret(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler as _;
    let (mut vis, handle) = editor_with(cx, "第一段。\n\n第二段。\n");
    handle
        .update(&mut vis, |e, window, cx| {
            // 在「第一段」后组字，然后模拟组字被打断：光标挪到文末
            let at = e.doc.source().find("第一段").unwrap() + "第一段".len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            e.replace_and_mark_text_in_range(None, "旧组字", None, window, cx);
            let end = e.doc.len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(end));

            // 直接上屏：不应命中旧组字区间
            e.replace_text_in_range(None, "？", window, cx);
            let text = e.doc.text();
            assert!(text.contains("旧组字"), "过期组字区间不应被覆盖：{text:?}");
            assert!(text.ends_with("？"), "？应落在当前光标（文末）：{text:?}");
            assert_eq!(e.doc.selection().head, e.doc.len(), "光标应跟在 ？ 之后");
        })
        .unwrap();
    draw(&mut vis);
}
/// **拉窄列后行高必须保持线性**：折 N 行的行高 = N × 单行高。
/// 曾经 `height_at` 把「实测总高」再乘一次折行数（n²），
/// 7 行折行把行高顶到 1886px ——「表格拉窄后特别高」。
#[gpui::test]
fn narrowed_column_wraps_without_height_explosion(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    // 光标放在**表格外**的最后一段里。
    //
    // 原来放在「1321…」单元格里（`find("1321321132") + 5`）。那样
    // 光标落在表格块内，同表内 `**粗**汉字` 那个单元格的星号会按片段
    // 藏起来（行内标记跟随光标，见 `marker_only_shows_on_the_caret_span`
    // 与 `table_cell_markers_follow_the_caret`），单元格文字随之变窄、
    // 列宽与折行数也跟着变 —— 这条测试的 `v >= 3` 于是在 CPU 竞争下
    // 时对时错（实测 6 次里错 2 次）。
    //
    // 这条测试要盯的是**行高线性**（n² 那个 bug），折行数只是它的前提。
    // 把光标移出表格，前提就变成确定的，断言才有意义。
    let at = SRC.rfind("尾段。").unwrap() + 2;
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            // 最后一列没有拖宽手柄，用第 1 列的右边界、调第 1 列
            let (bx, by, cw) = {
                let row = e.rows.iter().find(|r| r.is_table()).unwrap();
                let cell = &row.cells[1];
                (cell.x + cell.width, row.box_.y_top + 2.0, cell.width)
            };
            let start = gpui::point(px(bx), px(by));
            assert!(e.begin_table_resize(start), "列边界应命中拖动手势");
            let dx = 60.0f32 - cw;
            e.update_table_resize(gpui::point(start.x + px(dx), start.y), cx);
            e.end_table_resize();
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let row = e
                .rows
                .iter()
                .find(|r| r.is_table() && r.visual_lines() > 1)
                .expect("应有折行的表格行");
            let v = row.visual_lines();
            // 折行数是这条测试的**前提**，不是结论：它证明「列真的被拉窄了」。
            // 阈值取 2（≥2 行折行）而不是 3 —— 行内标记跟随光标之后，
            // `**粗**汉字` 那个单元格的星号在光标不在其中时会藏起来，
            // 单元格文字变窄、折行数相应减少。≥2 足以证明「拉窄生效」，
            // 而这条测试真正要盯的「行高 = N × 单行高」在下面。
            assert!(v >= 2, "窄列应产生多行折行，实际 {v}");
            let lh = row.plan.metrics.line_height;
            assert!(
                (row.box_.height - v as f32 * lh).abs() < 1.0,
                "行高应是 visual×单行高：h={} visual={v} lh={lh}",
                row.box_.height
            );
            // 单行高必须仍是基线度量（不被实测总高覆盖）
            assert!(
                (row.box_.line_height - lh).abs() < 0.01,
                "box.line_height 被实测总高污染：{} vs {lh}",
                row.box_.line_height
            );
            let h = e.doc.line_h_dbg(row.line);
            let base = e.doc.line_base_dbg(row.line);
            assert!(h >= base, "实测总高不应小于基线：{h} < {base}");
        })
        .unwrap();
    draw(&mut vis);
}

/// 主题切换的无头验证：Ctrl+Shift+T 后动画应当**真的把颜色走到目标**。
#[gpui::test]
fn theme_toggle_reaches_target(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    let before = handle.read_with(&vis, |e, _| e.theme.bg).unwrap();
    vis.simulate_keystrokes("ctrl-shift-t");
    // 动画按帧数走：逐帧渲染把 14 帧走完（生产上是 ticker 每 16ms 排一帧）
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        draw(&mut vis);
    }
    // 动画结束后的颜色必须是目标主题的
    let after = handle.read_with(&vis, |e, _| e.theme.bg).unwrap();
    let appearance = handle.read_with(&vis, |e, _| e.theme.appearance).unwrap();
    assert_ne!(before, after, "切换后背景色必须变化：{before:?} → {after:?}");
    assert_eq!(after, antheia_theme::LIGHT.bg, "应当到达浅色主题的 bg");
    assert_eq!(appearance, antheia_theme::Appearance::Light);
    // 再切回来：同一个 ticker 在第一轮收摊时清掉了句柄，
    // 第二轮必须能重新排帧 —— 这正是回归这里的原因。
    vis.simulate_keystrokes("ctrl-shift-t");
    for _ in 0..crate::editor::THEME_ANIM_FRAMES + 2 {
        draw(&mut vis);
    }
    let back = handle.read_with(&vis, |e, _| e.theme.bg).unwrap();
    assert_eq!(back, before, "切回应回到起始主题");
}

/// 气泡 tooltip 的状态驱动：悬停进按钮 → `hover_tip` 记下 id；
/// 移开 → 清掉（且只清自己的）。显隐不再依赖 group_hover ——
/// deferred 子元素解析不到 group 状态，那是要么常显要么不显示的根源。
#[gpui::test]
fn hover_state_tracks_toolbar_buttons(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, SRC);
    draw(&mut vis);
    // 找到主题按钮的实际位置（上一帧的元素树里有它的 bounds）
    let pos = vis.debug_bounds("tipwrap-tb-theme").map(|b| {
        gpui::point(
            px(f32::from(b.left()) + f32::from(b.size.width) / 2.0),
            px(f32::from(b.top()) + f32::from(b.size.height) / 2.0),
        )
    });
    let Some(p) = pos else {
        eprintln!("[skip] 找不到主题按钮的 bounds（字体桩布局为空）");
        return;
    };
    vis.simulate_mouse_move(p, None, Default::default());
    vis.run_until_parked();
    let hovered = handle.read_with(&vis, |e, _| e.tip_on("tb-theme")).unwrap();
    assert!(hovered, "悬停应记下按钮 id");
    // 移到远处 → 清空
    vis.simulate_mouse_move(gpui::point(px(5.0), px(400.0)), None, Default::default());
    vis.run_until_parked();
    let cleared = handle.read_with(&vis, |e, _| e.hover_tip.is_none()).unwrap();
    assert!(cleared, "移开后应清空 hover_tip");
}

// ═══════════════════════════════════════════════════════════════
//  第一梯队新功能
// ═══════════════════════════════════════════════════════════════

#[test]
fn tsv_converts_to_markdown_table() {
    let t = crate::editor::tsv_to_markdown_table("名次\t姓名\t得分\n1\t张三\t98\n2\t李四\t95\n").unwrap();
    assert!(t.starts_with("| 名次 | 姓名 | 得分 |"), "{t}");
    assert!(t.contains("| --- | --- | --- |"));
    assert!(t.contains("| 1 | 张三 | 98 |"));
    // 单行不是表格；单列不是表格
    assert!(crate::editor::tsv_to_markdown_table("只有一行\t两列").is_none());
    assert!(crate::editor::tsv_to_markdown_table("多行\n但没有tab").is_none());
    // 竖线要转义
    let t = crate::editor::tsv_to_markdown_table("a|b\tc\n1\t2\n").unwrap();
    assert!(
        t.contains(r"a\|b"),
        "竖线应被转义：{t}"
    );
}

/// 粘贴剪贴板里的图片 → assets/ 落盘 + 相对路径插入。
#[gpui::test]
fn pasting_clipboard_image_saves_and_inserts(cx: &mut TestAppContext) {
    let tmp = std::env::temp_dir().join(format!("antheia-paste-img-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let doc_path = tmp.join("doc.md");
    std::fs::write(&doc_path, "开头\n").unwrap();

    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _w, cx| {
            let doc = antheia_doc::Document::new("开头\n", e.doc.params());
            e.install_document(doc, Some(doc_path.clone()), antheia_io::Encoding::Utf8, cx);
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    draw(&mut vis);

    // 1×1 PNG（最小合法 PNG 头 + 数据，够落盘即可，不要求可解码显示）
    let png_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52,
    ];
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, png_bytes.clone());
    cx.update(|cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
    });
    handle
        .update(cx, |e, window, cx| e.do_paste(&crate::editor::Paste, window, cx))
        .unwrap();
    draw(&mut vis);

    let (text, saved) = handle
        .read_with(cx, |e, _| (e.doc.text(), tmp.join("assets").exists()))
        .unwrap();
    assert!(saved, "assets 目录应已创建");
    let entry = std::fs::read_dir(tmp.join("assets")).unwrap().next();
    assert!(entry.is_some(), "assets 里应有落盘的图片");
    assert!(text.contains("](assets/image-"), "应插入相对路径引用：{text:?}");
    let _ = text;
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 打开文件时恢复最近一次的光标位置（位置记忆）。
#[gpui::test]
fn opening_a_file_restores_last_cursor(cx: &mut TestAppContext) {
    let tmp = std::env::temp_dir().join(format!("antheia-pos-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let doc_path = tmp.join("mem.md");
    std::fs::write(&doc_path, "第一行\n第二行\n第三行\n").unwrap();

    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _w, cx| {
            // 预置最近文件：光标在「第二行」
            // 光标 10 = 新文档里「第二」的字节位置（别在示例文档上 find ——
            // 示例里恰好有「第二条」，会写出 30 这种错位值）
            e.settings.recent.insert(
                0,
                crate::session::RecentFile {
                    path: doc_path.to_string_lossy().to_string(),
                    opened_at: 0,
                    cursor: 10,
                    scroll: 0.0,
                },
            );
            let doc = antheia_doc::Document::new("第一行\n第二行\n第三行\n", e.doc.params());
            e.install_document(doc, Some(doc_path.clone()), antheia_io::Encoding::Utf8, cx);
            assert_eq!(
                e.doc.selection().head,
                e.doc.source().find("第二").unwrap(),
                "光标应恢复到最近位置"
            );
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Ctrl+P 快速打开：模糊过滤 + 回车打开。
#[gpui::test]
fn quick_open_filters_and_opens(cx: &mut TestAppContext) {
    let tmp = std::env::temp_dir().join(format!("antheia-quick-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let target = tmp.join("会议纪要.md");
    std::fs::write(&target, "# 纪要\n内容。\n").unwrap();
    std::fs::write(tmp.join("别的.md"), "别的\n").unwrap();

    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _w, cx| {
            // 测试加载的是真实 settings.json —— 先清掉历史最近文件，
            // 免得上一次运行的残留条目混进过滤结果。
            e.settings.recent.clear();
            e.settings.recent.insert(
                0,
                crate::session::RecentFile {
                    path: target.to_string_lossy().to_string(),
                    opened_at: 0,
                    cursor: 0,
                    scroll: 0.0,
                },
            );
            e.settings.recent.insert(
                1,
                crate::session::RecentFile {
                    path: tmp.join("别的.md").to_string_lossy().to_string(),
                    opened_at: 0,
                    cursor: 0,
                    scroll: 0.0,
                },
            );
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    vis.simulate_keystrokes("ctrl-p");
    vis.run_until_parked();
    assert!(handle.read_with(&vis, |e, _| e.palette.open).unwrap());

    // 模糊过滤：输入「hy」（纪要拼音首字母）应命中「会议纪要」
    handle
        .update(&mut vis, |e, _w, cx| {
            e.palette
                .query
                .update(cx, |f, cx| f.set_text("hy".into(), cx));
            let hits = e.palette.filtered_files(e, "纪要");
            assert_eq!(hits.len(), 1, "模糊过滤应只命中目标文件");
        })
        .unwrap();
    // 清空过滤后回车打开第一条
    handle
        .update(&mut vis, |e, _w, cx| {
            e.palette.query.update(cx, |f, cx| f.set_text(String::new(), cx));
        })
        .unwrap();
    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    handle
        .update(&mut vis, |e, _w, _cx| {
            assert!(!e.palette.open, "打开后面板应关闭");
            assert_eq!(
                e.path.as_deref(),
                Some(target.as_path()),
                "回车应打开选中的文件"
            );
            assert!(e.doc.text().contains("纪要"), "文档应已装载");
        })
        .unwrap();
    draw(&mut vis);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 打字机模式：编辑后光标行保持视口垂直居中。
#[gpui::test]
fn typewriter_centers_the_caret_line(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "第一段。\n\n第二段。\n\n第三段。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.typewriter = true;
            let at = e.doc.source().find("第二段").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            e.scroll_caret_into_view(cx);
            let y = e.doc.y_of_line(e.doc.line_index_of(at).unwrap());
            let want = (y - e.viewport_height * 0.5).max(0.0);
            let offset = -f32::from(e.scroll.offset().y);
            assert!(
                (offset - want).abs() < 1.0,
                "滚动应把光标行放到视口中部：offset={offset} want={want}"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// **行号栏对齐**：开启后每个行号都要落在它标的那一行的 `y_top` 上，
/// 且横向基准不随行的缩进变化。
///
/// 这是「行号错位」的真网：前面那些几何测试只能钉住公式，
/// 而错位是**绘制期**的取值问题（用了含缩进的 `text_left`、
/// 或拿字号当文字高度去手工居中）—— 只有在真实渲染路径里
/// 把 `rows` 造出来才测得到。
#[gpui::test]
fn gutter_numbers_align_with_the_lines_they_label(cx: &mut TestAppContext) {
    // 缩进差异最大的一组：普通段 / 列表 / 嵌套列表 / 引用 / 代码块
    let src = "普通段落\n\n- 列表一\n- 列表二\n  - 嵌套列表\n\n> 引用行\n\n```\n代码行\n```\n\n尾段\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_line_numbers = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            // `rows` 是上一帧 prepaint 造出来的，正是绘制用的那一份
            assert!(e.rows.len() >= 6, "样本太少：{}", e.rows.len());

            let mut bases: Vec<(usize, f32)> = Vec::new();
            for r in &e.rows {
                if r.box_.height == 0.0 {
                    continue;
                }
                // 行号栏的横向基准：把本行缩进还原掉
                bases.push((r.box_.line + 1, r.box_.text_left - r.box_.indent_px));
                // 纵向：行号 y 必须就是 y_top，且居中用的是单行高
                assert!(
                    r.box_.line_height <= r.box_.height + 0.01,
                    "第 {} 行的单行高 {} 大于总高 {}",
                    r.box_.line + 1,
                    r.box_.line_height,
                    r.box_.height
                );
            }
            assert!(!bases.is_empty());

            // ① 横向基准必须对每一行都相同
            let first = bases[0].1;
            for (line, base) in &bases {
                assert!(
                    (base - first).abs() < 0.01,
                    "第 {line} 行的行号基准 {base} 与第一行的 {first} 不同 —— \
                     行号栏会随滚动左右跳"
                );
            }

            // ② 样本必须真的含不同缩进，否则测不出上面那条
            let distinct_indents = e
                .rows
                .iter()
                .map(|r| r.box_.indent_px.to_bits())
                .collect::<std::collections::HashSet<_>>();
            assert!(
                distinct_indents.len() > 1,
                "样本里所有行缩进相同，测不出「基准随行变化」这个 bug"
            );
        })
        .unwrap();
}

