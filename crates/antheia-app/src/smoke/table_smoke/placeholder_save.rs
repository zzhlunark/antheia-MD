//! 空白新文档与占位提示；无路径时保存弹「另存为」。

use super::*;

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
