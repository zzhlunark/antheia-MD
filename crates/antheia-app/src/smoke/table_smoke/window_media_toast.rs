//! 多窗口、远程图片快速失败、toast 排队、链接编辑往返与渲染覆盖样本。

use super::*;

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
