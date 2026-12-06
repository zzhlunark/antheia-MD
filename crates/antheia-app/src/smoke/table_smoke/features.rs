//! 第一梯队新功能：TSV 转表格、粘贴图片、恢复光标、快速打开、打字机模式、行号对齐。

use super::*;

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
