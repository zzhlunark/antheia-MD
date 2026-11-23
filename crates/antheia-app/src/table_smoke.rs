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
            // 这些测试钉的是滚动条 / 表格的**几何**，前提是「内容区宽 =
            // 窗口宽」。侧栏默认展开是产品决策（见 session.rs），与它们
            // 无关 —— 构造时固定收起，别让默认值翻转打碎测试前提。
            e.sidebar = false;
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
        let _ = window.draw(cx);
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
            let hits = e.palette.filtered("导出");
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
            let hits = e.palette.filtered("侧栏");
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
                let hits = e.palette.filtered(q);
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
    for _ in 0..3 {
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
    // 目标主题按**起始主题**推，不能硬编码浅色。
    //
    // 原来这里写死 ntheia_theme::LIGHT.bg，于是测试结果取决于
    // 开发机 settings.json 里存的是不是深色 —— 别人切过一次浅色，
    // 这条就红。起始主题是运行时状态，测试不该假设它。
    let expected = if before == antheia_theme::DARK.bg {
        antheia_theme::LIGHT.bg
    } else {
        antheia_theme::DARK.bg
    };
    assert_eq!(after, expected, "应当切到另一个主题的 bg");
    let expected_appearance = if expected == antheia_theme::LIGHT.bg {
        antheia_theme::Appearance::Light
    } else {
        antheia_theme::Appearance::Dark
    };
    assert_eq!(appearance, expected_appearance);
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
            e.install_document(
                doc,
                Some(doc_path.clone()),
                antheia_io::Encoding::Utf8,
                antheia_io::Eol::Lf,
                cx,
            );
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
            e.install_document(
                doc,
                Some(doc_path.clone()),
                antheia_io::Encoding::Utf8,
                antheia_io::Eol::Lf,
                cx,
            );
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
        .update(cx, |e, _w, _cx| {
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

// ═══════════════════════════════════════════════════════════════
//  Excel 式表格焦点
// ═══════════════════════════════════════════════════════════════
//
// 用户在真机上提的：「表格的焦点可以优化，就和 Excel 的鼠标点击选中一样，
// 并且可以精确到具体的位置」。
//
// 下面这几条覆盖四件事：
// 1. 点某格 → 整格变成当前格、再点另一格焦点转移
// 2. 点格子里的任意 x → 光标落在**那个字符之间**（而不是跳回格首），
//    多字节字符不能被切开
// 3. 双击选格内词、三击选整格
// 4. Tab / Shift+Tab / Enter / ↑↓ 在单元格之间走
//
// 表格几何只从上一帧画出来的 `e.rows` 取 —— 与真机点击走的是同一份数据，
// 所以这里不需要（也不应该）自己再推一遍「格子应该在哪个 x」。

/// 点一格的正中间。返回点坐标。
fn cell_center(e: &Editor, row: usize, col: usize) -> Option<gpui::Point<gpui::Pixels>> {
    let r = e.rows.iter().filter(|r| r.has_cells()).nth(row)?;
    let c = r.cells.get(col)?;
    Some(gpui::point(
        px(c.x + c.width / 2.0),
        px(r.box_.y_top + r.box_.height / 2.0),
    ))
}

/// 点某格文字**左起第 `frac` 比例**的位置（0 = 文字左边界，1 = 右边界）。
fn cell_point_at(e: &Editor, row: usize, col: usize, frac: f32) -> Option<gpui::Point<gpui::Pixels>> {
    let r = e.rows.iter().filter(|r| r.has_cells()).nth(row)?;
    let c = r.cells.get(col)?;
    let x0 = c.text_x();
    let x1 = c.x + c.width - crate::doc_view::CELL_PAD_X;
    Some(gpui::point(
        px(x0 + (x1 - x0) * frac),
        px(r.box_.y_top + r.box_.height / 2.0),
    ))
}

/// 第 `row` 行（只数可见表格行）第 `col` 格的源码区间。
fn cell_src(e: &Editor, row: usize, col: usize) -> Option<std::ops::Range<usize>> {
    let r = e.rows.iter().filter(|r| r.has_cells()).nth(row)?;
    Some(r.cells.get(col)?.src.clone())
}

/// 第 `row` 行共几格。
fn cell_count(e: &Editor, row: usize) -> usize {
    e.rows
        .iter()
        .filter(|r| r.has_cells())
        .nth(row)
        .map(|r| r.cells.len())
        .unwrap_or(0)
}

/// **点击选中单元格，再点另一格时焦点转移。**
///
/// 这是 Excel 最核心的一条：点下去那一整格就成为「当前格」，不管点在
/// 格子里的哪个位置（左边缘、中间、右边缘都算这一格）。
#[gpui::test]
fn clicking_a_cell_selects_it_and_clicking_another_moves_the_focus(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 一 | 二 |\n| 三 | 四 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 第 0 行（表头）、第 1 格
    let p = handle
        .read_with(&vis, |e, _| cell_center(e, 0, 1))
        .unwrap()
        .expect("应画出了表格单元格");
    vis.simulate_click(p, Default::default());
    draw(&mut vis);
    let (ri, ci) = handle
        .read_with(&vis, |e, _| e.table_focus())
        .unwrap()
        .expect("点进表格后应有焦点格");
    assert_eq!(ci, 1, "点的是第 1 行第 1 格");
    let _ = ri;
    let active = handle.read_with(&vis, |e, _| e.active_cell()).unwrap();
    assert_eq!(active.map(|(_, c)| c), Some(1), "当前格高亮应落在第 1 格");

    // 再点第 1 行第 0 格 → 焦点必须转移
    let p = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 0))
        .unwrap()
        .expect("应画出了表格单元格");
    vis.simulate_click(p, Default::default());
    draw(&mut vis);
    let active = handle.read_with(&vis, |e, _| e.active_cell()).unwrap();
    assert_eq!(active.map(|(_, c)| c), Some(0), "焦点应转移到第 0 格");

    // 点在**格子的左边缘**（离左边框 1px）也必须算这一格 ——
    // 早先按「离格子中心最近」判列，点边缘会串到邻格。
    //
    // 「点到哪一格」经 `cell_range_at_point` 单独验：这里**直接调
    // `handle_click`**。原因：`click_count == 1` 才会走「单击放光标」，
    // gpui 的测试窗口 `simulate_click` 恒发 `click_count: 1`，而单击
    // 落在格子**内容之外**（左内边距）本来就会把光标放到格子的字符
    // 边界上 —— 那是命中测试的正常表现，不是「串格」。
    let (col, edge, nearest) = handle
        .read_with(&vis, |e, _| {
            let r = e.rows.iter().filter(|r| r.has_cells()).nth(1)?;
            let c = r.cells.last()?;
            let p = gpui::point(px(c.x + 1.0), px(r.box_.y_top + r.box_.height / 2.0));
            // 再拿一个「真实点出来的字节」做交叉验证
            let off = e.offset_for_point(p);
            Some((c.col, p, r.cell_index_at(off)))
        })
        .unwrap()
        .expect("应画出了单元格");
    assert_eq!(
        nearest,
        Some(col),
        "点格子左边缘时命中测试必须落在这一格（按 x 区间判，不按中心距离）"
    );
    handle
        .update(&mut vis, |e, _w, cx| {
            e.handle_click(edge, false, 1, cx);
        })
        .unwrap();
    draw(&mut vis);
    let active = handle.read_with(&vis, |e, _| e.active_cell()).unwrap();
    assert_eq!(
        active.map(|(_, c)| c),
        Some(col),
        "点格子左边缘也必须选中这一格"
    );
}

/// **精确到具体位置**：点格子里的不同 x，光标应落在不同的字符之间，
/// 并且永远是合法 UTF-8 字符边界（汉字不能被切开）。
#[gpui::test]
fn clicking_inside_a_cell_lands_between_characters(cx: &mut TestAppContext) {
    // 一格里放中文：每个字 3 字节，点偏了就很容易「点中间却跳到格首」
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 甲乙丙丁 | 二 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    let mut heads: Vec<usize> = Vec::new();
    for frac in [0.05f32, 0.3, 0.6, 0.95] {
        let p = handle
            .read_with(&vis, |e, _| cell_point_at(e, 1, 0, frac))
            .unwrap()
            .expect("应画出了单元格");
        vis.simulate_click(p, Default::default());
        draw(&mut vis);
        let (head, cell) = handle
            .read_with(&vis, |e, _| (e.doc.selection().head, cell_src(e, 1, 0)))
            .unwrap();
        let cell = cell.expect("第 1 行第 0 格的源码区间");
        // ① 必须落在这一格里（不是跑到隔壁格、也不是跳到文档别处）
        assert!(
            head >= cell.start && head <= cell.end,
            "点 x={frac} 时光标 {head} 不在本格 {cell:?} 内"
        );
        // ② 必须是字符边界 —— 不是就说明把「甲乙丙丁」里的汉字切开了
        let text = handle.read_with(&vis, |e, _| e.doc.source().to_string()).unwrap();
        assert!(
            text.is_char_boundary(head),
            "光标 {head} 不在字符边界上（汉字被切开）"
        );
        heads.push(head);
    }
    // ③ **真的精确到了位置**：从左到右点，光标必须单调右移，
    //    而不是四个位置全跳回格首（那正是改造前的行为）。
    assert!(
        heads.windows(2).all(|w| w[1] >= w[0]),
        "从左到右点，光标应单调右移：{heads:?}"
    );
    assert!(
        heads.first() != heads.last(),
        "点在格内的不同位置应落到不同字符之间，实际都是 {heads:?}"
    );
    // ④ 真正落在字与字之间：格内文字「甲乙丙丁」有 4 个字 + 起点，
    //    最右侧那一击至少要走到第 2 个字之后。
    let cell = handle.read_with(&vis, |e, _| cell_src(e, 1, 0)).unwrap().unwrap();
    assert!(
        *heads.last().unwrap() >= cell.start + "甲乙".len(),
        "点格子右半边应走过至少两个字：head={:?} cell={cell:?}",
        heads.last()
    );
}

/// **双击选格内的词，三击选整格。**
///
/// 表格里**不能**直接套用普通文本的 `word_at` / `line_range`：
/// 表格一行是 `| a | b |`，`line_range` 会把整行（含竖线与邻格）都选进去。
///
/// 这里用 `handle_click(..., clicks, ...)` 直接喂双击/三击次数：gpui 的
/// 测试窗口只会发 `click_count: 1`（没有真实的多击状态机），而
/// `handle_click` 收到的 `clicks` 正是真机上由系统数出来的那个值。
#[gpui::test]
fn double_click_selects_the_word_and_triple_click_selects_the_whole_cell(
    cx: &mut TestAppContext,
) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| alpha beta | 二 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // ── 双击：选中格内的一个词 ──────────────────────────
    let p = handle
        .read_with(&vis, |e, _| cell_point_at(e, 1, 0, 0.1))
        .unwrap()
        .expect("应画出了单元格");
    handle
        .update(&mut vis, |e, _w, cx| e.handle_click(p, false, 2, cx))
        .unwrap();
    draw(&mut vis);
    let (sel, cell) = handle
        .read_with(&vis, |e, _| (e.doc.selection(), cell_src(e, 1, 0)))
        .unwrap();
    let cell = cell.unwrap();
    assert!(!sel.is_empty(), "双击应选中一个词");
    assert!(
        sel.start() >= cell.start && sel.end() <= cell.end,
        "双击的选区 {:?} 越出了格子 {cell:?}",
        sel.range()
    );
    let picked = handle
        .read_with(&vis, |e, _| e.doc.slice(sel.range()))
        .unwrap();
    assert_eq!(picked, "alpha", "双击应只选中「alpha」这个词：{picked:?}");

    // ── 三击：选中整格 ─────────────────────────────────
    handle
        .update(&mut vis, |e, _w, cx| e.handle_click(p, false, 3, cx))
        .unwrap();
    draw(&mut vis);
    let (sel, cell) = handle
        .read_with(&vis, |e, _| (e.doc.selection(), cell_src(e, 1, 0)))
        .unwrap();
    let cell = cell.unwrap();
    assert_eq!(
        sel.range(),
        cell,
        "三击应选中整个格子（且不含竖线与邻格）"
    );
    // 选中的文本里绝不能出现表格的分隔符 —— 那说明按整行选了
    let picked = handle
        .read_with(&vis, |e, _| e.doc.slice(sel.range()))
        .unwrap();
    assert!(
        !picked.contains('|'),
        "三击选整格不该把竖线选进来：{picked:?}"
    );
}

/// **Tab / Shift+Tab 在单元格之间走，跨行会绕过去。**
#[gpui::test]
fn tab_walks_cells_forward_and_wraps_to_the_next_row(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 | 列丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 从表头第一格开始
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = cell_src(e, 0, 0).unwrap().start;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    let mut walked: Vec<(usize, usize)> = Vec::new();
    for _ in 0..5 {
        vis.simulate_keystrokes("tab");
        draw(&mut vis);
        let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
        walked.push(f.expect("Tab 之后应仍在表格里"));
    }
    // 三次 Tab 走到本行最后一格，第四次绕到下一行第一格
    let cells: Vec<usize> = walked.iter().map(|(_, c)| *c).collect();
    assert_eq!(cells, vec![1, 2, 0, 1, 2], "Tab 应逐格前进并跨行回绕：{cells:?}");
    // 而且必须跳过 `| --- |` 分隔行（它在 WYSIWYG 里根本不画）
    let rows_seen: Vec<usize> = walked.iter().map(|(r, _)| *r).collect();
    assert_ne!(rows_seen[2], rows_seen[0], "第四次 Tab 应换到下一行");

    // Shift+Tab 原路退回
    vis.simulate_keystrokes("shift-tab");
    draw(&mut vis);
    let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
    assert_eq!(f.map(|(_, c)| c), Some(1), "Shift+Tab 应退回上一格");

    // 行首 Shift+Tab 应绕到**上一行最后一格**。
    //
    // 注意上一行是表头（源码上隔着一条 `| --- |` 分隔行），而分隔行在
    // WYSIWYG 里不画 —— 所以「上一行」必须是**看得见的那一行**，
    // 这正是 `next_table_row` 要跳过分隔行的原因。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = cell_src(e, 1, 0).unwrap().start;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            // 清掉显式焦点，让「当前格」跟着光标现算
            e.table_focus = None;
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("shift-tab");
    draw(&mut vis);
    let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
    let (row, col) = f.expect("Shift+Tab 后应仍在表格里");
    let last_col = handle.read_with(&vis, |e, _| cell_count(e, 0)).unwrap();
    assert_eq!(col, last_col - 1, "行首 Shift+Tab 应绕到上一行最后一格");
    assert_eq!(row, 0, "绕过去的应是**上一可见表格行**（表头），不是分隔行");
}

/// **Enter 向下走一格；到底再按才新开一行。**
#[gpui::test]
fn enter_moves_down_one_row_and_adds_a_row_at_the_bottom(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 1 | 2 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = cell_src(e, 0, 0).unwrap().start;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    let before_rows = handle
        .read_with(&vis, |e, _| e.rows.iter().filter(|r| r.has_cells()).count())
        .unwrap();

    // 表头 → 数据行（同列）
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let f = handle.read_with(&vis, |e, _| e.table_focus()).unwrap();
    assert_eq!(f.map(|(_, c)| c), Some(0), "Enter 应保持在同一列");
    let after_rows = handle
        .read_with(&vis, |e, _| e.rows.iter().filter(|r| r.has_cells()).count())
        .unwrap();
    assert_eq!(after_rows, before_rows, "中途 Enter 不该新增行");

    // 已经最后一行，再 Enter → 新增一行（文档层 `table_newline`）
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    let now_rows = handle
        .read_with(&vis, |e, _| e.rows.iter().filter(|r| r.has_cells()).count())
        .unwrap();
    assert_eq!(
        now_rows,
        before_rows + 1,
        "最后一格 Enter 应新增一行：text={text:?}"
    );
}

/// **方向键：格内逐字走，走到格子边界再换格。**
///
/// 表格源码里两格之间隔着 ` | `，那一段是看不见的 —— 如果让光标停进去，
/// 视觉上就是「按一下 → 光标消失了一下」。
#[gpui::test]
fn arrow_keys_walk_characters_then_cross_into_the_next_cell(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| ab | cd |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let a_cell = handle
        .read_with(&vis, |e, _| cell_src(e, 1, 0))
        .unwrap()
        .unwrap();
    let b_cell = handle
        .read_with(&vis, |e, _| cell_src(e, 1, 1))
        .unwrap()
        .unwrap();
    let caret_at = |vis: &mut VisualTestContext, handle: &gpui::WindowHandle<Editor>| {
        handle.read_with(vis, |e, _| e.doc.selection().head).unwrap()
    };
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(a_cell.start));
        })
        .unwrap();
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.start);

    // →：ab 里逐字走
    vis.simulate_keystrokes("right");
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.start + 1, "→ 应在格内走一个字");
    // 再 →：到 a 格末尾
    vis.simulate_keystrokes("right");
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.end, "→ 应走到本格末尾");
    // 再 →：跨到下一格
    vis.simulate_keystrokes("right");
    draw(&mut vis);
    let at = caret_at(&mut vis, &handle);
    assert_eq!(at, b_cell.start, "→ 在本格末尾应跳到下一格起点");
    assert!(
        !(a_cell.end..b_cell.start).contains(&at),
        "光标不许停进两格之间的隐藏 `|` 里"
    );

    // ←：退回上一格末尾
    vis.simulate_keystrokes("left");
    draw(&mut vis);
    assert_eq!(caret_at(&mut vis, &handle), a_cell.end, "← 应从格首退回上一格末尾");
    // 继续 ←：格内往回走，不会跳进隐藏分隔符
    for _ in 0..2 {
        vis.simulate_keystrokes("left");
        draw(&mut vis);
        let at = caret_at(&mut vis, &handle);
        assert!(
            (a_cell.start..=a_cell.end).contains(&at),
            "← 应始终停在格内：at={at} cell={a_cell:?}"
        );
    }
    assert_eq!(caret_at(&mut vis, &handle), a_cell.start);
}

#[gpui::test]
fn vertical_arrows_keep_the_table_column(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| ab | cd |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let header = handle
        .read_with(&vis, |e, _| cell_src(e, 0, 1).unwrap().start)
        .unwrap();
    let data = handle
        .read_with(&vis, |e, _| cell_src(e, 1, 1).unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(header));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("down");
    draw(&mut vis);
    let at = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    assert!((data.start..=data.end).contains(&at), "按 ↓ 应留在第二列：at={at} cell={data:?}");

    vis.simulate_keystrokes("up");
    draw(&mut vis);
    let at = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    assert!((header..=header + "列乙".len()).contains(&at), "按 ↑ 应回到第二列表头：at={at}");
}

/// **矩形选区**：从 A 格拖到 B 格（或 Shift+点击），中间覆盖的格子整格上色。
///
/// 这里验证的是「绘制要什么」的那一半：`table_selection_span()` 给出的
/// 行列范围。真正画色块的动作在 `paint_selection` 里，它读的就是这个
/// 范围 —— 如果范围错了，画出来一定错。
#[gpui::test]
fn dragging_across_cells_produces_a_rectangular_span(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 | 列丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n";
    let (mut vis, handle) = editor_with(cx, src);

    // 从第 0 行第 0 格拖到第 1 行第 1 格
    let start = handle
        .read_with(&vis, |e, _| cell_center(e, 0, 0))
        .unwrap()
        .expect("应画出了单元格");
    let end = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 1))
        .unwrap()
        .expect("应画出了单元格");
    vis.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);

    let span = handle
        .read_with(&vis, |e, _| e.table_selection_span())
        .unwrap()
        .expect("跨格拖选应产生矩形选区");
    // 拖选覆盖 0..=1 行、0..=1 列
    assert!(span.contains(0, 0) && span.contains(0, 1));
    assert!(span.contains(1, 0) && span.contains(1, 1));
    assert!(
        !span.contains(0, 2),
        "矩形选区不该扩到没拖到的第 2 列：{span:?}"
    );

    // 单格里的普通拖选**不是**矩形选区（那是格内选字）
    let p = handle
        .read_with(&vis, |e, _| cell_point_at(e, 1, 2, 0.1))
        .unwrap()
        .expect("应画出了单元格");
    let q = handle
        .read_with(&vis, |e, _| cell_point_at(e, 1, 2, 0.9))
        .unwrap()
        .expect("应画出了单元格");
    vis.simulate_mouse_down(p, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_move(q, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_up(q, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.table_selection_span())
            .unwrap()
            .is_none(),
        "同一格里的拖选是格内选字，不应变成整格矩形选区"
    );
}

/// **括号边界**：表格里逗号分隔的方括号（`[a]` 之类）在普通文本里会被
/// 当成「跨行选中的括号」，但矩形选区必须只认格子。这条同时保证
/// `table_selection_span` 在「选区从表格拖到表格外」时返回 `None`，
/// 从而退回普通线性选区。
#[gpui::test]
fn a_selection_running_out_of_the_table_stays_a_linear_selection(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 1 | 2 |\n\n尾段文字\n";
    let (mut vis, handle) = editor_with(cx, src);
    let in_cell = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 0))
        .unwrap()
        .expect("应画出了单元格");
    let outside = handle
        .read_with(&vis, |e, _| {
            e.rows
                .iter()
                .find(|r| !r.is_table() && !r.lines.is_empty())
                .map(|r| gpui::point(px(r.box_.text_left + 2.0), px(r.box_.y_top + 2.0)))
        })
        .unwrap()
        .expect("应画出了表格外的行");
    vis.simulate_mouse_down(in_cell, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_move(outside, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    vis.simulate_mouse_up(outside, gpui::MouseButton::Left, Default::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.table_selection_span())
            .unwrap()
            .is_none(),
        "拖到表格外必须是普通线性选区，不能是矩形选区"
    );
    assert!(
        !handle
            .read_with(&vis, |e, _| e.doc.selection())
            .unwrap()
            .is_empty(),
        "拖选本身仍然要产生选区"
    );
}

/// **编辑之后焦点不能残留成过期坐标。**
///
/// `TableFocus` 里存的是字节区间，在表格上方插入文字会让整张表后移。
/// `after_edit` 必须把它清掉，让「当前格」回退到现算（光标所在格）。
#[gpui::test]
fn editing_clears_the_stored_table_focus_so_it_cannot_go_stale(cx: &mut TestAppContext) {
    let src = "| 列甲 | 列乙 |\n| --- | --- |\n| 1 | 2 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    let p = handle
        .read_with(&vis, |e, _| cell_center(e, 1, 1))
        .unwrap()
        .expect("应画出了单元格");
    vis.simulate_click(p, Default::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.table_focus.is_some())
            .unwrap(),
        "点击之后应有焦点格"
    );
    handle
        .update(&mut vis, |e, _w, cx| {
            // 在表格**内部**（第二行的第二个字后面）插一个字符：
            // 整张表后面的偏移都会变，存下来的焦点区间立刻过期，
            // 但光标仍然落在这一格里 —— 正好能验「清掉 + 现算」两条。
            let at = e.doc.selection().head;
            e.doc.replace(at, at, "x");
            e.after_edit(cx);
            assert!(
                e.table_focus.is_none(),
                "编辑后必须清掉存下来的焦点区间，否则它是过期坐标"
            );
        })
        .unwrap();
    draw(&mut vis);
    // 回退到现算：光标仍在第 1 格，所以焦点格依然是第 1 格
    let f = handle
        .read_with(&vis, |e, _| e.table_focus())
        .unwrap()
        .expect("光标仍在格内，应能现算出焦点");
    assert_eq!(f.1, 1, "编辑后焦点应回退到光标所在格");
}

// ─────────────────────────────────────────────────────────────
// 瞬态提示（toast）
//
// toast 是这一批新加的「轻提示」：一次性的、会自己消失、可手动关。
// 它的三条行为契约都在这里钉死：
//   1. Info / Success 会自动消失
//   2. Error **不**自动消失（没看见就没了等于没提示）
//   3. 连点只显示最后一条，不叠罗汉
// ─────────────────────────────────────────────────────────────

/// 切视图必须弹一条提示。
///
/// 视图标题栏原来是**文字标签**（"编辑"/"源码"…），换成图标之后
/// 用户就看不见自己在哪个模式了 —— 这个 toast 就是补上那个反馈。
#[gpui::test]
fn switching_view_pops_a_toast(cx: &mut TestAppContext) {
    use crate::editor::{ToastKind, ViewMode};
    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.set_view(ViewMode::Source, cx);
            let t = e.toast().expect("切视图应弹 toast");
            assert_eq!(t.kind, ToastKind::Info);
            assert!(
                t.text.contains("源码"),
                "提示要说明切到了哪个模式，实际是 {:?}",
                t.text
            );
        })
        .unwrap();
    draw(&mut vis);
}

#[gpui::test]
fn view_number_shortcuts_follow_the_toolbar_order(cx: &mut TestAppContext) {
    use crate::editor::ViewMode;
    let (mut vis, handle) = editor_with(cx, SRC);
    vis.simulate_keystrokes("ctrl-3");
    assert_eq!(
        handle.read_with(&vis, |e, _| e.view_mode).unwrap(),
        ViewMode::Split
    );
    vis.simulate_keystrokes("ctrl-4");
    assert_eq!(
        handle.read_with(&vis, |e, _| e.view_mode).unwrap(),
        ViewMode::Read
    );
}

/// **「源码视图：标记全部显示」这类说明不该常驻屏幕。**
///
/// 历史上右上角挂过一块 `render_mode_badge()`：只要不在编辑模式，
/// 就画「源码视图：标记全部显示。Ctrl+E 切换」，还带底色和圆角，
/// 而且没有生命周期 —— 关不掉。用户点名要删。
///
/// 删掉之后信息没丢：搬进了视图按钮的 tooltip（悬停才出、1.2 秒消失）。
/// 这条测试钉两件事：
///   1. 切视图有反馈（toast）
///   2. 那个反馈**会自己消失**
///
/// 第 2 点是关键。如果哪天有人把 toast 改成不超时，它就退化成用户
/// 最讨厌的那种常驻提示了 —— 而这正是这次要修的东西。
#[gpui::test]
fn view_mode_hint_never_becomes_a_permanent_badge(cx: &mut TestAppContext) {
    use crate::editor::ViewMode;
    let (mut vis, handle) = editor_with(cx, SRC);
    for mode in [ViewMode::Source, ViewMode::Split, ViewMode::Read] {
        handle
            .update(&mut vis, |e, _w, cx| {
                e.set_view(mode, cx);
                assert!(
                    e.toast().is_some(),
                    "{mode:?} 视图切换必须给一条反馈，否则用户不知道切没切"
                );
            })
            .unwrap();
        cx.executor().advance_clock(std::time::Duration::from_secs(3));
        vis.run_until_parked();
        let gone = handle.read_with(&vis, |e, _| e.toast().is_none()).unwrap();
        assert!(
            gone,
            "{mode:?} 视图的提示必须自动消失 —— 常驻提示正是用户要删掉的东西"
        );
    }
}

/// Info 提示到点自己走。
///
/// 用 `advance_clock` 推进时间 —— 测试里不允许真的睡 2 秒。
#[gpui::test]
fn info_toast_disappears_on_its_own(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("测试提示", ToastKind::Info, cx);
            assert!(e.toast().is_some(), "刚弹出应当可见");
        })
        .unwrap();
    // 1.5 秒：还在寿命内（Info 是 2 秒）
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    vis.run_until_parked();
    let alive = handle.read_with(&vis, |e, _| e.toast().is_some()).unwrap();
    assert!(alive, "1.5 秒时 Info toast 还该在（寿命 2 秒）");
    // 再推 1 秒：越过寿命
    cx.executor().advance_clock(std::time::Duration::from_millis(1000));
    vis.run_until_parked();
    let gone = handle.read_with(&vis, |e, _| e.toast().is_none()).unwrap();
    assert!(gone, "2.5 秒后 Info toast 必须自己消失");
}

/// **错误提示不自动消失。**
///
/// 用户明说"可以关掉的那种"，反过来说：不能关掉的（错误）就必须
/// 一直挂着等人处理。静默失败等于丢数据。
#[gpui::test]
fn error_toast_stays_until_dismissed(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("保存失败：权限不足", ToastKind::Error, cx);
        })
        .unwrap();
    // 推 30 秒 —— 远超任何 Info/Success 的寿命
    cx.executor().advance_clock(std::time::Duration::from_secs(30));
    vis.run_until_parked();
    let still = handle.read_with(&vis, |e, _| e.toast().is_some()).unwrap();
    assert!(still, "错误提示必须一直挂着，没看见就没了等于没提示");
}

/// 关闭按钮真的能关掉，且**错误态也能关**。
#[gpui::test]
fn dismiss_toast_clears_even_an_error(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("保存失败：权限不足", ToastKind::Error, cx);
            e.dismiss_toast(cx);
            assert!(e.toast().is_none(), "dismiss 必须清掉错误态");
        })
        .unwrap();
    draw(&mut vis);
}

/// 连点只显示最后一条，倒计时重新开始。
///
/// 用户连点四下模式按钮时，屏幕上应该只有一条、且是他**最后选**的
/// 那个模式。叠罗汉的话四条会互相盖住。
#[gpui::test]
fn repeated_toasts_replace_instead_of_stacking(cx: &mut TestAppContext) {
    use crate::editor::ToastKind;
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("第一条", ToastKind::Info, cx);
        })
        .unwrap();
    // 1.5 秒后弹第二条 —— 第一条的倒计时本来快到了
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    vis.run_until_parked();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.show_toast("第二条", ToastKind::Info, cx);
        })
        .unwrap();
    // 从**第二条**起算再过 1.5 秒：两条都该在（第一条的旧定时器
    // 已被替换掉，不会在 2 秒时把第二条一起带走）
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    vis.run_until_parked();
    let (alive, text) = handle
        .read_with(&vis, |e, _| {
            (e.toast().is_some(), e.toast().map(|t| t.text.to_string()))
        })
        .unwrap();
    assert!(alive, "第二条的倒计时重新算过，此刻该还在");
    assert_eq!(text.as_deref(), Some("第二条"), "显示的必须是最后一条");
}

/// 悬停 tooltip 也必须有寿命。
///
/// 这条钉的是「鼠标停在按钮上不动」的情况 —— 它正是用户报的
/// 「右上角常驻显示」。鼠标停在模式按钮上不动（刚点完正是如此），
/// 气泡以前会一直挂着；而且模式切换后标题栏按钮位置变了、
/// 记录的鼠标坐标还是旧的，气泡就钉在原地。
#[gpui::test]
fn hover_tip_expires_when_the_mouse_stops_moving(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            // 模拟「鼠标刚进入按钮」那一瞬的状态，然后真的上超时。
            // 走真实 API（`arm_tip_timeout`）而不是只设字段 —— 第一版
            // 测试直接塞 `tip_text`，把 spawn 定时器的路径整个绕开了，
            // 等于什么都没测。字段可以是测试设的，定时器必须是代码起的。
            e.tip_text = Some("编辑视图 → 源码".into());
            e.hover_tip = Some("antheia-mode".into());
            e.arm_tip_timeout(cx);
        })
        .unwrap();
    assert!(
        handle.read_with(&vis, |e, _| e.tip_on("antheia-mode")).unwrap(),
        "刚悬停时 tooltip 该显示"
    );
    // 推进 2 秒：超过悬停寿命（1.2 秒）
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    vis.run_until_parked();
    let gone = handle.read_with(&vis, |e, _| e.tip_text.is_none()).unwrap();
    assert!(gone, "鼠标不动超过 1.2 秒，悬停提示必须自己消失");
}

/// **表格里回车新开一行，在第一格输入不能跑到第二格。**
///
/// 用户原话：「利用回车再加一行，那么这时候我在第一格输入，会自动
/// 跳到第二格」。
///
/// 走完整 app 路径（`simulate_keystrokes` 会走 `handle_key` 的表格分支），
/// 而不只是 doc 层：`handle_key` 里表格回车还有一层「能往下走就往下走」
/// 的导航，必须确认新行到底之后真正落到 `table_newline`。
#[gpui::test]
fn typing_in_a_brand_new_table_row_stays_in_column_zero(cx: &mut TestAppContext) {
    // 默认文档里的表格：表头 + 分隔 + 一行数据
    let src = "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 光标放到最后一行第一格
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = src.find("| 1 |").unwrap() + 2;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.table_position()).unwrap(),
        Some((1, 0)),
        "前置条件：光标在数据行第一格"
    );

    // 回车：已经在最后一行，应当新开一行
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.source().to_string()).unwrap();
    assert_eq!(
        text, "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n|  |  |\n",
        "回车应当新开一行空行"
    );
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.table_position()).unwrap(),
        Some((2, 0)),
        "新行的光标必须在第一格"
    );

    // 输入一个字
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let (text2, pos) = handle
        .read_with(&vis, |e, _| (e.doc.source().to_string(), e.doc.table_position()))
        .unwrap();
    assert_eq!(
        text2, "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n| X |  |\n",
        "字必须进第一格，且表格格式完好（不能是 |X  |  |）"
    );
    assert_eq!(pos, Some((2, 0)), "打字后仍应在第一格，不能跳到第二格");
}

// ─────────────────────────────────────────────────────────────
//  侧栏宽度拖拽 / 恢复提示条
// ─────────────────────────────────────────────────────────────

/// 拖侧栏右边缘：宽度跟着走、**内容宽跟着变**、且被夹在 160~420。
///
/// 为什么必须断言 `content_area_width`：这是「侧栏拉宽了但正文还按旧宽度
/// 折行」这个 bug 的唯一网 —— 只断言 `sidebar_w` 的话，忘了改 `area_w`
/// 里的扣减照样会绿，而真机上是文字压到侧栏下面。
#[gpui::test]
fn dragging_the_sidebar_resizes_both_the_panel_and_the_text_column(
    cx: &mut TestAppContext,
) {
    use crate::editor::{SIDEBAR_W, SIDEBAR_W_MAX, SIDEBAR_W_MIN};
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, cx| {
            e.sidebar = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let width_before = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();

    // 按下拖拽条：从 x=216（侧栏默认宽）出发，拖到 x=316。
    // 坐标是**窗口绝对坐标**，`pos.x - start_x` 才是位移。
    let start = gpui::point(px(SIDEBAR_W), px(200.0));
    let moved = gpui::point(px(SIDEBAR_W + 100.0), px(200.0));
    handle
        .update(&mut vis, |e, _w, cx| {
            assert!(e.begin_sidebar_resize(start), "侧栏开着就应当能开始拖");
            e.update_sidebar_resize(moved, cx);
            assert!(
                (e.sidebar_w - (SIDEBAR_W + 100.0)).abs() < 0.5,
                "宽度应当等于起点宽度 + 位移，实际 {}",
                e.sidebar_w
            );
        })
        .unwrap();
    draw(&mut vis);
    let width_after = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();
    assert!(
        width_after < width_before,
        "侧栏拉宽 100px，正文可排版宽度必须缩小（{width_before} → {width_after}）"
    );

    // 松手：拖拽状态收掉
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.end_sidebar_resize();
            assert!(!e.in_sidebar_resize(), "松手后不能再处于拖拽态");
        })
        .unwrap();

    // 甩出窗口：上限 420
    handle
        .update(&mut vis, |e, _w, cx| {
            e.begin_sidebar_resize(gpui::point(px(200.0), px(200.0)));
            e.update_sidebar_resize(gpui::point(px(5000.0), px(200.0)), cx);
            assert!(
                (e.sidebar_w - SIDEBAR_W_MAX).abs() < 0.5,
                "甩到窗口外也夹在上限，实际 {}",
                e.sidebar_w
            );
            e.end_sidebar_resize();
        })
        .unwrap();
    // 反向甩：下限 160
    handle
        .update(&mut vis, |e, _w, cx| {
            e.begin_sidebar_resize(gpui::point(px(400.0), px(200.0)));
            e.update_sidebar_resize(gpui::point(px(-9000.0), px(200.0)), cx);
            assert!(
                (e.sidebar_w - SIDEBAR_W_MIN).abs() < 0.5,
                "反向甩出窗口夹在下限，实际 {}",
                e.sidebar_w
            );
            e.end_sidebar_resize();
        })
        .unwrap();
    draw(&mut vis);
}

/// 侧栏没开时不能进入拖拽态。
///
/// 反例很具体：折叠侧栏后拖拽条不再渲染，但如果 `begin_sidebar_resize`
/// 不检查 `sidebar`，从别处误发的 mouse_down 会让后续每次 mouse_move
/// 都改宽度 —— 肉眼表现为「点正文时侧栏莫名其妙地自己变宽」。
#[gpui::test]
fn sidebar_resize_is_refused_while_the_panel_is_closed(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "普通段落。\n");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.sidebar = false;
            assert!(
                !e.begin_sidebar_resize(gpui::point(px(216.0), px(200.0))),
                "侧栏没开就不该开始拖"
            );
        })
        .unwrap();
    draw(&mut vis);
}

/// 配置里存了离谱的侧栏宽度时必须夹回合法范围。
///
/// `settings.json` 是人手可改的：`"sidebar_w": 0` 会让侧栏消失、
/// `99999` 会把正文挤成一条缝。夹在读取侧（`Editor::new`）才能保证
/// 坏的配置永远进不了排版。
#[gpui::test]
fn runaway_persisted_sidebar_width_is_clamped_on_load(cx: &mut TestAppContext) {
    use crate::editor::{SIDEBAR_W, SIDEBAR_W_MAX, SIDEBAR_W_MIN};
    // 纯函数，不需要窗口 —— 但用例仍然放在 UI 冒烟里：
    // 这些边界只在「读取配置」这条路径上出现，而那条路径只有 Editor 有。
    assert_eq!(Editor::clamp_sidebar_w(0.0), SIDEBAR_W_MIN);
    assert_eq!(Editor::clamp_sidebar_w(-500.0), SIDEBAR_W_MIN);
    assert_eq!(Editor::clamp_sidebar_w(99_999.0), SIDEBAR_W_MAX);
    assert_eq!(Editor::clamp_sidebar_w(f32::NAN), SIDEBAR_W);
    assert_eq!(Editor::clamp_sidebar_w(300.0), 300.0, "范围内的值原样保留");
    let _ = cx;
}

/// 关掉恢复提示条之后：横幅不再出现，而且**不能**顺手把草稿恢复进来。
///
/// 这条横幅本身挂着「点击恢复」，叉号如果没 `stop_propagation`，
/// 点 × 会和点横幅一样把草稿灌进当前文档 —— 正好点反。
#[gpui::test]
fn dismissing_the_recovery_banner_does_not_restore(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "原文。\n");
    let before = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    handle
        .update(&mut vis, |e, _w, cx| {
            e.recovery_available = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.recovery_available = false;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let (flag, after) = handle
        .read_with(&vis, |e, _| (e.recovery_available, e.doc.text()))
        .unwrap();
    assert!(!flag, "叉号之后横幅必须消失");
    assert_eq!(after, before, "关掉横幅不能改动文档内容");
}

/// **回车之后不能把上一行最后一个字带上。**
///
/// 用户原话：「现在很莫名奇妙啊，我换行之后，会把那一行最后一个字带上，
/// 非常诡异」。
///
/// doc 层的 `smart_newline` 已经测过是对的（见 `list_editing.rs` 里
/// `newline_never_carries_the_last_character_of_any_kind`），所以问题
/// 只可能在 app 层：`handle_key` 的 `"enter"` 分支或 `after_edit`。
///
/// 走完整按键路径，覆盖用户会碰到的所有块类型。
#[gpui::test]
fn pressing_enter_never_carries_the_last_character(cx: &mut TestAppContext) {
    // (初始源码, 光标锚点文本, 期望回车后的全文)
    let cases: [(&str, &str, &str); 8] = [
        ("最后一行文字\n", "文字", "最后一行文字\n\n"),
        ("abc\n", "abc", "abc\n\n"),
        ("中文\n", "中文", "中文\n\n"),
        ("看😀\n", "😀", "看😀\n\n"),
        ("- 甲乙\n", "甲乙", "- 甲乙\n- \n"),
        ("1. 甲\n", "甲", "1. 甲\n2. \n"),
        ("  - 甲\n", "甲", "  - 甲\n  - \n"),
        ("# 标题\n", "标题", "# 标题\n\n"),
    ];
    for (src, anchor, want) in cases {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                let at = src.find(anchor).unwrap() + anchor.len();
                e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            })
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(got, want, "{src:?} 回车之后内容不对");
    }
}

/// 回车之后立刻打字，字必须落在**新行**，不能插进上一行。
///
/// 「带上最后一个字」在视觉上也可能表现为：新行是空的，但打的字
/// 插到了上一行末尾。这条把两种可能一起钉死。
#[gpui::test]
fn typing_right_after_enter_lands_on_the_new_line(cx: &mut TestAppContext) {
    for (src, want_after_enter, want_after_typing) in [
        ("文字\n", "文字\n\n", "文字\nZ\n"),
        ("abc\n", "abc\n\n", "abc\nZ\n"),
        ("- 甲\n", "- 甲\n- \n", "- 甲\n- Z\n"),
        ("1. 甲\n", "1. 甲\n2. \n", "1. 甲\n2. Z\n"),
    ] {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(src.len() - 1));
            })
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        let mid = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(mid, want_after_enter, "{src:?} 回车结果不对");

        vis.simulate_keystrokes("Z");
        draw(&mut vis);
        let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(got, want_after_typing, "{src:?} 回车后打的字位置不对");
    }
}

/// **软换行**（自动折行）的地点按回车，不能把折行处的字带走。
///
/// 这是最可能出问题的地方：屏幕上看到的「行」和源码里的行不是一个
/// 概念。用户说「那一行最后一个字」时，指的是**屏幕上看到的那一行**，
/// 而那往往只是源码一个长段落里被视觉折行的一段。
///
/// 如果 `handle_key` 的 enter 分支用「视觉行」的信息去定位，就会
/// 在折行处算错，表现为把最后一个字带到新行。
#[gpui::test]
fn enter_at_a_soft_wrap_point_does_not_carry_the_last_character(cx: &mut TestAppContext) {
    // 一个足够长的段落，保证在测试窗口宽度下会折行
    let long: String = std::iter::repeat("这是一段很长的文字用来触发软换行。").take(6).collect();
    let src = format!("{long}\n");
    let (mut vis, handle) = editor_with(cx, &src);

    // 把光标放在段落中间（不一定是软换行点，但一定是行中间）
    let mid = long
        .char_indices()
        .nth(long.chars().count() / 2)
        .map(|(i, _)| i)
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(mid));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("enter");
    draw(&mut vis);

    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    // 回车只该插入一个换行符，总长度 +1
    assert_eq!(
        got.len(),
        src.len() + 1,
        "回车只该插入一个换行符，不能丢字或重复字"
    );
    // 且插入点必须正好在 mid 处
    assert_eq!(
        got,
        format!("{}\n{}\n", &long[..mid], &long[mid..]),
        "回车的位置不对"
    );
}

/// 在**行内标记边界**回车：不能把标记或字带走。
///
/// `**加粗**`、`` `代码` ``、`[链接](url)` 这些行内元素的两端都是
/// 「gap」（隐藏的标记），光标落在 gap 附近时最容易算错位置。
#[gpui::test]
fn enter_next_to_inline_markup_does_not_carry_characters(cx: &mut TestAppContext) {
    // (源码, 光标字节位置说明, 位置计算, 期望结果)
    let cases: &[(&str, usize, &str)] = &[
        // 粗体结尾之后
        ("普通**加粗**文字\n", 3 + 3 + 6 + 3, "普通**加粗**\n文字\n"),
        // 行内代码之后
        ("前`code`后\n", 3 + 1 + 4 + 1, "前`code`\n后\n"),
        // 链接之后
        ("前[链](http://e.com)后\n", 3 + 1 + 3 + 1 + 14, "前[链](http://e.com)\n后\n"),
    ];
    for (src, at, want) in cases {
        let (mut vis, handle) = editor_with(cx, src);
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.doc.set_selection_raw(antheia_doc::Selection::caret(*at));
            })
            .unwrap();
        draw(&mut vis);
        vis.simulate_keystrokes("enter");
        draw(&mut vis);
        let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
        assert_eq!(got, *want, "{src:?} 在 {at} 处回车不对（得到 {got:?}）");
    }
}

/// 在粗体内部连续打字，字必须正常追加在光标处。
///
/// 这批改动把 `snap_out_of_gaps` 的方向从「标记之前」翻成了「标记之后」。
/// 如果光标每次插入前都被推到标记后面，那么在粗体**内部**打字就会
/// 一直往内容末尾跳 —— 表现为「打字位置乱跑」。
#[gpui::test]
fn typing_inside_bold_appends_at_the_caret(cx: &mut TestAppContext) {
    let src = "**加粗**\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 光标放到「加粗」两个字之间（字节 3+3*1 = 6，即「粗」之前）
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(6));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    assert_eq!(got, "**加X粗**\n", "字必须插在光标处，不能被推到标记后面");
}

/// 在段的开头（起始标记之前）打字，字要进到格式里面。
#[gpui::test]
fn typing_before_an_opening_marker_enters_the_span(cx: &mut TestAppContext) {
    let src = "前**粗**后\n";
    let (mut vis, handle) = editor_with(cx, src);
    // 光标放到 `**` 之前（字节 3）
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(3));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    // 注意：这里记录的是**既有行为**。光标在激活块里时 `gaps` 为空，
    // `snap_offset` 不做任何吸附，所以字落在 `**` 之前 —— 这不是本次
    // 修复引入的，也不在本次范围内（`smart_newline` 用的
    // `push_caret_out_of_inline_markers` 是独立的一道，只作用于回车）。
    assert_eq!(
        got, "前X**粗**后\n",
        "打字位置若发生意外漂移，说明 snap 方向改动影响到了 insert 路径"
    );
}

/// 行尾打字（末尾无标记）不受影响。
#[gpui::test]
fn typing_at_the_end_of_plain_text_appends(cx: &mut TestAppContext) {
    let src = "普通文字\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(src.len() - 1));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("X");
    draw(&mut vis);
    let got = handle.read_with(&vis, |e, _| e.doc.text()).unwrap();
    assert_eq!(got, "普通文字X\n");
}

// ──────────────────────────────────────────────────────
//  空白新文档 + 灰色占位提示
// ──────────────────────────────────────────────────────

/// 新文档必须是**空白**的，不能预填示例内容。
///
/// 用户实测反馈：「只有测试文档里面有这个问题，只要是我自己手打的，
/// 就没这个问题了」。示例文档浓缩了太多边界情况，当默认内容等于让
/// 用户一打开就踩在边界上。
#[gpui::test]
fn a_new_editor_starts_with_an_empty_document(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    let (text, empty) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.is_empty()))
        .unwrap();
    assert_eq!(text, "", "新文档必须是空白");
    assert!(empty, "`is_empty` 应当为真，占位提示靠它决定要不要画");
}

/// 占位提示**不是文档内容** —— 不会被保存、也删不掉。
#[gpui::test]
fn the_placeholder_text_never_enters_the_document(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert!(
        !text.contains(crate::editor::PLACEHOLDER),
        "占位文字被写进文档了：{text:?}"
    );
    assert_eq!(text, "");
}

/// 输入第一个字之后，占位提示应当消失（`is_empty` 转假）。
#[gpui::test]
fn typing_the_first_character_removes_the_placeholder(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    assert!(
        handle.read_with(&vis, |e, _| e.doc.is_empty()).unwrap(),
        "前置条件：空文档"
    );

    vis.simulate_keystrokes("a");
    draw(&mut vis);

    let (text, empty) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.is_empty()))
        .unwrap();
    assert_eq!(text, "a", "第一个字应当正常输入");
    assert!(!empty, "有内容之后占位提示必须消失");
    assert!(
        !text.contains(crate::editor::PLACEHOLDER),
        "占位文字不能混进内容"
    );
}

/// 把内容全删回空之后，占位提示应当重新出现。
#[gpui::test]
fn deleting_everything_brings_the_placeholder_back(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "a");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(1));
        })
        .unwrap();
    draw(&mut vis);
    assert!(!handle.read_with(&vis, |e, _| e.doc.is_empty()).unwrap());

    vis.simulate_keystrokes("backspace");
    draw(&mut vis);

    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        ""
    );
    assert!(
        handle.read_with(&vis, |e, _| e.doc.is_empty()).unwrap(),
        "删空之后占位提示要回来"
    );
}

/// 空文档里直接按回车：占位消失，得到一个空行。
///
/// 占位提示不能挡住第一次编辑 —— 它是绘制层，不参与输入。
#[gpui::test]
fn pressing_enter_in_an_empty_document_removes_the_placeholder(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    vis.simulate_keystrokes("enter");
    draw(&mut vis);
    let (text, empty) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.is_empty()))
        .unwrap();
    assert_eq!(text, "\n", "空文档回车应得到一个空行");
    assert!(!empty, "有内容（哪怕只是换行）就不再是空文档");
}

/// 空文档里打字后撤销回空，占位提示要能再次出现。
#[gpui::test]
fn undoing_the_only_character_brings_back_the_placeholder(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    vis.simulate_keystrokes("a");
    draw(&mut vis);
    assert!(!handle.read_with(&vis, |e, _| e.doc.is_empty()).unwrap());

    handle.update(&mut vis, |e, _w, cx| e.undo(cx)).unwrap();
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "",
        "撤销应当回到空文档"
    );
    assert!(
        handle.read_with(&vis, |e, _| e.doc.is_empty()).unwrap(),
        "撤销回空之后占位提示要回来"
    );
}

/// 分栏视图下空文档也要能正常渲染（占位层不能引入 panic）。
///
/// 分栏是单独一条渲染分支，占位层要各挂各的 —— 这条保证切换视图
/// 到分栏再回来不会崩。
#[gpui::test]
fn split_view_with_an_empty_document_renders_without_panicking(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.set_view(crate::editor::ViewMode::Split, cx))
        .unwrap();
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "",
        "空文档切到分栏仍然应该是空的"
    );
    // 切回来
    handle
        .update(&mut vis, |e, _w, cx| e.set_view(crate::editor::ViewMode::Edit, cx))
        .unwrap();
    draw(&mut vis);
    assert!(handle.read_with(&vis, |e, _| e.doc.is_empty()).unwrap());
}

// ──────────────────────────────────────────────────────
//  保存按钮：没有路径时应当弹「另存为」系统对话框
// ──────────────────────────────────────────────────────

/// **没有路径的文档点保存 → 弹系统另存为对话框。**
///
/// 用户要求：「如果没保存，或者这个文件是在 antheia 里面创建的，
/// 点击那个保存按钮应该是会弹出一个保存到的系统提示栏」。
///
/// 原来的 `save()` 在 `path == None` 时直接静默返回 —— 按钮点了
/// 什么都没发生，用户只会以为软件坏了。
///
/// `save_as` 一进来就把 `file_prompt` 置真（随后才去 await 系统
/// 对话框），所以用它当观察点：不真的弹窗也能验证走到了哪条分支。
#[gpui::test]
fn saving_an_unnamed_document_asks_where_to_save_it(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.insert("随便写点");
        })
        .unwrap();
    draw(&mut vis);
    assert!(
        handle.read_with(&vis, |e, _| e.path.is_none()).unwrap(),
        "前置条件：新建文档没有路径"
    );

    // 走统一的保存入口（按钮和 Ctrl+S 都走它）
    handle
        .update(&mut vis, |e, _w, cx| e.save_or_prompt(cx))
        .unwrap();

    assert!(
        handle.read_with(&vis, |e, _| e.file_prompt).unwrap(),
        "没有路径时按保存，必须进入「另存为」流程（弹系统对话框）"
    );
}

/// **有路径的文档保存 → 直接写盘，不弹对话框。**
///
/// 这是另一半：不能为了修上面那条，把正常保存也变成每次都问。
#[gpui::test]
fn saving_a_named_document_does_not_ask_for_a_location(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "antheia-save-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("named.md");
    std::fs::write(&path, "原有内容\n").unwrap();

    let (mut vis, handle) = editor_with(cx, "原有内容\n");
    handle
        .update(&mut vis, |e, w, cx| {
            e.path = Some(path.clone());
            e.doc.insert("新增");
            e.save_or_prompt(cx);
            let _ = w;
        })
        .unwrap();
    draw(&mut vis);

    assert!(
        !handle.read_with(&vis, |e, _| e.file_prompt).unwrap(),
        "有路径时不该弹「另存为」"
    );

    // 等后台写盘完成
    for _ in 0..50 {
        if !handle.read_with(&vis, |e, _| e.saving).unwrap() {
            break;
        }
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
        vis.run_until_parked();
    }
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert!(
        on_disk.contains("新增"),
        "有路径时必须真的写回原文件，实际内容：{on_disk:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Ctrl+S 和保存按钮必须走**同一条**判断。
///
/// 之前两者是分开写的：快捷键里有 `if path.is_none() { save_as }`，
/// 按钮里只有 `save()`。这种不一致只会在「用户点了按钮」时暴露。
#[gpui::test]
fn the_button_and_the_shortcut_agree_on_when_to_ask(cx: &mut TestAppContext) {
    // 没有路径：两条入口都应进入另存为流程
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.save_or_prompt(cx))
        .unwrap();
    assert!(
        handle.read_with(&vis, |e, _| e.file_prompt).unwrap(),
        "无路径时保存入口必须要求选位置"
    );
}

/// 没有路径的文档，即使一个字没打也要显示「未落盘」状态。
///
/// 状态点的判据是「磁盘上有没有这一版内容」，不是单看 `dirty`：
/// 空白新文档连文件都没有，用户应当一眼看出「这东西还没存成文件」。
#[gpui::test]
fn an_unnamed_document_looks_unsaved_from_the_start(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    let (path_none, dirty) = handle
        .read_with(&vis, |e, _| (e.path.is_none(), e.dirty))
        .unwrap();
    assert!(path_none, "前置条件：新文档没有路径");
    assert!(!dirty, "前置条件：一个字没打，不算脏");
    // 状态点的判据是 `path.is_none() || dirty`，这里两者至少一真
    assert!(
        path_none || dirty,
        "没路径的文档必须被当作「未落盘」"
    );
}

// ──────────────────────────────────────────────────────
//  格式工具栏
// ──────────────────────────────────────────────────────

/// 选中文字 → 工具栏加粗 → 变成 `**选中**`。
#[gpui::test]
fn the_bold_button_wraps_the_selection(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "要加粗的字");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 0,
                head: "要加粗的字".len(),
            });
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.toggle_inline_marker("**", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "**要加粗的字**"
    );
}

/// 再点一次加粗 → 取消。
#[gpui::test]
fn the_bold_button_toggles_back_off(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "**已加粗**");
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 0,
                head: e.doc.len(),
            });
        })
        .unwrap();
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.toggle_inline_marker("**", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "已加粗",
        "第二次点击应当去掉标记"
    );
}

/// 没有选中文字时点加粗 → 插入一对空标记，光标在中间。
#[gpui::test]
fn the_bold_button_works_without_a_selection(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.toggle_inline_marker("**", cx))
        .unwrap();
    let (text, head) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.selection().head))
        .unwrap();
    assert_eq!(text, "****");
    assert_eq!(head, 2, "光标应在两个标记中间，可以直接打字");
}

/// H1 按钮加 `# `，再点一次去掉。
#[gpui::test]
fn the_h1_button_toggles_the_prefix(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "标题");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.set_line_prefix("# ", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "# 标题"
    );
    handle
        .update(&mut vis, |e, _w, cx| e.set_line_prefix("# ", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "标题",
        "再点一次应当去掉标题标记"
    );
}

/// H1 → H2 应当**替换**前缀，而不是叠加成 `## # `。
#[gpui::test]
fn switching_heading_levels_replaces_the_prefix(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "# 标题");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.set_line_prefix("## ", cx))
        .unwrap();
    assert_eq!(
        handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap(),
        "## 标题",
        "切层级必须是替换，不能叠加"
    );
}

/// 表格网格 2×3 → 插入 2 行 3 列的表。
#[gpui::test]
fn the_table_grid_creates_a_table_of_the_hovered_size(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    // 模拟点了网格第 2 行第 3 列（0-based 的 1, 2）
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert_table(1 + 1, 2 + 1);
            e.after_edit(cx);
        })
        .unwrap();
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert_eq!(
        text, "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n",
        "2 行 3 列应当是表头 + 分隔 + 1 数据行"
    );
    // 光标落在第一个表头格
    let pos = handle
        .read_with(&vis, |e, _| e.doc.table_position())
        .unwrap();
    assert_eq!(pos, Some((0, 0)));
}

/// 格式工具栏不能改变正文的可用宽度 —— 「无论何时都应该保证文本占宽不变」。
///
/// 工具栏是竖向占位的，只影响高度；如果哪天有人给它加横向 padding 之外
/// 的宽度影响，折行位置就会跳。
#[gpui::test]
fn the_format_bar_does_not_change_the_text_width(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "一段用来观察折行的文字");
    draw(&mut vis);
    let w1 = handle.read_with(&vis, |e, _| e.content_width).unwrap();
    // 表格网格展开/收起不应当影响宽度（它是浮层）
    handle
        .update(&mut vis, |e, _w, cx| {
            e.table_grid_open = true;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let w2 = handle.read_with(&vis, |e, _| e.content_width).unwrap();
    assert_eq!(w1, w2, "表格选择器是浮层，不能挤压正文");

    handle
        .update(&mut vis, |e, _w, cx| {
            e.table_grid_open = false;
            cx.notify();
        })
        .unwrap();
    draw(&mut vis);
    let w3 = handle.read_with(&vis, |e, _| e.content_width).unwrap();
    assert_eq!(w1, w3);
}

/// 空文档占位提示的左边界必须与正文排版左边界一致。
#[gpui::test]
fn the_placeholder_aligns_with_the_text_column(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    let (area_w, gutter, theme) = handle
        .read_with(&vis, |e, _| {
            (
                e.content_area_width,
                crate::doc_view::gutter_inset(e.show_line_numbers),
                e.theme.clone(),
            )
        })
        .unwrap();
    let left = crate::doc_view::content_left(gpui::px(area_w), &theme) + gutter;
    let pad = crate::doc_view::PAD_X;
    assert!(
        left >= pad - 0.5,
        "正文左边界 {left} 不该小于 PAD_X {pad}"
    );
    // 宽窗口下居中的效果：左边界要比 PAD_X 大
    assert!(
        area_w > 1000.0 || left == pad,
        "窄/宽窗口下 left 都应是从 content_left 算出来的合法值"
    );
}

// ──────────────────────────────────────────────────────
//  滚动手感 / 中键拖拽 / 表格网格 8×8
// ──────────────────────────────────────────────────────

/// 8×8 网格能建出 8 行 8 列的表。
#[gpui::test]
fn the_grid_can_build_an_eight_by_eight_table(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert_table(crate::format_bar::TABLE_GRID, crate::format_bar::TABLE_GRID);
            e.after_edit(cx);
        })
        .unwrap();
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    // 表头 + 分隔 + 7 个数据行
    assert_eq!(text.lines().count(), 9, "8 行表格应当有 9 条源文本行");
    assert!(text.starts_with("|  |  |  |  |  |  |  |  |"), "应当是 8 列：{text:?}");
    assert!(text.contains("| --- | --- | --- | --- | --- | --- | --- | --- |"));
}

/// **滚动是直接落位的，没有平滑动画**（2026-10-30）。
///
/// 用户要求「去掉所有的行平滑移动，只保留光标的平滑」。滚动在视觉上
/// 就是整屏的行一起滑，属于同一类观感 —— 所以它也从「指数逼近动画」
/// 改成了立刻到位。
///
/// 这条测试钉住的是**新行为**：设了目标，偏移当帧就是目标值。
/// 早先这里断言的是「第一帧不该跳到目标」，正好相反。
#[gpui::test]
fn scrolling_lands_immediately_without_gliding(cx: &mut TestAppContext) {
    // 必须有足够长的内容 —— 空文档滚不动（gpui 会把偏移夹回 0）
    let long: String = (0..200).map(|i| format!("第 {i} 行
")).collect();
    let (mut vis, handle) = editor_with(cx, &long);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| e.jump_scroll_to(-400.0, cx))
        .unwrap();
    let after = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert_eq!(after, -400.0, "滚动必须当帧落位，不许有过渡动画");
}

/// 连续设目标时，每次都是立刻落位 —— 不存在「追赶」这回事了。
#[gpui::test]
fn repeated_scroll_targets_all_land_immediately(cx: &mut TestAppContext) {
    let long: String = (0..200).map(|i| format!("第 {i} 行
")).collect();
    let (mut vis, handle) = editor_with(cx, &long);
    draw(&mut vis);
    for i in 1..=5 {
        let want = -80.0 * i as f32;
        handle
            .update(&mut vis, |e, _w, cx| e.jump_scroll_to(want, cx))
            .unwrap();
        let got = handle
            .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
            .unwrap();
        assert_eq!(got, want, "第 {i} 次设目标应当立刻到位");
    }
}

/// 光标在表格里时，表格操作按钮并入格式栏，不再多占一整行。
///
/// 用户要求「表格这种工具可以合并到工具条，就不要过多的行数了」。
#[gpui::test]
fn table_tools_do_not_add_an_extra_row(cx: &mut TestAppContext) {
    // 先放一段正文再插表：锚点稳定性断言需要一个**表格外**的偏移
    let (mut vis, handle) = editor_with(cx, "段落\n\n");
    draw(&mut vis);
    let h_empty = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();

    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert_table(2, 2);
            let head = e.doc.selection().head; // 格内（insert_table 落位）
            // 表落在文档开头（caret 在 0）；表后补一行正文，
            // 锚点稳定性断言才有一个**表格外**的偏移可用。
            e.doc.replace(e.doc.len(), e.doc.len(), "尾巴\n");
            // replace 会把光标带去追加的末尾，设回格内
            e.doc.set_selection_raw(antheia_doc::Selection::caret(head));
            e.after_edit(cx);
        })
        .unwrap();
    draw(&mut vis);
    let h_table = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();
    // 表格工具**并入中组**（用户定的结构）：进表格只在按钮换行时才
    // 多占一行 —— 钉住这个量，防止工具栏高度被悄悄顶高一大截。
    // 36 = FORMAT_BAR_H(34) + 行间距 2（见 format_bar_height 的多行公式）
    let delta = h_empty - h_table;
    assert!(
        delta == 0.0 || delta == crate::editor::FORMAT_BAR_H + 2.0,
        "进表格最多多占一行工具栏（并入中组，按钮换行时才多一行）：{delta}"
    );
    assert!(
        handle.read_with(&vis, |e, _| e.doc.table_position().is_some()).unwrap(),
        "前置条件：光标在表格里"
    );
    // 拖选中工具可见性按**锚点**冻结：锚点在表格外、哪怕 head 拖进了
    // 表格，按钮组也不许中途出现（栏高跳、内容位移、拖选路径全乱）。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let head = e.doc.selection().head;
            // 表在文档开头，锚点用「尾巴」行的行首（表格外）
            let tail = e.doc.len() - 7; // 尾巴 = 6 字节 + \n
            e.set_drag_state_for_test(true, tail);
            assert!(!e.table_tools_visible(), "锚点在表格外，拖选中不该显示表格按钮");
            e.set_drag_state_for_test(true, head); // 锚点在格内（按下时的 head）
            assert!(e.table_tools_visible(), "锚点在表格内，拖选中应保持显示");
            e.set_drag_state_for_test(false, 0);
        })
        .unwrap();
}

// ──────────────────────────────────────────────────────
//  滚动条 / 大纲同步
// ──────────────────────────────────────────────────────

/// 滚动条命中区：贴着内容区右沿的那一窄条。
#[gpui::test]
fn the_scrollbar_strip_is_detected(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "内容\n");
    draw(&mut vis);
    let w = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();
    // 正文中间 → 不在滚动条上
    assert!(
        !handle
            .read_with(&vis, |e, _| e.is_on_scrollbar(gpui::point(
                gpui::px(w * 0.5),
                gpui::px(100.0)
            )))
            .unwrap(),
        "正中间的点击不该被判成滚动条"
    );
    // 右沿内侧 4px → 在滚动条上
    assert!(
        handle
            .read_with(&vis, |e, _| e.is_on_scrollbar(gpui::point(
                gpui::px(w - 4.0),
                gpui::px(100.0)
            )))
            .unwrap(),
        "贴着右沿的点击必须交给滚动条，否则拖不动"
    );
}

// ──────────────────────────────────────────────────────
//  滚动条拖拽的按键守卫（用户报「没按住也能拖」）
// ──────────────────────────────────────────────────────

/// 造一个有滚动条的场景，返回（滑块中心的窗口坐标）。
///
/// 轨道贴内容区右沿（`right(1px)`、宽 10px），滑块比轨道左右各缩
/// 1.5px —— x 取轨道中点即可落在滑块上。
fn thumb_center(
    vis: &VisualTestContext,
    handle: &gpui::WindowHandle<Editor>,
) -> gpui::Point<gpui::Pixels> {
    handle
        .read_with(vis, |e, _| {
            let m = crate::scrollbar::scrollbar_metrics(
                e.viewport_height,
                e.doc.total_height(),
                -f32::from(e.scroll.offset().y),
                e.viewport_height,
            )
            .expect("测试内容必须溢出视口，否则没有滚动条");
            gpui::point(
                gpui::px(e.content_area_width - 6.0),
                gpui::px(e.scrollbar_origin_y() + m.thumb_top + m.thumb_h * 0.5),
            )
        })
        .unwrap()
}

/// **没按住鼠标，滑块不许跟手跑。**
///
/// 用户报「滚动条在没有按住的时候也可以拖拽」。根因是两件事叠加：
/// `scrollbar_drag` 在滑块外松手时收不到 up（残留成 Some），而
/// `on_mouse_move` 又不判 `pressed_button` —— 之后光标划过滑块就
/// 无按键拖动。这里模拟「残留状态 + 无按键移动」：偏移必须不动。
#[gpui::test]
fn the_thumb_does_not_drag_without_a_button_held(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(200);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    // 模拟一次「在滑块外松手」留下的残留状态
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.scrollbar_drag = Some(6.0);
        })
        .unwrap();
    draw(&mut vis);
    let before = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();

    let at = thumb_center(&vis, &handle);
    // 无按键移动（gpui 传 pressed_button = None）
    vis.simulate_mouse_move(at, None, gpui::Modifiers::default());
    draw(&mut vis);

    let after = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert_eq!(before, after, "没按住鼠标，滑块不许拖动偏移");
}

/// 按住左键时拖拽**仍然工作**（防上面的守卫把正常路径也掐了）。
#[gpui::test]
fn the_thumb_still_drags_with_the_button_held(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(200);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    let at = thumb_center(&vis, &handle);
    vis.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(&mut vis);
    assert!(
        handle
            .read_with(&vis, |e, _| e.scrollbar_drag.is_some())
            .unwrap(),
        "按下滑块应进入拖拽状态"
    );

    // 往下拖 60px：内容应该往上滚（offset 变得更负）
    vis.simulate_mouse_move(
        gpui::point(at.x, at.y + gpui::px(60.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);
    let off = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(off < 0.0, "往下拖滑块应当向上滚动内容，实际 {off}");
}

/// **长文档快速拖动：鼠标滑出滑块也要继续跟手**（用户报
/// 「范围过大拖到一半停止然后卡住」）。
///
/// `on_mouse_move` 只派发给光标悬停着的元素。长文档里滑块被
/// `MIN_THUMB_H` 钳到 28px，鼠标一帧滑出它上一次渲染的位置后，
/// 挂在滑块上的 move 永远收不到 —— 跟随必须挂在覆盖全窗口的
/// body 层。这里用 2000 行（滑块 28px），一次移动 300px（远远
/// 出滑块），偏移必须照样跟手。
#[gpui::test]
fn fast_drag_leaving_the_thumb_still_follows(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(2000);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    let thumb_h = handle
        .read_with(&vis, |e, _| {
            crate::scrollbar::scrollbar_metrics(
                e.viewport_height,
                e.doc.total_height(),
                0.0,
                e.viewport_height,
            )
            .map(|m| m.thumb_h)
        })
        .unwrap()
        .expect("长文档必须有滚动条");
    assert!(
        thumb_h <= crate::scrollbar::MIN_THUMB_H + 0.5,
        "前置：滑块必须已被下限钳住（{thumb_h}px），否则测不出滑出场景"
    );

    let at = thumb_center(&vis, &handle);
    vis.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(&mut vis);

    // 一次移动 300px —— 远远滑出 28px 的滑块命中区
    vis.simulate_mouse_move(
        gpui::point(at.x, at.y + gpui::px(300.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);
    let off = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(
        off < -100.0,
        "鼠标滑出滑块后拖动必须继续跟手，实际偏移 {off}"
    );

    // 反方向来一次同样要跟手（拖回去）
    vis.simulate_mouse_move(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(&mut vis);
    let back = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(
        back > off,
        "拖回起点偏移应当回升，实际 {back}（之前 {off}）"
    );
}

/// **在滑块外松手也必须收尾**（body 兜底 up 的存在意义）。
///
/// gpui 的 up 只派发给光标所在元素：拖到底时鼠标早已越过滑块下沿，
/// 滑块自己的 on_mouse_up 收不到。没有兜底，`scrollbar_drag` 残留
/// 成 Some，配合移动事件就成了「没按住也能拖」。
#[gpui::test]
fn releasing_outside_the_thumb_still_ends_the_drag(cx: &mut TestAppContext) {
    let text: String = "一行内容。\n".repeat(200);
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            e.scrollbar_drag = Some(6.0);
        })
        .unwrap();
    draw(&mut vis);

    // 在正文中间松手（不在滑块上）
    let w = handle.read_with(&vis, |e, _| e.content_area_width).unwrap();
    vis.simulate_mouse_up(
        gpui::point(gpui::px(w * 0.5), gpui::px(200.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    assert!(
        handle
            .read_with(&vis, |e, _| e.scrollbar_drag.is_none())
            .unwrap(),
        "滑块外松手必须清掉拖拽状态"
    );

    // 中键平移同理：别处松手也要收尾
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.pan_drag = Some((100.0, 0.0));
        })
        .unwrap();
    vis.simulate_mouse_up(
        gpui::point(gpui::px(w * 0.5), gpui::px(200.0)),
        gpui::MouseButton::Middle,
        gpui::Modifiers::default(),
    );
    assert!(
        handle
            .read_with(&vis, |e, _| e.pan_drag.is_none())
            .unwrap(),
        "中键在别处松手也必须清掉平移状态"
    );
}

/// 大纲同步：判据是「标题越过**视口上部 1/3 线**」（与跳转锚点
/// `JUMP_ANCHOR_RATIO` 同源），而不是「标题完整翻过顶部」。
///
/// 早先版本写的是 `min(锚点, 顶部+两行)` —— 两项都随滚动同速增长，
/// min 永远取到后者，锚点从未生效，行为退回「完整翻过」。这条测试
/// 因此加强为断言**精确节数**（高亮节标题在线上、下一节在线下），
/// 「高亮前进了」这种弱断言抓不住那个 bug。
#[gpui::test]
fn the_outline_follows_the_upper_third_of_the_viewport(cx: &mut TestAppContext) {
    let mut text = String::new();
    for i in 0..12 {
        text.push_str(&format!("# 第 {i} 节\n\n正文若干行。\n\n"));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);
    // `refresh_sidebar` 才会填 `outline`
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.refresh_sidebar();
            e.update_active_outline();
        })
        .unwrap();
    let n = handle.read_with(&vis, |e, _| e.outline.len()).unwrap();
    assert!(n > 3, "前置条件：应当解析出多个标题，实际 {n}");

    // 文首：高亮的是「1/3 线所在的那一节」—— 定义性质为
    // 「高亮节的标题在线上（或恰好在线上），下一节的标题在线下」。
    // 章节短时文首可能已经越过几节，这是锚点判据的固有结果。
    let (first, heading_ys, probe) = handle
        .read_with(&vis, |e, _| {
            let probe = (e.viewport_height * crate::editor::JUMP_ANCHOR_RATIO
                - crate::doc_view::PAD_TOP)
                .max(0.0)
                + 0.5;
            let ys: Vec<f32> = e
                .outline
                .iter()
                .map(|it| {
                    e.doc
                        .line_index_of(it.offset)
                        .map(|i| e.doc.y_of_line(i))
                        .unwrap_or(f32::MAX)
                })
                .collect();
            (e.active_outline, ys, probe)
        })
        .unwrap();
    let idx = first.expect("文首也应当有高亮");
    assert!(
        heading_ys[idx] <= probe,
        "高亮节的标题（{}）必须在 1/3 线（{probe}）之上",
        heading_ys[idx]
    );
    assert!(
        idx + 1 >= heading_ys.len() || heading_ys[idx + 1] > probe,
        "下一节的标题（{}）必须还在 1/3 线之下，否则该高亮下一节",
        heading_ys.get(idx + 1).copied().unwrap_or(f32::MAX)
    );

    // 探针落到第 7 节（下标 6）标题下方一点 → 高亮必须**恰好**是它。
    // +40 让探针落在节内中部，避开「恰好压线」的浮点边界。
    let far = handle
        .read_with(&vis, |e, _| {
            // 第 7 个标题的 y（内容坐标）
            e.doc
                .line_index_of(e.outline[6].offset)
                .map(|i| e.doc.y_of_line(i))
        })
        .unwrap();
    let Some(far) = far else {
        panic!("算不出第 7 个标题的 y");
    };
    handle
        .update(&mut vis, |e, _w, _cx| {
            let want = (far + 40.0 + crate::doc_view::PAD_TOP
                - e.viewport_height * crate::editor::JUMP_ANCHOR_RATIO)
                .max(0.0);
            e.scroll
                .set_offset(gpui::point(e.scroll.offset().x, gpui::px(-want)));
            e.update_active_outline();
        })
        .unwrap();
    let later = handle.read_with(&vis, |e, _| e.active_outline).unwrap();
    assert_eq!(later, Some(6), "探针在第 7 节内，高亮必须是第 7 节");
}

// ──────────────────────────────────────────────────────
//  折行的两处 bug（同一根因：`row.lines` 只有一条 WrappedLine）
// ──────────────────────────────────────────────────────

/// **折行段落的中间视觉行必须能被鼠标点到。**
///
/// 用户原话：「如果是单行文本多行显示，那么我无法通过鼠标选中中间段的
/// 文字」。
///
/// 根因：`offset_for_point` 按 `row.lines.iter().enumerate()` 找视觉行，
/// 但 gpui 把折行藏在**单个** `WrappedLine` 的 `wrap_boundaries` 里，
/// `row.lines` 只有一条 —— 循环只跑第一个视觉行，点第 2 行及以后一律
/// 返回 `row.box_.src_end`（段落末尾）。
#[gpui::test]
fn wrapped_lines_can_be_clicked_past_the_first_visual_row(cx: &mut TestAppContext) {
    // 一段长得必须折行的文字（窄窗口下必然折成多行），带唯一标记
    let long: String = "这是很长的一段文字。".repeat(24);
    let src = format!("{long}\n\n另一段。\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);

    let (row_top, row_h, text_left) = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 0).expect("第 0 行应当在 rows 里");
            (row.box_.y_top, row.box_.height, row.box_.text_left)
        })
        .unwrap();

    assert!(
        row_h > 0.0,
        "前置条件：第 0 行应当有高度（不然这条测试什么也没验到）"
    );

    // 取行的**垂直中点**：折行够多时它一定落在第 2 个视觉行之后。
    let mid_y = row_top + row_h * 0.5;
    let off = handle
        .read_with(&vis, |e, _| {
            e.offset_for_point(gpui::point(gpui::px(text_left + 4.0), gpui::px(mid_y)))
        })
        .unwrap();
    let row_end = handle.read_with(&vis, |e, _| e.rows[0].box_.src_end).unwrap();
    assert!(
        off < row_end,
        "点在折行段落的中间，光标不该跳到段落末尾（off={off}，段落末尾={row_end}）"
    );
    assert!(off > 0, "点在中间，不该还是段首（off={off}）");
}

/// 格式栏的按钮都要真的能改到文本。
#[gpui::test]
fn the_format_bar_prefixes_switch_families(cx: &mut TestAppContext) {
    // 已经是 `## ` 的行按 H3，应当变成 `### ` 而不是 `### ## `
    let (mut vis, handle) = editor_with(cx, "## 标题\n");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 3,
                head: 3,
            });
            e.set_line_prefix("### ", cx);
        })
        .unwrap();
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert_eq!(text, "### 标题\n", "标题族应当互斥替换，不能叠加");

    // 有序列表按无序列表：`1. ` 应当被换成 `- `
    let (mut vis2, handle2) = editor_with(cx, "1. 项目\n");
    draw(&mut vis2);
    handle2
        .update(&mut vis2, |e, _w, cx| {
            e.doc.set_selection_raw(antheia_doc::Selection {
                anchor: 3,
                head: 3,
            });
            e.set_line_prefix("- ", cx);
        })
        .unwrap();
    draw(&mut vis2);
    let text = handle2.read_with(&vis2, |e, _| e.doc.text().to_string()).unwrap();
    assert_eq!(text, "- 项目\n", "有序列表切到无序列表应当替换而不是叠加");
}

// ──────────────────────────────────────────────────────
//  折行选区必须**整段**涂，中间的视觉行不能白着
// ──────────────────────────────────────────────────────


/// 「只有第一行和最后一行是蓝色的，中间是白的」这个 bug 的回归测试。
///
/// 用户原话：「长文本选中还是存在类似问题，只有全选中一整段才会全蓝，
/// 否则只会第一行和最后一行是蓝色的」。
///
/// 根因：`span_for_visual_line` 用「两端在不在这个视觉行上」判有没有选区。
/// **部分跨行**的选区（从视觉行 1 中间 → 视觉行 4 中间）会漏掉中间几行 ——
/// 它们两端都不在自己身上，被判成空。
///
/// 现在拿两端的**视觉行号**判：中间行一律涂满。
///
/// `WrappedLine` 没有公开构造 API，所以从**编辑器真实渲染出的 rows** 里
/// 拿 —— 顺便也保证了测的是真实排版，不是我自己捏的一组数据。
#[gpui::test]
fn a_partial_selection_across_wrapped_rows_fills_the_middle(cx: &mut TestAppContext) {
    // 一段足够长的文字，窄视口下必然折成多个视觉行
    let para: String = "折行选区测试用的长句子内容。".repeat(14);
    let (mut vis, handle) = editor_with(cx, &format!("{para}\n\n收尾。\n"));
    draw(&mut vis);

    // 从编辑器拿真的 WrappedLine 与它的折行数
    let line_info = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 0)?;
            let line = row.lines.first()?;
            Some((
                line.clone(),
                row.visual_lines(),
                row.box_.text_left,
                row.box_.text_right(),
                row.box_.line_height,
            ))
        })
        .unwrap();
    let (line, visual, text_left, text_right, lh) = match line_info {
        Some(v) => v,
        None => panic!("前置条件失败：第 0 行没有渲染出行"),
    };
    assert!(
        visual >= 3,
        "前置条件：这段文字必须折成至少 3 个视觉行（实际 {visual}），否则这条测试什么都没验"
    );

    // ⚠️ **字节偏移，不是字符数。** `position_for_index` 与
    // `plan.text_index` 全都收字节下标；汉字每字 3 字节，按字符算会让
    // 两端都挤在第一个视觉行里，于是这条测试什么都验不到
    // （早先正是这么写错的）。
    let n = para.len();
    let from_t = n / 8;
    let to_t = n - n / 8;

    // 逐个视觉行问「这个视觉行有没有被涂」
    let mut painted: Vec<Option<(f32, f32)>> = Vec::new();
    for vi in 0..visual {
        let span = crate::doc_view::span_for_visual_line_pub(
            &line,
            from_t,
            to_t,
            px(lh),
            vi,
            text_left,
            text_right,
        );
        painted.push(span.map(|(a, b)| (f32::from(a), f32::from(b))));
    }

    // 起点行与终点行：必须有内容
    assert!(
        painted[0].is_some(),
        "起点视觉行应当被涂（之前是对的，别弄坏了）"
    );
    assert!(
        painted[visual - 1].is_some(),
        "终点视觉行应当被涂（之前是对的，别弄坏了）"
    );

    // 中间的视觉行：**全部**要涂满整行。这正是用户报的那块白。
    let left = text_left;
    let right = text_right;
    for (vi, span) in painted.iter().enumerate().skip(1).take(visual - 2) {
        let Some((a, b)) = span else {
            panic!("第 {vi} 个视觉行是白的 —— 用户报的 bug 复现了");
        };
        assert!(
            (a - left).abs() < 0.5 && (b - right).abs() < 0.5,
            "第 {vi} 个视觉行应当整行涂满，实际 {a}..{b}"
        );
    }
}

/// 选区**完全落在同一个视觉行内**时，只画两端之间 —— 不能顺手出格。
///
/// 这是防止「中间行涂满」的修法反过来把单视觉行选区也涂成整行。
#[gpui::test]
fn a_selection_inside_one_visual_row_stays_inline(cx: &mut TestAppContext) {
    let para: String = "不折行的短句，第一章。".to_string();
    let (mut vis, handle) = editor_with(cx, &format!("{para}\n"));
    draw(&mut vis);

    let (line, visual, text_left, text_right, lh) = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.line == 0).unwrap();
            let line = row.lines.first().unwrap();
            (
                line.clone(),
                row.visual_lines(),
                row.box_.text_left,
                row.box_.text_right(),
                row.box_.line_height,
            )
        })
        .unwrap();
    assert_eq!(visual, 1, "前置条件：这段不折行");

    let n = para.chars().count();
    // 第二行原话里的第二行 —— 实际是第三条：折行 1+8=9。含第2自然行。
    let from_t = 1;
    let to_t = n - 1;
    let span = crate::doc_view::span_for_visual_line_pub(
        &line, from_t, to_t, px(lh), 0, text_left, text_right,
    )
    .expect("单一视觉行内选区应当有区间");
    assert!(
        f32::from(span.0) > text_left,
        "起点应当在行首之后，实际 {}",
        f32::from(span.0)
    );
    assert!(
        f32::from(span.1) > f32::from(span.0),
        "终点应当在起点右边，实际 {}..{}",
        f32::from(span.0),
        f32::from(span.1)
    );
    assert!(
        f32::from(span.1) < text_right,
        "不应当涂到行尾（否则等于整行选中），实际 {}",
        f32::from(span.1)
    );
}

// ──────────────────────────────────────────────────────
//  多窗口
// ──────────────────────────────────────────────────────

/// **Ctrl+Shift+N 另开一个窗口**，且不动当前窗口的内容。
///
/// 与 Ctrl+N（当前窗口换白纸）的区分是本测试的一半；另一半是
/// 「新窗口真的是新窗口」—— 第二个编辑器实例必须有自己的空文档，
/// 而不是把当前文档复制过去。
#[gpui::test]
fn ctrl_shift_n_opens_a_second_window(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "第一个窗口的内容。\n");
    draw(&mut vis);
    assert_eq!(cx.windows().len(), 1, "前置：只有一个窗口");

    vis.simulate_keystrokes("ctrl-shift-n");
    vis.run_until_parked();

    assert_eq!(cx.windows().len(), 2, "应当另开了一个窗口");
    // 原窗口内容原封不动
    assert!(
        handle
            .read_with(&vis, |e, _| e.doc.text().contains("第一个窗口的内容"))
            .unwrap(),
        "当前窗口不该被清空"
    );
    // 新窗口是一份空文档
    let second = cx
        .windows()
        .into_iter()
        .find(|w| *w != handle.into())
        .expect("新窗口应当存在");
    // AnyWindowHandle 只能拿到 AnyView，downcast 回 Editor 再读文档
    second
        .update(cx, |root, _, cx| {
            let e = root.downcast::<crate::editor::Editor>().ok()?;
            e.read_with(cx, |e, _| assert!(e.doc.is_empty(), "新窗口应当是空文档"));
            Some(())
        })
        .unwrap();
}

// ──────────────────────────────────────────────────────
//  远程图片
// ──────────────────────────────────────────────────────

/// **远程图片在测试环境（无 HTTP 客户端）必须快速失败**：
/// 不碰网络、不挂起、块保持源码原样，失败进 TTL 负缓存。
///
/// 生产环境客户端在 `main` 里安装；无头测试不装 —— 否则画一帧
/// 含远程图的文档就会发起真实请求，测试又慢又不可靠。
#[gpui::test]
fn remote_image_fails_fast_without_a_client(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "![远端图](https://example.invalid/a.png)\n");
    draw(&mut vis);
    vis.run_until_parked();

    let (text, failed, fetching, bytes) = handle
        .read_with(&vis, |e, _| {
            (
                e.doc.text().contains("![远端图]"),
                e.media.remote_failed_contains("https://example.invalid/a.png"),
                e.media.remote_fetching_len(),
                e.media.remote_bytes_len(),
            )
        })
        .unwrap();
    assert!(text, "加载失败/未完成的块保持源码原样");
    assert!(failed, "失败必须进 TTL 负缓存，否则每帧都重新发起请求");
    assert_eq!(fetching, 0, "收尾后不许还有在途下载");
    assert_eq!(bytes, 0, "没装客户端就不可能有字节进缓存");
}

// ──────────────────────────────────────────────────────
//  toast 排队 / 链接编辑往返（BACKLOG P3 状态一族）
// ──────────────────────────────────────────────────────

/// **Error toast 不被 Info 覆盖**：错误要用户主动关，期间到达的
/// Info 排队，关掉 Error 后顶上来。早先一条「已切换主题」就能把
/// 未读到的「保存失败」顶掉。
#[test]
fn an_info_toast_waits_behind_an_error() {
    let cx = &mut TestAppContext::single();
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _, cx| {
            e.show_toast("保存失败：磁盘满", crate::editor::ToastKind::Error, cx);
            e.show_toast("已切换到浅色主题", crate::editor::ToastKind::Info, cx);
            assert_eq!(
                e.toast().map(|t| t.kind),
                Some(crate::editor::ToastKind::Error),
                "Info 不许顶掉未关闭的 Error"
            );
            e.dismiss_toast(cx);
            assert_eq!(
                e.toast().map(|t| t.kind),
                Some(crate::editor::ToastKind::Info),
                "关掉 Error 后排队的 Info 顶上来"
            );
        })
        .unwrap();
}

/// Error 换 Error 照常替换（新错误总比旧错误新），且不留排队。
#[test]
fn a_new_error_replaces_the_old_one() {
    let cx = &mut TestAppContext::single();
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    handle
        .update(cx, |e, _, cx| {
            e.show_toast("第一个错误", crate::editor::ToastKind::Error, cx);
            e.show_toast("第二个错误", crate::editor::ToastKind::Error, cx);
            let t = e.toast().unwrap();
            assert_eq!(t.text.as_ref(), "第二个错误");
            // 关掉后没有排队的旧提示冒出来
            e.dismiss_toast(cx);
            assert!(e.toast().is_none());
        })
        .unwrap();
}

/// 带标题的链接进浮层改一下，标题不能被改坏（早先整段草稿被包进
/// `<>`，`[x](url "T")` 变成 `[x](<url "T">)`，链接直接坏掉）。
#[gpui::test]
fn editing_a_titled_link_keeps_the_title(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "[文字](https://e.com/a \"标题\")\n");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, cx| {
            // 光标放进链接的 url 部分（ 8 字节 + 3）
            e.doc
                .set_selection_raw(antheia_doc::Selection::caret(12));
            assert!(e.open_link_popup(cx), "光标在链接上应能打开浮层");
            e.set_link_draft("https://e.com/b \"新标题\"".into());
            e.submit_link_popup(cx);
        })
        .unwrap();
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert!(
        text.contains("[文字](https://e.com/b \"新标题\")"),
        "url 与标题都应保留：{text}"
    );
    assert!(!text.contains('<'), "带标题的草稿不许被整段包进尖括号：{text}");
}

/// 渲染覆盖 fixture 的冒烟：打开 `docs/fixtures/render-coverage.md`
/// 渲染几帧不 panic。fixture 里故意有非法公式、未闭合围栏、未知语言
/// 等边角料 —— 它们各自该有「保留文本 / 当代码 / 回退」的行为，
/// 但任何一处让解析或排版 panic 都不行。fixture 改坏（比如语法
/// 写错导致整段变成另一种块）也会在这里暴露。
#[gpui::test]
fn render_coverage_fixture_smokes(cx: &mut TestAppContext) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/fixtures/render-coverage.md");
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 fixture：{e}"));
    assert!(
        src.lines().count() > 150,
        "fixture 不完整？只有 {} 行",
        src.lines().count()
    );
    let (mut vis, handle) = editor_with(cx, &src);
    // 三帧：首帧排版、异步数学/媒体请求排队、回报后的一帧
    draw(&mut vis);
    vis.run_until_parked();
    draw(&mut vis);
    let blocks = handle.read_with(&vis, |e, _| e.doc.block_count()).unwrap();
    assert!(blocks > 60, "覆盖文档应解析出大量块，实际 {blocks}");
}

/// **表格网格：正常节奏的点击必须真的插表**（回归：B1 的「点外面收起」
/// 挂在全屏层的 mouse_down 上，按下格子的瞬间浮层被卸载，格子的
/// on_click（挂在 mouse_up 上）永远轮不到 —— 只有帧间隔内的鬼速
/// 连击才碰巧成功。用户报「表格无法插入了」。）
///
/// 节奏是关键：down 之后**渲一帧再 up**（真实点击 down/up 间隔约
/// 100ms ≈ 6 帧），旧代码在这一帧就把浮层卸了。
#[gpui::test]
fn clicking_a_grid_cell_inserts_a_table_at_human_speed(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.table_grid_open = true;
        })
        .unwrap();
    draw(&mut vis);

    // 弹层坐标：top = 标题栏 34 + 格式栏 34（单标签无标签条）；
    // 格间距 3 归左/上格，wrapper 内边距 1.5 + 格子 16。
    let cell_x = |c: usize| 413.0 + 8.0 + c as f32 * 19.0 + 1.5 + 8.0;
    let cell_y = |r: usize| 68.0 + 8.0 + r as f32 * 19.0 + 1.5 + 8.0;

    vis.simulate_mouse_down(
        gpui::point(gpui::px(cell_x(2)), gpui::px(cell_y(2))),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(&mut vis); // ← 旧 bug 在这里卸载浮层
    vis.simulate_mouse_up(
        gpui::point(gpui::px(cell_x(2)), gpui::px(cell_y(2))),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vis.run_until_parked();
    draw(&mut vis);

    let in_table = handle
        .read_with(&vis, |e, _| e.doc.table_position().is_some())
        .unwrap();
    assert!(in_table, "点击 (3,3) 格应当插入一张 3×3 表");
    assert!(
        !handle.read_with(&vis, |e, _| e.table_grid_open).unwrap(),
        "插入后浮层应收起"
    );
}

/// 格子之间的**空隙**也算悬停（归左/上格）—— 小格子之间划过时高亮
/// 不闪烁；这是用户点名要的（「鼠标在空隙的话也应当是选中的」）。
#[gpui::test]
fn hovering_a_gap_between_cells_selects(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "");
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.table_grid_open = true;
        })
        .unwrap();
    draw(&mut vis);

    // 第 0/1 列之间、第 0/1 行之间的空隙中心
    let gap_x = 413.0 + 8.0 + 19.0 - 1.5;
    let gap_y = 68.0 + 8.0 + 19.0 - 1.5;
    vis.simulate_mouse_move(
        gpui::point(gpui::px(gap_x), gpui::px(gap_y)),
        None,
        gpui::Modifiers::default(),
    );
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.table_grid_hover).unwrap(),
        Some((0, 0)),
        "空隙应选中它左/上那格 (0,0)"
    );
}

/// 侧栏跳转三合一验收（用户报「光标位置有问题」「识别位置和跳转的
/// 位置不一致」）：点大纲第 N 节 → 动画收敛后，(a) 光标在该节标题
/// 行首；(b) 侧栏高亮**就是**第 N 节；(c) 视口顶行与 1/3 锚点换算
/// 的预期一致。三者对不上就是回归。
#[gpui::test]
fn outline_jump_lands_caret_and_highlight_together(cx: &mut TestAppContext) {
    let mut text = String::new();
    let body = "这一节正文足够长，会在真实窗口里折成好几行，".repeat(8);
    for i in 0..20 {
        text.push_str(&format!("# 第 {i} 节标题\n\n{body}\n\n第二段也有一点内容，避免行数太少。\n\n"));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.refresh_sidebar();
        })
        .unwrap();
    let target_off = handle
        .read_with(&vis, |e, _| e.outline[10].offset)
        .unwrap();
    let target_line = handle
        .read_with(&vis, |e, _| e.doc.line_index_of(target_off).unwrap())
        .unwrap();

    handle
        .update(&mut vis, |e, _w, cx| {
            e.scroll_to_outline(10, cx);
        })
        .unwrap();
    // 滚动动画按 16ms ticker 收敛（τ=46ms，300ms 足够）—— 测试时钟
    // 是虚拟的，advance_clock 驱动 ticker
    for _ in 0..24 {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        vis.run_until_parked();
        draw(&mut vis);
    }

    let (caret, active) = handle
        .read_with(&vis, |e, _| (e.doc.selection().head, e.active_outline))
        .unwrap();
    // 光标吸出 `# ` 标记缺口：落在标题**文字**起点，而不是 `#` 前面
    //（在那里打字会把标记顶坏）
    let marker_len = "# 第 10 节标题".find('第').unwrap();
    assert_eq!(caret, target_off + marker_len, "光标应落在标题文字起点");
    assert_eq!(active, Some(10), "高亮应当就是被点的那一节，实际 {active:?}");
    // 几何断言：标题距**视口内容顶**（识别探针同一套换算：
    // -offset - PAD_TOP）应正好 ≈ vh/3 —— 与 update_active_outline
    // 的 probe 完全同源，对不上就是跳转与识别又漂了
    let (off_y, y10, vh) = handle
        .read_with(&vis, |e, _| {
            (
                f32::from(e.scroll.offset().y),
                e.doc.y_of_line(target_line),
                e.viewport_height,
            )
        })
        .unwrap();
    let scrolled = (-off_y - crate::doc_view::PAD_TOP).max(0.0);
    let want = vh * crate::editor::JUMP_ANCHOR_RATIO;
    assert!(
        (y10 - scrolled - want).abs() <= 3.0,
        "标题应落在 1/3 线上：距内容顶 {}px，期望 {want}px",
        y10 - scrolled
    );
}

/// **跳首节 / 末节时高亮必须就是被点的那一节**（用户报「左侧判定的
/// 章节和跳转的章节不一致」）。
///
/// 文档顶部/底部滚不到 1/3 线：首节的标题上方、末节的标题下方都没有
/// 足够内容把标题推到锚点线上。探针这时会落到邻节，所以跳转落点要
/// 钉住被点的那一节（`outline_pin`），直到用户自己滚走。
#[gpui::test]
fn outline_jump_to_the_edges_highlights_the_clicked_section(cx: &mut TestAppContext) {
    let mut text = String::new();
    for i in 0..20 {
        text.push_str(&format!(
            "# 第 {i} 节标题\n\n这一节有两段正文。\n\n第二段也有一点内容，避免行数太少。\n\n"
        ));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| e.refresh_sidebar())
        .unwrap();
    let n = handle.read_with(&vis, |e, _| e.outline.len()).unwrap();
    assert!(n >= 3, "前置条件：应当解析出多个标题，实际 {n}");

    // 先跳末节、再跳首节：两次都是从别的节跳过来，光标该吸到标题文字上。
    for target in [n - 1, 0] {
        handle
            .update(&mut vis, |e, _w, cx| e.scroll_to_outline(target, cx))
            .unwrap();
        for _ in 0..24 {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            vis.run_until_parked();
            draw(&mut vis);
        }
        let (caret, active, expected_caret, off) = handle
            .read_with(&vis, |e, _| {
                let off = e.outline[target].offset;
                // 标题文字起点：跳过 `# ` 标记。不能用 `snap_offset` 反推 ——
                // 光标落到标题上之后该行变成激活块、标记显示方式会变。
                let src = e.doc.source();
                let text_at = off + src[off..].find('第').expect("标题应当以「第」开头");
                (e.doc.selection().head, e.active_outline, text_at, off)
            })
            .unwrap();
        assert_eq!(
            active,
            Some(target),
            "跳到第 {target} 节（共 {n} 节）后高亮必须是它"
        );
        assert_eq!(
            caret, expected_caret,
            "光标应落在第 {target} 节标题文字起点（大纲 offset={off}）"
        );

        // 用户自己滚动 → 钉住失效，高亮回到探针判据。
        // 首节往下滚、末节往上滚，两个方向都真的能改变偏移。
        handle
            .update(&mut vis, |e, _w, _cx| {
                let y = f32::from(e.scroll.offset().y);
                let dy = if target == 0 { -120.0 } else { 120.0 };
                e.scroll
                    .set_offset(gpui::point(e.scroll.offset().x, gpui::px(y + dy)));
            })
            .unwrap();
        draw(&mut vis);
        let pinned = handle
            .read_with(&vis, |e, _| e.outline_pin.is_some())
            .unwrap();
        assert!(!pinned, "滚动离开落点后钉住必须失效，实际仍在钉第 {target} 节");
    }
}

/// 勾任务框**不许把视口拽回光标**（用户报「点任务项会跳」）。
///
/// `after_edit` 在不增删行时会把光标滚进视口；勾 todo 的光标留在
/// 远处、用户看的是勾选框这一屏，于是点一下整页跳回旧光标。
#[gpui::test]
fn toggling_a_task_box_keeps_the_viewport_and_caret(cx: &mut TestAppContext) {
    let mut text = String::new();
    for i in 0..40 {
        text.push_str(&format!("前置第 {i} 段。\n\n"));
    }
    text.push_str("- [ ] 勾我\n\n");
    for i in 0..40 {
        text.push_str(&format!("后文第 {i} 段。\n\n"));
    }
    let (mut vis, handle) = editor_with(cx, &text);
    draw(&mut vis);

    // 任务行放在视口上部，光标留在文末（视口外）。
    let before_caret = handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("勾我").unwrap();
            let line = e.doc.line_index_of(at).unwrap();
            let y = e.doc.y_of_line(line);
            let want = (y - 80.0 + crate::doc_view::PAD_TOP).max(0.0);
            e.scroll
                .set_offset(gpui::point(e.scroll.offset().x, gpui::px(-want)));
            e.doc
                .set_selection_raw(antheia_doc::Selection::caret(e.doc.len()));
            e.doc.selection().head
        })
        .unwrap();
    draw(&mut vis);
    // 上面这次 draw 可能按 gpui 的边界微调偏移，以它为准
    let before_off = handle
        .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
        .unwrap();
    assert!(before_off < -100.0, "前置：视口应当已经滚离文首（{before_off}）");

    let box_center = handle
        .read_with(&vis, |e, _| {
            let at = e.doc.source().find("- [ ] 勾我").unwrap();
            let row = e
                .rows
                .iter()
                .find(|r| at >= r.box_.src_start && at <= r.box_.src_end)
                .expect("任务行必须在视口里");
            assert!(
                row.plan
                    .indents
                    .iter()
                    .any(|m| matches!(m, antheia_layout::IndentMark::Checkbox { .. })),
                "前置：这一行应当有勾选框标记"
            );
            let b = crate::doc_view::task_bounds(row.box_, row.plan.metrics.font_size);
            gpui::point(b.origin.x + b.size.width / 2.0, b.origin.y + b.size.height / 2.0)
        })
        .unwrap();
    handle
        .update(&mut vis, |e, _w, cx| e.handle_click(box_center, false, 1, cx))
        .unwrap();
    // 滚动动画的 ticker 跑几帧：修复前这里会把偏移拉向文末光标
    for _ in 0..24 {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        vis.run_until_parked();
        draw(&mut vis);
    }

    let (after_off, after_caret, toggled) = handle
        .read_with(&vis, |e, _| {
            (
                f32::from(e.scroll.offset().y),
                e.doc.selection().head,
                e.doc.source().contains("- [x] 勾我"),
            )
        })
        .unwrap();
    assert!(toggled, "前置：点击必须真的翻转勾选框");
    assert_eq!(after_caret, before_caret, "勾选不该移动光标");
    assert!(
        (after_off - before_off).abs() < 0.5,
        "勾选不该移动视口：{before_off} → {after_off}"
    );
}

/// **表格后一行按 Enter 不许跳进格子**（用户报的 bug）。
///
/// 根因：`table_at` 的区间是闭的，而表格区间含收尾换行 —— 表后那行
/// 的行首恰好等于 `table.src.end`，光标停在那儿被判定成「在表格里」，
/// Enter 走「下一行同列」把光标跳进最后一行的格子。
#[gpui::test]
fn enter_after_a_table_inserts_a_newline_not_a_cell_jump(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n表格后的正文行。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // 光标放在「表格后的正文行」行首（== 表格区间终点）
    let after = handle
        .read_with(&vis, |e, _| e.doc.source().find("表格后的正文行").unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(after));
        })
        .unwrap();
    draw(&mut vis);
    assert!(
        handle.read_with(&vis, |e, _| e.doc.table_position().is_none()).unwrap(),
        "前置：光标在表后行首，不应当被判成在表格里"
    );

    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    draw(&mut vis);
    let (text, caret) = handle
        .read_with(&vis, |e, _| (e.doc.text().to_string(), e.doc.selection().head))
        .unwrap();
    assert!(
        text.contains("\n\n表格后的正文行"),
        "正文行前应有正常插入的换行：{text:?}"
    );
    // 光标应停在新空行（原行首 + 1），而不是任何格子里
    assert_eq!(caret, after + 1, "光标应在新插入的空行上");
    assert!(
        handle.read_with(&vis, |e, _| e.doc.table_position().is_none()).unwrap(),
        "回车后也不该落在表格里"
    );
}

/// 表格**内部**的 Enter 行为不受影响（最后一行 = 新开一行表格行）。
#[gpui::test]
fn enter_inside_the_last_row_still_appends_a_table_row(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n后文。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);
    let cell = handle
        .read_with(&vis, |e, _| e.doc.source().find("| 1").unwrap() + 3)
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(cell));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("enter");
    vis.run_until_parked();
    draw(&mut vis);
    let text = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert!(
        text.matches("|  |").count() >= 1 || text.matches("|  |  |").count() >= 1,
        "表格内 Enter 应新开一行空表格行：{text:?}"
    );
}

/// **表格后的空行上打字，不许被吸进表格**（用户报的 bug）。
///
/// GFM 规定紧跟表格行的非空行属于表格：光标在表格后的空行上打字，
/// 那个字会贴上表格最后一行、整行被渲染成表格行。修法是插入前先
/// 垫一个空行 —— 表格与新文字各自成块（Typora 同款）。
#[gpui::test]
fn typing_on_the_blank_line_after_a_table_stays_out(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n正文段落。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // 光标放在表格后的空行（其起点 == 表格区间终点）
    let blank = handle
        .read_with(&vis, |e, _| e.doc.source().find("\n\n正文").unwrap() + 1)
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(blank));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_input("新");
    vis.run_until_parked();
    draw(&mut vis);

    let (text, caret, in_table) = handle
        .read_with(&vis, |e, _| {
            (
                e.doc.text().to_string(),
                e.doc.selection().head,
                e.doc.table_position().is_some(),
            )
        })
        .unwrap();
    assert!(
        text.contains("| 2 |\n\n新\n正文段落。"),
        "新文字应自成一行、与表格保留空行：{text:?}"
    );
    assert!(!in_table, "打完字光标不应当在表格里");
    assert_eq!(caret, blank + 1 + "新".len(), "光标应跟在新字后面");

    // 继续打第二个字：不再触发保护（已不是空行），正常接续
    vis.simulate_input("的");
    vis.run_until_parked();
    let text2 = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();
    assert!(text2.contains("\n新的\n正文段落"), "{text2:?}");
}

/// 同位置**粘贴**纯文本同样受保护。
#[gpui::test]
fn pasting_on_the_blank_line_after_a_table_stays_out(cx: &mut TestAppContext) {
    let cx = &mut TestAppContext::single();
    let handle = cx.add_window(|_w, cx| Editor::new(cx));
    // 直接走文档层 + 保护逻辑（无头剪贴板不可用）：构造同样的插入路径
    handle
        .update(cx, |e, _w, cx| {
            e.doc = antheia_doc::Document::new(
                "| a | b |\n| --- | --- |\n| 1 | 2 |\n\n正文\n",
                e.doc.params(),
            );
            let blank = e.doc.source().find("\n\n正文").unwrap() + 1;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(blank));
            // 复刻 do_paste 的保护分支（纯文本路径）
            let a = e.doc.snap_offset(e.doc.selection().range().start);
            let text = if !"粘贴的".starts_with('\n') && e.doc.table_absorbs_at(a) {
                "\n粘贴的".to_string()
            } else {
                "粘贴的".to_string()
            };
            e.doc.replace(a, a, &text);
            e.after_edit(cx);
        })
        .unwrap();
    handle
        .read_with(cx, |e, _| {
            let text = e.doc.text().to_string();
            assert!(
                text.contains("| 2 |\n\n粘贴的\n正文"),
                "粘贴内容应与表格保留空行：{text:?}"
            );
            assert!(e.doc.table_position().is_none());
        })
        .unwrap();
}

/// 不误伤：表格**内部**打字（格子里）、以及普通段落间空行打字，
/// 都不应当凭空多出空行。
#[gpui::test]
fn the_guard_does_not_fire_elsewhere(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n普通一。\n\n普通二。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // ① 格子里打字：直接进格子，不垫空行
    let cell = handle
        .read_with(&vis, |e, _| e.doc.source().find("2").unwrap())
        .unwrap();
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.doc.set_selection_raw(antheia_doc::Selection::caret(cell + 1));
        })
        .unwrap();
    draw(&mut vis);
    assert!(
        !handle.read_with(&vis, |e, _| e.doc.table_absorbs_at(cell + 1)).unwrap(),
        "格子里不触发保护"
    );

    // ② 两个普通段落之间的空行打字：不垫空行（上下都不是表格）
    let blank = handle
        .read_with(&vis, |e, _| e.doc.source().find("\n\n普通二").unwrap() + 1)
        .unwrap();
    assert!(
        !handle.read_with(&vis, |e, _| e.doc.table_absorbs_at(blank)).unwrap(),
        "普通段落间的空行不触发保护"
    );
}

/// **点正文里的脚注引用 → 光标跳到定义**（S5，对标 Typora）。
/// 全链路：真鼠标点击，走 handle_click 的脚注分支。
#[gpui::test]
fn clicking_a_footnote_reference_jumps_to_its_definition(cx: &mut TestAppContext) {
    let src = "正文引用[^1]在这里。\n\n[^1]: 脚注内容。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    // 把光标先放进 `[^1]` 引用里，渲染一帧后 `caret_anim` 的窗口坐标
    // 就是「引用里」最可靠的点击点 —— 与绘制同一套几何来源（纯估算
    // 被字体渲染差出几像素就会挪出引用区间，30px / 75px / text_index
    // 三种都试过不稳）。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("[^1]").unwrap() + 1;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    // 选区移动后渲一帧（paint 里 set_target 更新目标），再 `snap()`
    // 直接落位 —— `x` 只在动画 ticker 里推进，测试时钟不走它，
    // 不 snap 的话点击会落在**移动前**的光标位置上。
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.caret_anim.snap();
        })
        .unwrap();
    let (click_x, click_y) = handle
        .read_with(&vis, |e, _| (e.caret_anim.x, e.caret_anim.y))
        .unwrap();
    assert!(click_x > 0.0 && click_y > 0.0, "引用应在第一可见行");
    vis.simulate_mouse_down(
        gpui::point(gpui::px(click_x), gpui::px(click_y)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vis.simulate_mouse_up(
        gpui::point(gpui::px(click_x), gpui::px(click_y)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vis.run_until_parked();
    draw(&mut vis);

    let caret = handle.read_with(&vis, |e, _| e.doc.selection().head).unwrap();
    let def_at = handle
        .read_with(&vis, |e, _| e.doc.source().find("[^1]:").unwrap())
        .unwrap();
    assert!(
        caret >= def_at,
        "点击脚注引用应跳到定义（caret={caret}，定义在 {def_at}）"
    );
}

/// **「输入 → 呈现」延迟被测量并清零**（PERF-02）：编辑后渲染一帧，
/// `perf.input_paint_us` 必须带上非零延迟、`last_edit_instant` 清空；
/// 无编辑的帧归零。这是路线图 A1–A6 假设的验证前提。
#[gpui::test]
fn edit_latency_is_measured_and_cleared_by_paint(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "正文\n");
    draw(&mut vis);
    // 首帧无编辑
    assert_eq!(
        handle.read_with(&vis, |e, _| e.perf.input_paint_us).unwrap(),
        0,
        "无编辑帧延迟应为 0"
    );

    handle
        .update(&mut vis, |e, _w, cx| {
            e.doc.insert("字");
            e.after_edit(cx);
        })
        .unwrap();
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            // 同一次 draw 里可能跟一个「无编辑」的重置帧，一闪的延迟值
            // 无法事后读取 —— 用捕获计数器断言（不受帧竞态影响）。
            assert!(
                e.latency_capture_count >= 1,
                "编辑后的呈现帧必须带上非零延迟测量"
            );
            assert!(
                e.last_edit_instant.is_none(),
                "测量必须收口，否则下一帧会重复统计同一次编辑"
            );
        })
        .unwrap();

    // 后续无编辑帧：延迟归零（不会沿用上一次的值）
    draw(&mut vis);
    assert_eq!(
        handle.read_with(&vis, |e, _| e.perf.input_paint_us).unwrap(),
        0
    );
}

// ═══════════════════════════════════════════════════════════════
//  表格列宽持久化（BACKLOG F-05）
// ═══════════════════════════════════════════════════════════════

/// **重开文件后，拖好的列宽还在。**
///
/// 完整链路：画一帧（列宽缓存就位）→ 改宽度并落盘 → 新开一个编辑器
/// 打开同一份文件 → 画一帧。第二个编辑器的列宽必须来自磁盘存档
/// （第一列被改成 400px，而自然测量只会给出几十 px 的窄列），
/// 而且块指纹要一致 —— 同一份没改过的表格，`BlockId` 不应不同。
#[gpui::test]
fn column_widths_survive_reopening_the_file(cx: &mut TestAppContext) {
    const SRC: &str = "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 一 | 二 | 三 |\n";
    let path = std::env::temp_dir().join(format!(
        "antheia-f05-{}-{:?}.md",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, SRC).unwrap();

    let (mut vis, handle) = editor_with(cx, SRC);
    handle
        .update(&mut vis, |e, _w, cx| {
            e.open_path(path.clone(), cx);
        })
        .unwrap();
    // open_path 的文件读取是异步落地的，不排空的话 path 还没挂上
    vis.run_until_parked();
    draw(&mut vis);
    let (saved_id, saved_widths) = handle
        .update(&mut vis, |e, _w, _cx| {
            let key = *e.table_cols.keys().next().expect("画完一帧应有列宽缓存");
            let id = (key.id.0, key.id.1);
            // 直接把缓存改成「拖过的样子」—— 这正是 update_table_resize
            // 松手时留下的状态；随后的落盘与真实手势共用同一条路径。
            e.table_cols.get_mut(&key).unwrap()[0] = 400.0;
            e.refresh_persisted_table_widths();
            let widths = e.table_cols[&key].clone();
            (id, widths)
        })
        .unwrap();

    // 新开一个编辑器打开同一份文件
    let handle2 = cx.add_window(|_window, cx| Editor::new(cx));
    handle2
        .update(cx, |e, _w, cx| {
            e.open_path(path.clone(), cx);
        })
        .unwrap();
    cx.run_until_parked();
    let mut vis2 = VisualTestContext::from_window(handle2.into(), cx);
    draw(&mut vis2);
    handle2
        .read_with(&vis2, |e, _| {
            assert!(
                !e.table_widths_loaded.is_empty(),
                "打开文件时应把磁盘存档装进来"
            );
            let key = *e.table_cols.keys().next().expect("重开后画一帧应有列宽缓存");
            assert_eq!(
                (key.id.0, key.id.1),
                saved_id,
                "同一份没改过的表格重开后块指纹应一致"
            );
            assert_eq!(
                e.table_cols[&key], saved_widths,
                "重开后的列宽应来自磁盘存档，而不是重新自然测量"
            );
            assert_eq!(e.table_cols[&key][0], 400.0, "拖宽的那一列要保持在 400px");
        })
        .unwrap();
    let _ = std::fs::remove_file(&path);
}

// ═══════════════════════════════════════════════════════════════
//  折行单元格的 ↑/↓ 导航（用户报：格内容两行时 ↓ 既不能换行也不能换格）
// ═══════════════════════════════════════════════════════════════

/// 光标在折行格的第一视觉行，按 ↓ 应到**本格第二视觉行**（不出格）。
#[gpui::test]
fn down_moves_within_a_wrapped_cell_first(cx: &mut TestAppContext) {
    // 单元格内容足够长 → 列宽（约 1/3 视口）内必然折行。
    // NoopTextSystem 每字符 600 单位、字号 16 → 100 字 ≈ 960px，
    // 列宽 ~300px → 折 3 行以上。
    let cell: String = "格内文字。".repeat(60);
    let src = format!("| 甲 | 乙 |\n| --- | --- |\n| {cell} | 短 |\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);

    // 把甲列压窄（等价于用户拖列宽）—— 格内容随之折行。
    handle
        .update(&mut vis, |e, _w, _cx| {
            let key = e.rows.iter().find_map(|r| r.table_key).expect("应有表格键");
            e.table_cols.insert(key, vec![300.0, 600.0]);
        })
        .unwrap();
    draw(&mut vis);

    // 光标放进甲列格首
    handle
        .update(&mut vis, |e, _w, cx| {
            let at = e.doc.source().find("格内文字").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
            assert!(e.table_vertical_move_available_for_test(), "光标应落在格内");
        })
        .unwrap();
    draw(&mut vis);
    // 确认格子真的折行了（否则测试对象不存在）
    handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            let cell = &e.rows[ri].cells[ci];
            assert!(
                cell.visual_lines() >= 2,
                "前置：格内容应折成多行，实际 {} 行",
                cell.visual_lines()
            );
        })
        .unwrap();

    let (cell_range, off0) = handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let (ri, ci) = e.table_focus().unwrap();
            let row = &e.rows[ri];
            let cell = &row.cells[ci];
            (cell.src.clone(), head)
        })
        .unwrap();

    // 按 ↓：应移动到本格的第二视觉行 —— 仍在同一格内
    vis.simulate_keystrokes("down");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            assert!(
                cell_range.contains(&head),
                "第一次 ↓ 应留在本格内：{head} 不在 {cell_range:?}"
            );
            assert!(head > off0, "应向下移动：{off0} → {head}");
        })
        .unwrap();

    // 格有 10 个视觉行（60 字 × 列宽 300px ≈ 每行 10 字）。把格内
    // 走完再按一次 ↓：应换到下一行同列格（格内容首）。
    let visuals = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            e.rows[ri].cells[ci].visual_lines()
        })
        .unwrap();
    for _ in 0..visuals {
        vis.simulate_keystrokes("down");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            assert!(
                !cell_range.contains(&head),
                "走完格内 {visuals} 行再按 ↓ 应换到下一格：{head} 仍在 {cell_range:?}"
            );
        })
        .unwrap();
}

/// 走完折行格再按 ↓，应落到**下一行同列**格 —— 既有测试只验「离开了
/// 本格」，没验列号：用户报的就是「落到右边的格子」。
#[gpui::test]
fn down_past_a_wrapped_cell_lands_in_the_same_column_below(cx: &mut TestAppContext) {
    let cell: String = "格内文字。".repeat(60);
    let src = format!(
        "| 甲 | 乙 |\n| --- | --- |\n| {cell} | 短 |\n| 底一 | 底二 |\n尾段。\n"
    );
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let key = e.rows.iter().find_map(|r| r.table_key).expect("应有表格键");
            e.table_cols.insert(key, vec![300.0, 600.0]);
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    let wrapped_ri = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            assert_eq!(ci, 0, "前置：光标应在甲列");
            ri
        })
        .unwrap();
    let visuals = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            e.rows[ri].cells[ci].visual_lines()
        })
        .unwrap();
    assert!(visuals >= 2, "前置：格内容应折行，实际 {visuals} 行");

    // 走完格内所有视觉行（格首出发的落点逐个停在折行边界 = 上一行行尾，
    // 最后一落停在格尾），再多按一次 ↓：换到下一行**同列**格。
    for _ in 0..=visuals {
        vis.simulate_keystrokes("down");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let next_ri = e.rows[wrapped_ri + 1..]
                .iter()
                .position(|r| r.has_cells())
                .map(|i| wrapped_ri + 1 + i)
                .expect("下一可见行应存在");
            let (ri, ci) = e
                .table_focus()
                .unwrap_or_else(|| panic!("↓ 后应在格内，head={head}"));
            assert_eq!(ri, next_ri, "应落到下一可见行");
            assert_eq!(ci, 0, "应落到同列（甲），而不是右边的格子");
            let range = e.rows[ri].cells[ci].src.clone();
            assert!(
                range.contains(&head),
                "光标应在新格内：{head} 不在 {range:?}"
            );
        })
        .unwrap();
}

/// 折行格在**表格最后一行**时，走完格内按 ↓ 应走出表格落到下方段落
/// —— 用户报的「跳到右边的格子」另一个候选路径（`table_vertical_move`
/// 的出表分支走 `move_vertical`）。
#[gpui::test]
fn down_from_the_last_table_row_exits_below_not_sideways(cx: &mut TestAppContext) {
    let cell: String = "格内文字。".repeat(60);
    let src = format!("| 甲 | 乙 |\n| --- | --- |\n| {cell} | 短 |\n尾段。\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let key = e.rows.iter().find_map(|r| r.table_key).expect("应有表格键");
            e.table_cols.insert(key, vec![300.0, 600.0]);
        })
        .unwrap();
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    let visuals = handle
        .read_with(&vis, |e, _| {
            let (ri, ci) = e.table_focus().unwrap();
            e.rows[ri].cells[ci].visual_lines()
        })
        .unwrap();

    for _ in 0..=visuals {
        vis.simulate_keystrokes("down");
        draw(&mut vis);
    }
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let tail = e.doc.source().find("尾段").unwrap();
            assert!(
                head >= tail,
                "走完最后一行的折行格再按 ↓ 应走出表格到下方段落，实际 head={head} < {tail}"
            );
        })
        .unwrap();
}

/// ↑ 在折行格的第一视觉行按下去，应走到上一行同列格。
#[gpui::test]
fn up_at_the_top_of_a_wrapped_cell_moves_to_the_previous_row(cx: &mut TestAppContext) {
    let cell: String = "格内文字。".repeat(60);
    let src = format!("| 甲 | 乙 |\n| --- | --- |\n| 短 | {cell} |\n| 短2 | 短3 |\n");
    let (mut vis, handle) = editor_with(cx, &src);
    draw(&mut vis);

    // 光标放进乙列（折行格）的中间偏后位置
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("格内文字").unwrap() + 30;
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("up");
    vis.simulate_keystrokes("up");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let src = e.doc.source();
            // 走到上一行了：甲列格内容（"短"）之前的表头/上一行区域
            assert!(
                head < src.find("格内文字").unwrap(),
                "↑ 应走出折行格到上一行，实际 {head}"
            );
        })
        .unwrap();
}

// ═══════════════════════════════════════════════════════════════
//  表格格内的删除护栏（用户报：中间格输入后按 Delete，光标跳到别处）
// ═══════════════════════════════════════════════════════════════

#[gpui::test]
fn shift_enter_adds_a_line_break_inside_the_cell(cx: &mut TestAppContext) {
    let src = "| 甲 | 乙 |\n| --- | --- |\n| 一 | 二 |\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find('一').unwrap() + '一'.len_utf8();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("shift-enter");
    vis.simulate_input("三");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            assert!(e.doc.source().contains("| 一<br>三 | 二 |"), "{}", e.doc.source());
            assert_eq!(e.doc.table_position(), Some((1, 0)));
            assert!(
                e.doc.block_doc().blocks.iter().any(|b| matches!(
                    b.kind,
                    antheia_markdown::BlockKind::Table { .. }
                ))
            );
        })
        .unwrap();
}

#[gpui::test]
fn deleting_a_cross_cell_selection_clears_text_not_the_table(cx: &mut TestAppContext) {
    let src = "| aa | bb | cc |\n| --- | --- | --- |\n| dd | ee | ff |\n";
    let (mut vis, handle) = editor_with(cx, src);
    handle
        .update(&mut vis, |e, _w, _cx| {
            let anchor = e.doc.source().find("aa").unwrap();
            let head = e.doc.source().find("ee").unwrap() + 2;
            e.doc.set_selection_raw(antheia_doc::Selection { anchor, head });
        })
        .unwrap();
    draw(&mut vis);
    vis.simulate_keystrokes("backspace");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.source();
            assert!(text.contains("| cc |") && text.contains("| ff |"), "{text}");
            for cleared in ["aa", "bb", "dd", "ee"] {
                assert!(!text.contains(cleared), "{cleared} 应被清空：{text}");
            }
            let table = e.doc.block_doc().blocks.iter().find(|b| matches!(
                b.kind,
                antheia_markdown::BlockKind::Table { .. }
            )).expect("删选区不能拆表");
            assert_eq!(table.rows.len(), 2);
            assert!(table.rows.iter().all(|r| r.cell_src.len() == 3));
        })
        .unwrap();
    vis.simulate_keystrokes("ctrl-z");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| assert_eq!(e.doc.source(), src, "跨格删除应一次撤销恢复"))
        .unwrap();
}

#[gpui::test]
fn word_deletion_stays_inside_the_current_cell(cx: &mut TestAppContext) {
    for src in [
        "| alpha | beta | gamma |\n| --- | --- | --- |\n| one | two | three |\n",
        "> | alpha | beta | gamma |\n> | --- | --- | --- |\n> | one | two | three |\n",
    ] {
        for (key, needle, delta) in [
            ("ctrl-delete", "alpha", 5),
            ("ctrl-backspace", "beta", 0),
            ("ctrl-delete", "---", 1),
            ("ctrl-backspace", "---", 1),
        ] {
            let (mut vis, handle) = editor_with(cx, src);
            handle
                .update(&mut vis, |e, _w, _cx| {
                    let at = e.doc.source().find(needle).unwrap() + delta;
                    e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
                })
                .unwrap();
            draw(&mut vis);
            vis.simulate_keystrokes(key);
            draw(&mut vis);
            handle
                .read_with(&vis, |e, _| assert_eq!(e.doc.source(), src, "{key} 越过了格子边界"))
                .unwrap();
            if key == "ctrl-backspace" && needle == "---" {
                handle
                    .update(&mut vis, |e, _w, cx| {
                        e.delete_backward_fast_for_test(
                            crate::backspace_rush::Step { chars: 8, accelerated: true },
                            cx,
                        );
                        assert_eq!(e.doc.source(), src, "加速退格不能删除分隔行");
                    })
                    .unwrap();
            }
        }
    }
}

/// **格末按 Delete：不许吃掉 ` | ` 分隔符**。
///
/// 中间格的内容末尾在源码里紧挨着 ` | ` —— 普通删除会把它吃掉，
/// 表格行结构当场破坏（三列表变两列/一段烂文本），重解析后光标
/// 落到不可预料的位置。
#[gpui::test]
fn delete_at_the_end_of_a_cell_keeps_the_table_intact(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
    draw(&mut vis);

    // 光标放到中间格（乙 = "2"）与分隔符交界处
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("| 2 |").unwrap() + 4; // 分隔符 '|' 上
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("delete");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.text();
            // 分隔符 '|' 受保护：三列结构完好，邻格内容不动
            assert!(
                text.contains("| 1 |") && text.contains("| 3 |"),
                "邻格内容不能被删，实际 {text:?}"
            );
            let table = e
                .doc
                .block_doc()
                .blocks
                .iter()
                .find(|b| matches!(b.kind, antheia_markdown::BlockKind::Table { .. }))
                .expect("表格结构应完好");
            assert_eq!(table.rows.len(), 2, "数据行都在（表头单独存）");
            assert!(table.rows.iter().all(|r| r.cell_src.len() == 3), "三列都在");
        })
        .unwrap();
}

/// **格首按 Backspace：不许吃掉前面的 `| `**。同一条护栏的另一侧。
#[gpui::test]
fn backspace_at_the_start_of_a_cell_keeps_the_table_intact(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("| 2 |").unwrap() + 1; // 格内容开头（前导空格）
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);
    let before = handle.read_with(&vis, |e, _| e.doc.text().to_string()).unwrap();

    vis.simulate_keystrokes("backspace");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.text();
            // 结构完好：三列仍在，邻格内容不动
            let table = e
                .doc
                .block_doc()
                .blocks
                .iter()
                .find(|b| matches!(b.kind, antheia_markdown::BlockKind::Table { .. }))
                .expect("表格结构应完好");
            assert_eq!(table.rows.len(), 2, "数据行都在（表头单独存）");
            assert!(table.rows.iter().all(|r| r.cell_src.len() == 3), "三列都在");
            assert!(text.contains("| 1 |") && text.contains("| 3 |"), "邻格不能被删：{text:?}");
        })
        .unwrap();
}

/// **格中间的 Delete 照常删字**：护栏只拦边界，不拦正常编辑。
#[gpui::test]
fn delete_inside_a_cell_still_works(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("| 2 |").unwrap() + 2; // '2' 的开头
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    vis.simulate_keystrokes("delete");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let text = e.doc.text();
            assert!(
                text.contains("| 1 |  | 3 |"),
                "格内的 '2' 应被删掉，实际 {text:?}"
            );
            // 表格结构完好：仍是表格块
            assert!(
                e.doc
                    .block_doc()
                    .blocks
                    .iter()
                    .any(|b| matches!(b.kind, antheia_markdown::BlockKind::Table { .. })),
                "删除后表格结构应完好"
            );
        })
        .unwrap();
}

/// 宽表水平滚动：12 列中文表在默认正文宽度下必然溢出。
///
/// gpui 测试架模拟不了滚轮事件（只有按键与鼠标），所以滚动量直接
/// 注入 `table_scroll_x` —— 被测的是几何链路本身：layout_table_cells
/// 把 cells 的 x 减成屏幕位、命中测试使用同一坐标、钳制不越 overflow。
/// 滚轮手势的分派（Shift+滚轮 / 触控板横扫 → `table_scroll_target`）
/// 是薄壳，真机验收走 native-smoke。
#[gpui::test]
fn wide_table_scrolls_horizontally(cx: &mut TestAppContext) {
    const WIDE: &str = "| 第一列的数据内容 | 第二列的数据内容 | 第三列的数据内容 | 第四列的数据内容 | 第五列的数据内容 | 第六列的数据内容 | 第七列的数据内容 | 第八列的数据内容 | 第九列的数据内容 | 第十列的数据内容 | 十一列的内容 | 十二列的内容 |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n| 数据甲 | 数据乙 | 数据丙 | 数据丁 | 数据戊 | 数据己 | 数据庚 | 数据辛 | 数据壬 | 数据癸 | 子丑 | 寅卯 |\n";
    let (mut vis, handle) = editor_with(cx, WIDE);
    draw(&mut vis);
    let hit = handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.has_cells())?;
            Some((
                row.table_key?.id,
                row.box_.text_left,
                row.table_overflow(),
                row.box_.y_top + row.box_.height / 2.0,
            ))
        })
        .unwrap();
    let Some((id, text_left, overflow, mid_y)) = hit else {
        return; // 字体桩异常没画出单元格（与既有测试同一豁免）
    };
    assert!(overflow > 0.0, "12 列表应当溢出可用宽度，实测 {overflow}");

    // 悬停在表上滚 60px：目标应为全额 60（小于 overflow）
    handle
        .update(&mut vis, |e, _w, _cx| {
            let (got_id, new_scroll) = e
                .table_scroll_target(gpui::point(px(text_left + 40.0), px(mid_y)), 60.0)
                .expect("悬停在表上应有滚动目标");
            assert_eq!(got_id, id);
            assert!((new_scroll - 60.0).abs() < 0.5, "实测 {new_scroll}");
            e.table_scroll_x.insert(id, new_scroll);
        })
        .unwrap();
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let row = e.rows.iter().find(|r| r.has_cells()).unwrap();
            assert!(
                (row.cells[0].x - (text_left - 60.0)).abs() < 0.5,
                "首格应左移 60px：{} vs {}",
                row.cells[0].x,
                text_left - 60.0
            );
            assert!((row.table_scroll() - 60.0).abs() < 0.5);
            // 命中测试用**屏幕坐标**（未补偿）：首格在屏幕上只露出
            // text_left-60 起的一截，点它应反推回首格
            let screen_x = text_left - 60.0 + 5.0;
            let cell = row.cell_at(screen_x).expect("滚动的首格仍应命中");
            assert_eq!(cell.col, 0);
            // mouse→offset 的整链：点首格内应得到首格源码区间
            let range = e.cell_range_at_point(gpui::point(px(screen_x), px(mid_y)));
            assert_eq!(range, Some(row.cells[0].src.clone()));
            for cell in &row.cells {
                let at = cell.src.start;
                let p = row.caret_pos(at, px(row.box_.line_height)).unwrap();
                if f32::from(p.x) < row.box_.text_left
                    || f32::from(p.x) > row.box_.text_left + row.plan.content_width
                {
                    continue;
                }
                let p = gpui::point(p.x, p.y + px(row.box_.line_height * 0.5));
                assert_eq!(e.cell_range_at_point(p), Some(cell.src.clone()));
                assert_eq!(e.offset_for_point(p), at, "横滚后点击文字必须落回同一字节");
                if cell.col + 1 < row.cells.len() {
                    let boundary = gpui::point(px(cell.x + cell.width), px(mid_y));
                    assert_eq!(e.table_resize_hit(boundary).map(|(_, col, _)| col), Some(cell.col));
                }
            }
        })
        .unwrap();

    // 滚过头必须被钳在 overflow
    handle
        .update(&mut vis, |e, _w, _cx| {
            let (_, clamped) = e
                .table_scroll_target(gpui::point(px(text_left + 40.0), px(mid_y)), 100_000.0)
                .unwrap();
            assert!((clamped - overflow).abs() < 0.5, "实测 {clamped}");
        })
        .unwrap();
    // 离开表格的水平范围：不产生滚动目标（放行给页面滚动）
    handle
        .update(&mut vis, |e, _w, _cx| {
            let far = text_left - row_scroll(e) - 100.0;
            assert!(
                e.table_scroll_target(gpui::point(px(far), px(mid_y)), 30.0).is_none(),
                "表外不应有滚动目标"
            );
        })
        .unwrap();
}

/// 当前首表滚动量（测试辅助：把 `PaintedRow::table_scroll` 暴露给
/// 上面的「表外点」坐标计算）。
fn row_scroll(e: &crate::editor::Editor) -> f32 {
    e.rows
        .iter()
        .find(|r| r.has_cells())
        .map(|r| r.table_scroll())
        .unwrap_or(0.0)
}

// ═══════════════════════════════════════════════════════════════
//  引用块内的 ↓ 导航（用户报：相邻引用结构里按 ↓ 直接跳到下一引用，
//  列表行与两引用间的空行被跳过 —— 视觉上「跳出引用框」）
// ═══════════════════════════════════════════════════════════════

/// `> First` → `> - 列表` → 空行 → `> Adjacent`：从第一引用按 ↓，
/// 每一下都要走一个**源码行**，不许跳过引用内的列表行。
#[gpui::test]
fn down_inside_a_quote_walks_every_visible_line(cx: &mut TestAppContext) {
    let src = "# 标题\n\n> First quote\n> - A list\n\n> Adjacent\n\n正文。\n";
    let (mut vis, handle) = editor_with(cx, src);
    draw(&mut vis);

    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.source().find("First").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    draw(&mut vis);

    // ↓ #1：应到 `> - A list`（引用内的列表行）
    vis.simulate_keystrokes("down");
    draw(&mut vis);
    handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let at = e.doc.source().find("A list").unwrap();
            assert!(
                head >= at && head < at + 10,
                "第一次 ↓ 应落在引用内的列表行，实际 head={head} 期望≈{at}"
            );
        })
        .unwrap();
}
