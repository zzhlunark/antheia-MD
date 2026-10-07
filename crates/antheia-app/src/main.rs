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
use gpui::{App, Application, KeyBinding, TitlebarOptions, WindowOptions};

// 探针只用 windows API，Linux 上整个模块不存在。
#[cfg(windows)]
mod directwrite_probe;
mod doc_view;
mod editor;
mod icons;
mod ime;
mod inline_math;
mod media;
mod search_panel;
mod session;
mod export;
mod syntax;
mod table_tools;
mod text_field;
mod theme_bridge;

fn main() {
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

            cx.open_window(
                WindowOptions {
                    // 无框：自己画标题栏。Windows/Linux 生效，macOS 保留交通灯。
                    titlebar: Some(TitlebarOptions {
                        title: Some("Antheia-MD".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    window_min_size: Some(gpui::size(gpui::px(520.0), gpui::px(360.0))),
                    window_background: gpui::WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                |_window, cx| {
                    // 聚焦不在这里做：此刻窗口还没显示，焦点请求会被丢弃。
                    // 改由 Editor::render 里在 `pending_focus` 为真时做一次。
                    cx.new(editor::Editor::from_args)
                },
            )
            .expect("打开主窗口失败");
        });
}
