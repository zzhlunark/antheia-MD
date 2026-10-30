//! 图片裁剪的交互层测试（F-07）。
//!
//! 核心模块的纯函数测试在 `image_crop.rs`；这里测的是**接进编辑器
//! 之后**的行为：进入/退出裁剪模式、按键守卫、文档引用改写。
//! 应用（真实裁图）走 `crop_and_save` 的测试 + `replace_image_url`
//! 的文档改写测试，两者拼起来就是完整链路。

use antheia_doc::Document;
use gpui::{TestAppContext, VisualTestContext};

use crate::editor::Editor;

fn editor_with(
    cx: &mut TestAppContext,
    src: &str,
) -> (VisualTestContext, gpui::WindowHandle<Editor>) {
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
    // 先画一帧：按键监听器是绘制时注册的，不画一帧击键无处派发
    vis.update(|window, cx| {
        let _ = window.draw(cx);
    });
    (vis, handle)
}

/// 非图片块上点「裁剪」：不进入模式（toast 提示即可）。
#[gpui::test]
fn crop_requires_a_local_image_block(cx: &mut TestAppContext) {
    let (_vis, handle) = editor_with(cx, "普通段落，没有图片。\n");
    handle
        .update(cx, |e, _w, cx| {
            // 光标在正文段：media 里没有这个块的条目 → 拒绝进入
            e.begin_image_crop(cx);
            assert!(
                e.image_crop.is_none(),
                "没有本地图片块时不该进入裁剪模式"
            );
        })
        .unwrap();
}

/// 裁剪模式下按键守卫：打字被吞、Esc 取消、退出后打字恢复正常。
#[gpui::test]
fn crop_mode_swallows_keys_and_esc_cancels(cx: &mut TestAppContext) {
    let (mut vis, handle) = editor_with(cx, "正文。\n");
    handle
        .update(&mut vis, |e, _w, _cx| {
            // 直接构造裁剪状态（绕过媒体层 —— 那需要真实位图加载）
            e.image_crop = Some(crate::image_crop::CropState {
                block_index: 0,
                seg: 0..3,
                url: "a.png".into(),
                path: std::path::PathBuf::from("a.png"),
                img_w: 100,
                img_h: 80,
                rect: crate::image_crop::CropRect::inset_full(100.0, 80.0),
                drag: None,
                view: None,
            });
        })
        .unwrap();
    // 打字被吞：正文不变、模式还在
    vis.simulate_keystrokes("a");
    handle
        .read_with(&vis, |e, _| {
            assert_eq!(e.doc.text(), "正文。\n", "裁剪模式下的打字不该进正文");
            assert!(e.image_crop.is_some(), "打字不该退出裁剪模式");
        })
        .unwrap();
    // Esc 取消
    vis.simulate_keystrokes("escape");
    handle
        .read_with(&vis, |e, _| {
            assert!(e.image_crop.is_none(), "Esc 应当退出裁剪模式");
        })
        .unwrap();
    // 退出后打字恢复正常
    vis.simulate_keystrokes("字");
    handle
        .read_with(&vis, |e, _| {
            assert!(
                e.doc.text().contains('字'),
                "退出裁剪后打字应恢复正常，实际 {:?}",
                e.doc.text()
            );
        })
        .unwrap();
}

/// 引用改写：裁剪结果落地后，文档里的图片路径指向新文件，
/// 且走的是 doc.replace，可撤销。
#[gpui::test]
fn applying_a_crop_rewrites_the_reference_and_is_undoable(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "antheia-crop-url-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    // 造一张真图 + 一个"裁剪结果"文件（内容无所谓，路径存在即可）
    let img = image::RgbImage::from_fn(100, 80, |_, _| image::Rgb([10, 20, 30]));
    img.save_with_format(dir.join("pic.png"), image::ImageFormat::Png)
        .unwrap();
    let cropped = image::RgbImage::from_fn(50, 40, |_, _| image::Rgb([99, 99, 99]));
    cropped
        .save_with_format(dir.join("pic-crop50x40.png"), image::ImageFormat::Png)
        .unwrap();

    let (_vis, handle) = editor_with(cx, "前文\n\n![截图](pic.png)\n\n后文\n");
    handle
        .update(cx, |e, _w, cx| {
            e.replace_image_url("pic.png", &dir.join("pic-crop50x40.png"), cx);
            let text = e.doc.text();
            assert!(
                text.contains("![截图](pic-crop50x40.png)"),
                "引用应指向新文件，实际 {text:?}"
            );
            assert!(!text.contains("](pic.png)"), "旧引用应被替换：{text:?}");
            // 可撤销：撤销一次应回到旧引用
            assert!(e.doc.undo());
            assert!(
                e.doc.text().contains("![截图](pic.png)"),
                "撤销后应回到旧引用"
            );
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// 子目录写法：`assets/pic.png` 裁剪后新引用也在同一子目录下。
#[gpui::test]
fn subdirectory_references_keep_their_directory(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "antheia-crop-sub-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let img = image::RgbImage::from_fn(10, 10, |_, _| image::Rgb([1, 2, 3]));
    img.save_with_format(dir.join("assets/pic.png"), image::ImageFormat::Png)
        .unwrap();
    let cropped = image::RgbImage::from_fn(5, 5, |_, _| image::Rgb([4, 5, 6]));
    cropped
        .save_with_format(dir.join("assets/pic-crop5x5.png"), image::ImageFormat::Png)
        .unwrap();

    let (_vis, handle) = editor_with(cx, "![图](assets/pic.png)\n");
    handle
        .update(cx, |e, _w, cx| {
            e.replace_image_url(
                "assets/pic.png",
                &dir.join("assets/pic-crop5x5.png"),
                cx,
            );
            assert!(
                e.doc.text().contains("](assets/pic-crop5x5.png)"),
                "子目录前缀应保留，实际 {:?}",
                e.doc.text()
            );
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
