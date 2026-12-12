//! 无头截图：`antheia-md --shot 输出.png [文件…]` 把整个窗口离屏画一帧存成 PNG，检查界面。
//! `--dark`、`--size=宽x高`、`--settings`、`--palette`、`--menu` 打开对应的浮层再截；`--hover=x,y` 让指针停在某处。

use std::path::PathBuf;

use cpui::{Context, Offscreen};

use super::Workbench;

pub fn shot(args: &[String]) -> Result<(), String> {
    let out = args.first().ok_or("缺少输出路径")?;
    let files: Vec<PathBuf> = args[1..].iter().filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let (w, h) = args
        .iter()
        .find_map(|a| a.strip_prefix("--size=").and_then(|s| s.split_once('x')))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((1200.0, 800.0));
    let mut wb = Workbench::new(files);
    wb.settings.check_updates = false;
    wb.settings.auto_update = false;
    if flag("--dark") {
        wb.settings.dark_theme = true;
        wb.theme = crate::theme_bridge::load_theme(true);
        wb.configure_all();
    }
    let mut target = Offscreen::with_fonts(w, h, 1.0, &wb.fonts.font_set()).map_err(|e| e.to_string())?;
    let mut ctx = Context::new(super::look::ui_theme(&wb.theme, 16.0));
    let t = std::time::Instant::now();
    ctx.frame(&mut target, &mut wb);
    let first = t.elapsed();
    // --settings 或 --settings=N：打开设置，停在第 N 页。
    if let Some(page) = args.iter().find(|a| a.starts_with("--settings")) {
        wb.open_settings();
        wb.settings_tab = page.strip_prefix("--settings=").and_then(|n| n.parse().ok()).unwrap_or(0);
    }
    if flag("--palette") {
        wb.open_palette(false);
    }
    if flag("--files") {
        wb.sidebar = Some(super::Side::Files);
    }
    if flag("--welcome") {
        wb.tabs[0].editor.path = None;
    }
    // --select=a,b：选中一段（字节偏移），看选区浮条。
    if let Some((a, b)) = args.iter().find_map(|a| a.strip_prefix("--select=")).and_then(|s| s.split_once(',')).and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))) {
        wb.editor_mut().select_range(a..b);
    }
    if flag("--menu") {
        wb.open_menu((400.0, 300.0));
    }
    // --click=x,y：在该处按下再松开（逻辑像素），可给多个。
    for (x, y) in args.iter().filter_map(|a| a.strip_prefix("--click=")).filter_map(|s| s.split_once(',')).filter_map(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
        ctx.input.pointer = Some((x, y));
        ctx.frame(&mut target, &mut wb);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, &mut wb);
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(&mut target, &mut wb);
        eprintln!("点击 ({x}, {y})：设置={} 面板={} 菜单={}", wb.show_settings, wb.palette.is_some(), wb.menu.is_some());
    }
    // --keys=a|b|…：依次按键或打字，一项一帧。认得的快捷键（Enter、Backspace、Ctrl+K…）当按键，其余当文字。
    if let Some(keys) = args.iter().find_map(|a| a.strip_prefix("--keys=")) {
        wb.focus_editor();
        ctx.frame(&mut target, &mut wb);
        for k in keys.split('|') {
            match cpui::Shortcut::parse(k).filter(|_| k.chars().count() > 1) {
                Some(s) => {
                    ctx.input.shortcuts.push(s);
                    if let cpui::KeyCode::Named(n) = s.key {
                        ctx.input.push_key(n);
                    }
                }
                None => ctx.input.text.push_str(k),
            }
            ctx.frame(&mut target, &mut wb);
            ctx.frame(&mut target, &mut wb);
        }
        let e = &wb.editor().engine;
        let (text, at) = (e.buffer().text(), e.buffer().selection().head);
        eprintln!("按键后：{:?}", format!("{}|{}", &text[..at], &text[at..]));
    }
    if flag("--link") {
        wb.open_link_dialog();
    }
    // --hover=x,y：指针停在该处再截（看悬停才出现的按钮）。
    if let Some((x, y)) = args.iter().find_map(|a| a.strip_prefix("--hover=")).and_then(|s| s.split_once(',')).and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
        ctx.input.pointer = Some((x, y));
    }
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        ctx.frame(&mut target, &mut wb);
    }
    // --wheel=N：在正文上滚 N 格（走整块搬移），再和整帧重画的结果逐像素比对。
    if let Some(n) = args.iter().find_map(|a| a.strip_prefix("--wheel=")).and_then(|s| s.parse::<i32>().ok()) {
        let mut slow = std::time::Duration::ZERO;
        for _ in 0..n {
            ctx.input.pointer = Some((w * 0.6, h * 0.5));
            ctx.input.scroll = -1.0;
            let t = std::time::Instant::now();
            ctx.frame(&mut target, &mut wb);
            slow = slow.max(t.elapsed());
            for _ in 0..12 {
                std::thread::sleep(std::time::Duration::from_millis(16));
                let t = std::time::Instant::now();
                ctx.frame(&mut target, &mut wb);
                slow = slow.max(t.elapsed());
            }
        }
        let blitted = target.snapshot().pixels.clone();
        target.invalidate();
        ctx.frame(&mut target, &mut wb);
        let full = &target.snapshot().pixels;
        let diff = blitted.iter().zip(full.iter()).filter(|(a, b)| a != b).count();
        eprintln!("滚动 {n} 格：最慢一帧 {slow:?}，与整帧重画不同的像素 {diff}");
    }
    eprintln!("首帧 {first:?}");
    let s = target.snapshot();
    let mut img = image::RgbaImage::new(s.width, s.height);
    for (i, p) in s.pixels.iter().enumerate() {
        img.put_pixel(i as u32 % s.width, i as u32 / s.width, image::Rgba([(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]));
    }
    img.save(out).map_err(|e| e.to_string())
}
