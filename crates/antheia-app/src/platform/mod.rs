//! 和操作系统打交道的零碎：用浏览器打开网址、在资源管理器里显示文件、开新窗口、读剪贴板图片，
//! 以及 Windows 11 的贴靠布局（悬停最大化按钮弹出）与窗口圆角。

use std::path::Path;
use std::process::Command;

#[cfg(windows)]
mod clip;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(windows)]
pub mod snap;

/// 用系统默认浏览器打开网址。
pub fn open_url(url: &str) {
    #[cfg(windows)]
    let r = Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let r = Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        eprintln!("打开网址失败：{e}");
    }
}

/// 在文件管理器里显示并选中 `path`。
pub fn reveal(path: &Path) {
    let plain = antheia_io::plain_path(path);
    #[cfg(windows)]
    let r = {
        use std::os::windows::process::CommandExt;
        // `/select,` 与路径之间不能有空格，路径要整体加引号，所以用 raw_arg。
        Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", plain.display()))
            .spawn()
    };
    #[cfg(target_os = "macos")]
    let r = Command::new("open").arg("-R").arg(&plain).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = Command::new("xdg-open")
        .arg(plain.parent().unwrap_or(Path::new(".")))
        .spawn();
    if let Err(e) = r {
        eprintln!("显示文件失败：{e}");
    }
}

/// 新开一个窗口：再启动一个本程序（各窗口互不牵连，一个崩了不带走别的）。
pub fn spawn_new_window() {
    if let Ok(exe) = std::env::current_exe()
        && let Err(e) = Command::new(exe).spawn()
    {
        eprintln!("新建窗口失败：{e}");
    }
}

/// 剪贴板里的图片：编码好的字节与扩展名。
pub fn clipboard_image(_ui: &cpui::Ui<'_>) -> Option<(Vec<u8>, &'static str)> {
    #[cfg(windows)]
    return clip::image();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    return _ui.clipboard_image().map(|image| (image.into_png(), "png"));
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    None
}

/// 系统是否给窗口画圆角（Windows 11，内部版本 22000 起）。
pub fn rounded_corners() -> bool {
    #[cfg(windows)]
    {
        static ROUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ROUND.get_or_init(|| windows_build() >= 22_000)
    }
    #[cfg(not(windows))]
    false
}

/// Windows 内部版本号；`RtlGetVersion` 不受兼容性清单影响。
#[cfg(windows)]
fn windows_build() -> u32 {
    #[repr(C)]
    struct VersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut VersionInfo) -> i32;
    }
    let mut info = VersionInfo {
        size: std::mem::size_of::<VersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        csd: [0; 128],
    };
    // SAFETY: 结构体布局与 OSVERSIONINFOW 一致，大小已填好。
    if unsafe { RtlGetVersion(&mut info) } == 0 { info.build } else { 0 }
}
