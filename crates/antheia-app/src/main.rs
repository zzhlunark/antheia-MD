//! Antheia-MD —— Typora 的开源 GPUI 版本。
//!
//! 无 WebView、无 Electron、无浏览器内核。单个进程自绘。
//!
//! ## 为什么用 feature 而不是 `debug_assertions` 来决定要不要控制台
//!
//! 直觉写法是 `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]` ——
//! release 不带控制台，debug 带。但**我们的 release profile 故意开着
//! `debug-assertions`**（见根 `Cargo.toml`：为了跳过 gpui 对 `fxc.exe` 的
//! 依赖），于是 `debug_assertions` 恒为真，release 也弹控制台。
//!
//! 所以改用 cargo feature `console`（默认关）：
//! - 默认：GUI 子系统，双击没有黑窗 —— 正常给用户用的形态
//! - `--features console`：保留控制台，`ANTHEIA_PERF=1` 的探针才看得见
#![cfg_attr(all(windows, not(feature = "console")), windows_subsystem = "windows")]

use gpui::prelude::*;
use gpui::{App, Application, KeyBinding, TitlebarOptions, WindowOptions, WindowHandle};

// 探针只用 windows API，Linux 上整个模块不存在。
#[cfg(windows)]
mod directwrite_probe;
mod auto_pair;
mod backspace_rush;
mod cache_stats;
mod cf_html;
mod command_palette;
#[cfg(test)]
mod view_stability_smoke;
#[cfg(test)]
mod crop_smoke;
#[cfg(test)]
mod enter_flash_smoke;
#[cfg(test)]
mod highlight_smoke;
mod doc_view;
mod editor;
mod font_picker;
mod http;
mod icons;
mod ime;
mod inline_math;
mod project_search;
/// 文件夹树（BACKLOG S6）。
mod workspace;
mod media;
mod merge;
/// 用系统默认程序打开链接（BACKLOG S1）。
mod opener;
mod search_panel;
mod screenshot;
mod session;
mod export;
mod syntax;
mod table_tools;
mod format_bar;
mod scrollbar;
mod image_resize;
mod emoji;
mod smart_punct;
mod entities;
mod html_paste;
mod image_crop;
mod image_location;
mod link;
mod word_stats;
mod text_field;
mod theme_bridge;
mod update;

#[cfg(test)]
mod table_smoke;

#[cfg(test)]
mod sidebar_smoke;

#[cfg(test)]
mod tabs_smoke;

#[cfg(test)]
mod split_smoke;

#[cfg(test)]
mod session_smoke;

#[cfg(test)]
mod marker_smoke;
#[cfg(test)]
mod perf_guard_smoke;

/// 把 panic 写进 `%APPDATA%/Antheia-MD/panic.log` 再走默认钩子。
///
/// 「编辑表格闪退」这类只在真机出现的崩溃，无头测试用桩字体复现不出来；
/// 有了这份日志，下一次崩溃会留下确切的位置与调用栈，而不是一句
/// 「程序已停止工作」。GUI 子系统下 stderr 没人看，落盘是唯一出口。
fn install_panic_log() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<未知位置>".into());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<非字符串 panic>".into());
        let entry = format!(
            "════ {} ════\n位置：{}\n内容：{}\n{:+?}\n\n",
            chrono_like_now(),
            location,
            payload,
            std::backtrace::Backtrace::force_capture()
        );
        use std::io::Write as _;
        let dir = crate::session::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("panic.log")) {
            let _ = f.write_all(entry.as_bytes());
        }
        default_hook(info);
    }));
}

/// 本地时间戳，不引 chrono：`YYYY-MM-DD HH:MM:SS`。
pub(crate) fn chrono_like_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 毫秒以下不关心。年月日走 `screenshot::civil_from_days`（有测试钉着
    // 的那一份实现），这里只补上时分秒。
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = crate::screenshot::civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// 把系统定时器分辨率提到 1ms。见 `main` 里的说明。
///
/// 失败就算了：精度差一点只是动画慢些，不该影响启动。
#[cfg(windows)]
fn request_timer_resolution() {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
    }
    // SAFETY: 只是设置一个全局定时器精度，没有内存安全风险。
    // 进程退出时 Windows 自动恢复原精度，无需 `timeEndPeriod`。
    unsafe {
        timeBeginPeriod(1);
    }
}

/// 所有窗口共用的外观选项：无框（自己画标题栏）、可调最小尺寸。
/// `geom` 有值时还原上次关闭时的位置/大小/最大化状态 —— 只有**启动
/// 首窗**传它；后开的新窗不传（原位叠在旧窗正上方很怪，交给系统摆）。
fn window_options(geom: Option<crate::session::WindowGeom>) -> WindowOptions {
    let window_bounds = geom.map(|g| {
        let bounds = gpui::Bounds::new(
            gpui::point(gpui::px(g.x), gpui::px(g.y)),
            gpui::size(gpui::px(g.w), gpui::px(g.h)),
        );
        if g.maximized {
            gpui::WindowBounds::Maximized(bounds)
        } else {
            gpui::WindowBounds::Windowed(bounds)
        }
    });
    WindowOptions {
        // 无框：自己画标题栏。Windows/Linux 生效，macOS 保留交通灯。
        titlebar: Some(TitlebarOptions {
            title: Some("Antheia-MD".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_min_size: Some(gpui::size(gpui::px(520.0), gpui::px(360.0))),
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        window_bounds,
        ..Default::default()
    }
}

/// 把 Alt+F4 / 任务栏关闭也接进**应用自己的**关闭流程：脏检查确认、
/// 阅读位置与窗口几何落盘。`on_window_should_close` 返回 false 阻止
/// 系统直接销毁，改由 `FileAction::Close` → `remove_window` 收尾 ——
/// 那条路走 `DestroyWindow`（WM_DESTROY），不会再触发本回调，无循环。
fn wire_close_confirmation(handle: WindowHandle<editor::Editor>, cx: &mut App) {
    let _ = handle.update(cx, |_editor, window, cx| {
        let ed = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            ed.update(cx, |e, cx| {
                e.request_file_action(
                    editor::FileAction::Close(window.window_handle()),
                    window,
                    cx,
                );
            });
            false
        });
    });
}

/// 在新窗口开一个**空的**编辑器。`Ctrl+Shift+N` 与命令面板的「新建窗口」
/// 都走这里；启动时的首个窗口**不要**用它 —— 那条路要读命令行参数、
/// 自动恢复上次的文档（见 `Editor::from_args`），新窗口永远是白纸。
pub fn open_editor_window(cx: &mut App) -> gpui::Result<WindowHandle<editor::Editor>> {
    let handle = cx.open_window(window_options(None), |_window, cx| {
        cx.new(editor::Editor::new)
    })?;
    wire_close_confirmation(handle, cx);
    Ok(handle)
}

fn main() {
    install_panic_log();
    // HTTP 客户端（远程图片）。越早装越好：首个窗口的 from_args
    // 打开文档后第一帧就可能发起远程图片请求。
    http::install();
    // **把系统定时器精度提到 1ms。**
    //
    // Windows 默认的定时器分辨率是 15.6ms —— `Timer`/`Sleep` 一律按这个
    // 粒度向上取整。实测 `Timer::after(16ms)` 真的会睡 30ms、`55ms` 睡 62ms。
    // 光标动画每帧都在用这个定时器，于是设计上「4～5 帧（80ms）收敛」
    // 实际要 150ms 以上，打字时光标明显「顿一下再挪」。
    //
    // 这是所有 Windows 动画/音视频应用的标准做法。调用是按进程生效的，
    // 进程退出时系统自动恢复，不需要配对调用 `timeEndPeriod`。
    #[cfg(windows)]
    request_timer_resolution();
    // 诊断开关：ANTHEIA_PROBE=1 时先跑 DirectWrite 探针再启动。
    // gpui 报 DirectWrite 失败时只给一句 "Error creating
    // DirectWriteTextSystem"，把 HRESULT 吞了；探针把每一步都打出来。
    #[cfg(windows)]
    if std::env::var_os("ANTHEIA_PROBE").is_some() {
        directwrite_probe::run();
    }

    Application::new()
        .with_assets(icons::Icons)
        .run(|cx: &mut App| {
            // 内嵌 HarmonyOS Sans SC。必须在 open_window 之前：Editor::new
            // 里 Fonts::resolve 靠 all_font_names() 探测族名，先注册才探得到。
            theme_bridge::register_embedded_fonts(cx);
            // 复制/剪切/粘贴走 gpui 的 action 系统，而不是在 handle_key 里判快捷键：
            // 除了不与 on_key_down 抢同一个按键，Linux/X11 的**中键粘贴**
            // 也是平台层直接派发 `Paste` 动作 —— 自己写 keydown 接不到这个。
            //
            // 修饰键名字要按平台写死：`KeyBinding::new` 用的是 `DummyKeyboardMapper`，
            // `cmd-` 在非 macOS 上不一定被映射成 Ctrl（实测按 ctrl-x 没反应）。
            #[cfg(target_os = "macos")]
            let (m_copy, m_cut, m_paste) = ("cmd-c", "cmd-x", "cmd-v");
            #[cfg(not(target_os = "macos"))]
            let (m_copy, m_cut, m_paste) = ("ctrl-c", "ctrl-x", "ctrl-v");
            cx.bind_keys([
                KeyBinding::new(m_copy, editor::Copy, None),
                KeyBinding::new(m_cut, editor::Cut, None),
                KeyBinding::new(m_paste, editor::Paste, None),
            ]);

            // 启动首窗还原上次关闭时的几何（没有就系统默认摆放）
            let saved = crate::session::load();
            let handle = cx
                .open_window(
                    window_options(saved.window),
                    |_window, cx| {
                        // 聚焦不在这里做：此刻窗口还没显示，焦点请求会被丢弃。
                        // 改由 Editor::render 里在 `pending_focus` 为真时做一次。
                        cx.new(editor::Editor::from_args)
                    },
                )
                .expect("打开主窗口失败");
            wire_close_confirmation(handle, cx);
        });
}
