//! 回车焦点闪跳的复现与验收（用户报：长文档两段之间按回车，
//! 视口整体跳到下半部分；继续按换行，段落先飘再移）。
//!
//! 手段：真实编辑器 + 真实长文档，记录按回车前后**每一帧**的滚动
//! 偏移。验收判据：光标可见性不变的前提下，单次回车引起的滚动
//! 变化不得超过一行行高的两倍 —— 跳到下半部分是几十行的跳变，
//! 一测便知。

use antheia_doc::Document;
use gpui::{px, point, TestAppContext, VisualTestContext};

use crate::editor::Editor;

fn wrapped_long_doc(paragraphs: usize) -> String {
    // 每段 200 字：NoopTextSystem 每字符 600 单位步进、字号 16 →
    // 单段约 1900px 宽，在 1024 默认视口里必然折 2-3 行 ——
    // 无头环境也能真实触发「折行上报 → 几何修正」这条链路。
    let body: String = "这一段写得足够长，长到一定会在窗口里折行，".repeat(8);
    (0..paragraphs)
        .map(|i| format!("第 {i} 段：{body}

"))
        .collect()
}

fn editor_with(cx: &mut TestAppContext, src: &str) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
    let handle = cx.add_window(|_window, cx| Editor::new(cx));
    handle
        .update(cx, |e, window, cx| {
            e.doc = Document::new(src, e.doc.params());
            e.pending_focus = false;
            e.focus.focus(window);
            cx.notify();
        })
        .unwrap();
    let mut vis = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..3 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    (vis, handle)
}

#[gpui::test]
fn caret_follow_finishes_in_a_paragraph_taller_than_the_viewport(cx: &mut TestAppContext) {
    let src = "长段落里的光标只需要保证所在视觉行可见。".repeat(160);
    let (mut vis, handle) = editor_with(cx, &src);
    handle.update(&mut vis, |e, _w, cx| {
        let at = src.char_indices().nth(300).unwrap().0;
        e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        e.scroll_caret_into_view(cx);
    }).unwrap();
    for _ in 0..4 {
        vis.update(|window, cx| { let _ = window.draw(cx); });
    }
    handle.update(&mut vis, |e, _w, _cx| {
        assert!(e.doc.line_height_of(0) > e.viewport_height);
        assert!(!e.scroll_follow_pending, "光标可见后不能继续等待整段进入视口");
        let offset = e.scroll.offset();
        e.scroll.set_offset(point(offset.x, offset.y - px(80.0)));
    }).unwrap();
    let offset = handle.read_with(&vis, |e, _| e.scroll.offset()).unwrap();
    for _ in 0..2 {
        vis.update(|window, cx| { let _ = window.draw(cx); });
    }
    assert_eq!(handle.read_with(&vis, |e, _| e.scroll.offset()).unwrap(), offset);
}

#[gpui::test]
fn deleting_a_dialogue_blank_line_keeps_the_view_anchor(cx: &mut TestAppContext) {
    let src: String = (0..70)
        .map(|i| format!("**阿强**（紧张）：这是第 {i} 段对话，排版保持为连续的长文档内容。\n\n"))
        .collect();
    let (mut vis, handle) = editor_with(cx, &src);
    let blank = src.find("\n\n**阿强**（紧张）：这是第 30 段").unwrap() + 1;
    handle.update(&mut vis, |e, _w, cx| {
        let line = e.doc.line_index_of(blank).unwrap();
        e.scroll.set_offset(point(e.scroll.offset().x, px(-e.doc.y_of_line(line))));
        e.doc.set_selection_raw(antheia_doc::Selection::caret(blank));
        cx.notify();
    }).unwrap();
    for _ in 0..4 {
        vis.update(|window, cx| { let _ = window.draw(cx); });
    }
    let caret_y = handle.read_with(&vis, |e, _| {
        let caret = e.doc.selection().head;
        e.rows.iter().find(|r| r.plan.src.start <= caret && caret <= r.plan.src.end)
            .and_then(|r| r.caret_pos(caret, px(r.box_.line_height)))
            .map(|p| f32::from(p.y)).unwrap()
    }).unwrap();
    handle.update(&mut vis, |e, _w, cx| {
        e.doc.set_selection_raw(antheia_doc::Selection::caret(blank));
        assert!(e.doc.delete_forward());
        e.after_edit(cx);
    }).unwrap();
    for _ in 0..4 {
        vis.update(|window, cx| { let _ = window.draw(cx); });
    }
    handle.read_with(&vis, |e, _| {
        let caret = e.doc.selection().head;
        let next_caret_y = e.rows.iter().find(|r| r.plan.src.start <= caret && caret <= r.plan.src.end)
            .and_then(|r| r.caret_pos(caret, px(r.box_.line_height)))
            .map(|p| f32::from(p.y)).unwrap();
        assert!((next_caret_y - caret_y).abs() < 0.75,
            "删掉台词间空行后光标偏移：{caret_y:.2} -> {next_caret_y:.2}");
    }).unwrap();
}

#[gpui::test]
fn repeated_blank_enters_scroll_by_exactly_one_line(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, &wrapped_long_doc(80));
    handle
        .update(&mut vis, |e, _w, cx| {
            let end = e.doc.len();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(end));
            e.scroll_caret_into_view(cx);
        })
        .unwrap();
    for _ in 0..5 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    for step in 0..6 {
        let (before, line_h) = handle
            .read_with(&vis, |e, _| {
                let head = e.doc.selection().head;
                let line = e.doc.line_index_of(head).unwrap();
                (f32::from(e.scroll.offset().y), e.doc.line_height_of(line))
            })
            .unwrap();
        vis.simulate_keystrokes("enter");
        for frame in 0..4 {
            vis.run_until_parked();
            vis.update(|window, cx| {
                let _ = window.draw(cx);
            });
            let now = handle
                .read_with(&vis, |e, _| f32::from(e.scroll.offset().y))
                .unwrap();
            assert!(
                (now - (before - line_h)).abs() <= 0.75,
                "第 {} 个空行第 {frame} 帧应只滚动一行：{before:.2} → {now:.2}，行高 {line_h:.2}",
                step + 1
            );
        }
    }
}

#[gpui::test]
fn enter_between_paragraphs_does_not_jump_the_view(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, &wrapped_long_doc(120));
    let vh = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();

    // 光标放到第 60 段的开头（文档中部）
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.text().find("第 60 段").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    // 把光标行滚进视口并稳定几帧
    handle
        .update(&mut vis, |e, _w, cx| {
            e.scroll_caret_into_view(cx);
        })
        .unwrap();
    for _ in 0..5 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    // 此时光标应在视口内
    let (offset0, caret_y0) = handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let idx = e.doc.line_index_of(head).unwrap();
            (
                -f32::from(e.scroll.offset().y),
                e.doc.y_of_line(idx),
            )
        })
        .unwrap();
    let scrolled = caret_y0 - offset0;
    assert!(
        scrolled >= 0.0 && scrolled <= vh,
        "前置条件：光标应在视口内（{scrolled:.0}/{vh:.0}）"
    );

    // 在两段之间按回车，逐帧记录滚动偏移
    vis.simulate_keystrokes("enter");
    let mut offsets = vec![offset0];
    for _ in 0..8 {
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let off = handle
            .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
            .unwrap();
        offsets.push(off);
    }

    // 验收：光标必须始终可见（相对位置不变），且滚动不得大幅跳动。
    // 「跳到下半部分」是几十行的跳变；一行行高 ≈ 28px，两倍余量。
    let max_line = handle
        .read_with(&vis, |e, _| e.doc.line_height_of(e.doc.line_index_of(e.doc.selection().head).unwrap()))
        .unwrap();
    for w in offsets.windows(2) {
        let jump = (w[1] - w[0]).abs();
        assert!(
            jump <= max_line * 2.0 + 2.0,
            "回车后滚动跳变 {jump:.0}px（阈值 {}px）：各帧 {offsets:?}",
            max_line * 2.0
        );
    }
    // 光标最终仍可见
    let (_, caret_y1) = handle
        .read_with(&vis, |e, _| {
            let head = e.doc.selection().head;
            let idx = e.doc.line_index_of(head).unwrap();
            (-f32::from(e.scroll.offset().y), e.doc.y_of_line(idx))
        })
        .unwrap();
    let rel = caret_y1 - *offsets.last().unwrap();
    assert!(
        rel >= 0.0 && rel <= vh,
        "回车后光标应仍在视口内（{rel:.0}/{vh:.0}）"
    );
}


/// 打字机模式下的回车：居中跟随不应来回跳。
#[gpui::test]
fn enter_with_typewriter_does_not_bounce(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, &wrapped_long_doc(120));
    handle
        .update(&mut vis, |e, _w, _cx| {
            e.typewriter = true;
            let at = e.doc.text().find("第 60 段").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    for _ in 0..5 {
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    vis.simulate_keystrokes("enter");
    let mut offsets = vec![];
    for _ in 0..8 {
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let off = handle
            .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
            .unwrap();
        offsets.push(off);
    }
    let max_line = handle
        .read_with(&vis, |e, _| {
            e.doc.line_height_of(e.doc.line_index_of(e.doc.selection().head).unwrap())
        })
        .unwrap();
    for w in offsets.windows(2) {
        let jump = (w[1] - w[0]).abs();
        assert!(
            jump <= max_line * 2.0 + 2.0,
            "打字机模式回车滚动跳变 {jump:.0}px：各帧 {offsets:?}"
        );
    }
}


/// 长文档逐步下滚：折行修正逐帧落地时，视口不许被拽回顶部。
///
/// 用户报「翻一点点就会跳转回最上面」——滚动进入未修正区域时，
/// 折行上报每帧都在改几何；如果修正帧不画内容，滚动范围就会塌掉。
#[gpui::test]
fn scrolling_down_through_uncorrected_lines_stays_put(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, &wrapped_long_doc(120));

    // 从顶部开始，一小步一小步往下滚（模拟滚轮）
    let step = 120.0f32;
    let mut prev = 0.0f32;
    for i in 1..30 {
        handle
            .update(&mut vis, |e, _w, _cx| {
                e.scroll.set_offset(point(px(0.0), px(-(step * i as f32))));
            })
            .unwrap();
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let off = handle
            .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
            .unwrap();
        // 视口不许回跳到更上面（只能原地或继续向下）
        assert!(
            off >= prev - 1.0,
            "第 {i} 步滚动后视口回跳：{off:.0} < {prev:.0}（滚回顶部就是这个断言）"
        );
        prev = off;
    }
    // 最终应真的滚进文档深处（第 30 步 ≈ 3480px）
    assert!(
        prev > 2000.0,
        "滚了 30 步应该已在文档深处，实际只到 {prev:.0}px —— 滚动被什么拽住了"
    );
}


/// 百万字级 + 代码块/表格混合文档：回车逐帧滚动检查。
#[gpui::test]
fn enter_in_a_huge_mixed_document_does_not_jump(cx: &mut TestAppContext) {
    // ~8000 段 × 130 字 ≈ 百万字的量级（无头跑不动真百万，取可承受的
    // 最大规模），混入代码块与表格
    let mut src = String::new();
    for i in 0..2000 {
        src.push_str(&format!(
            "第 {i} 段：这一段写得足够长，长到一定会在窗口里折行，长到一定会在窗口里折行，             长到一定会在窗口里折行。

"
        ));
        if i % 50 == 25 {
            src.push_str("```rust
fn example() { /* 代码内容 */ }
```

");
        }
        if i % 50 == 40 {
            src.push_str("| 甲 | 乙 |
| --- | --- |
| 1 | 2 |

");
        }
    }
    let (mut vis, handle) = editor_with(cx, &src);
    let _vh = handle.read_with(&vis, |e, _| e.viewport_height).unwrap();

    // 光标放到中部
    handle
        .update(&mut vis, |e, _w, _cx| {
            let at = e.doc.text().find("第 1000 段").unwrap();
            e.doc.set_selection_raw(antheia_doc::Selection::caret(at));
        })
        .unwrap();
    handle
        .update(&mut vis, |e, _w, cx| e.scroll_caret_into_view(cx))
        .unwrap();
    for _ in 0..6 {
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    let offset0 = handle
        .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
        .unwrap();

    vis.simulate_keystrokes("enter");
    let mut offsets = vec![offset0];
    for _ in 0..8 {
        vis.run_until_parked();
        vis.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let off = handle
            .read_with(&vis, |e, _| -f32::from(e.scroll.offset().y))
            .unwrap();
        offsets.push(off);
    }
    let max_line = handle
        .read_with(&vis, |e, _| {
            let idx = e.doc.line_index_of(e.doc.selection().head).unwrap();
            e.doc.line_height_of(idx)
        })
        .unwrap();
    for w in offsets.windows(2) {
        let jump = (w[1] - w[0]).abs();
        assert!(
            jump <= max_line * 2.0 + 2.0,
            "百万字级文档回车滚动跳变 {jump:.0}px：各帧 {offsets:?}"
        );
    }
}
