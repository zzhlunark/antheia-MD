//! Antheia-MD：所见即所得的 Markdown 编辑器，单进程、CPU 自绘（cpui），没有 WebView。
//!
//! 控制台窗口用 `console` feature 决定（默认关）：release 配置开着 debug-assertions，不能
//! 拿 `debug_assertions` 判断。
#![cfg_attr(all(windows, not(feature = "console")), windows_subsystem = "windows")]

#[cfg(windows)]
mod auto_update;
mod cf_html;
mod clock;
mod entities;
mod history;
mod html_paste;
mod icons;
mod image_location;
mod legal;
mod merge;
mod platform;
mod session;
mod shell;
mod theme_bridge;
mod update;

fn main() {
    install_panic_log();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--apply-update") {
        #[cfg(windows)]
        if let Err(error) = auto_update::apply_helper(&args[1..]) {
            record_auto_update_failure(&error);
            std::process::exit(1);
        }
        return;
    }
    // Windows 默认定时器粒度 15.6ms，动画会掉帧；提到 1ms（进程退出时系统自动恢复）。
    #[cfg(windows)]
    request_timer_resolution();
    if args.get(1).is_some_and(|a| a == "--shot") {
        if let Err(e) = shell::shot::shot(&args[2..]) {
            eprintln!("截图失败：{e}");
        }
        return;
    }
    if let Err(e) = shell::run() {
        eprintln!("启动失败：{e}");
    }
}

#[cfg(windows)]
fn record_auto_update_failure(error: &str) {
    let directory = session::data_dir().join("updates");
    let _ = std::fs::create_dir_all(&directory);
    let _ = std::fs::write(directory.join("update-failure.txt"), error);
}

/// 把 panic 写进 `%APPDATA%/Antheia-MD/panic.log` 再走默认钩子。
///
/// 只在真机出现的崩溃，无头测试复现不出来；有了这份日志，下一次崩溃会留下确切的位置与
/// 调用栈。GUI 子系统下 stderr 没人看，落盘是唯一出口。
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
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("panic.log"))
        {
            let _ = f.write_all(entry.as_bytes());
        }
        default_hook(info);
    }));
}

/// 时间戳 `YYYY-MM-DD HH:MM:SS`（UTC），不为这一处引 chrono。
pub(crate) fn chrono_like_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // 公历换算（Howard Hinnant 的 civil_from_days）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// 把系统定时器分辨率提到 1ms。失败就算了：精度差一点只是动画慢些。
#[cfg(windows)]
fn request_timer_resolution() {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
    }
    // SAFETY: 只是设置一个全局定时器精度。
    unsafe {
        timeBeginPeriod(1);
    }
}

/// 主窗口的选项：无系统边框（自己画标题栏）、最小尺寸、图标、字体与主题；`geom` 还原上次的
/// 位置与大小（最大化在第一帧里恢复）。
pub(crate) fn window_options(
    geom: Option<session::WindowGeom>,
    fonts: &antheia_view::Fonts,
    theme: &antheia_theme::Theme,
    font_size: f32,
) -> cpui::Options {
    let mut o = cpui::Options::new("Antheia-MD")
        .app_id("io.github.zzhlunark.antheia-md")
        .min_size(520, 360)
        .decorations(false)
        .fonts(fonts.font_set())
        .theme(shell::look::ui_theme(theme, font_size));
    match geom {
        Some(g) if g.w >= 520.0 && g.h >= 360.0 => o = o.size(g.w, g.h).position(g.x, g.y),
        _ => o = o.size(1200, 800),
    }
    if let Some(icon) = icons::logo() {
        o = o.icon(icon.clone());
    }
    o
}
