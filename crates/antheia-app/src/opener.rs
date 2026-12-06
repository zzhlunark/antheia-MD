//! 用系统的默认程序打开一个 URL 或本地文件（BACKLOG S1）。
//!
//! 项目里原本**完全没有**这个能力：`link.rs` 的模块注释把「Ctrl+点击打开」
//! 列为设计目标之一，但点击路径从来没实现过，链接在编辑器里只能看不能点。
//!
//! ## 为什么不自己拼 `cmd /c start`
//!
//! `start` 是 `cmd` 的内建命令，参数里有 `&`、`^`、`(`、`)` 时会被 `cmd`
//! 自己解析，链接里的查询串（`?a=1&b=2`）正好踩这个坑。而且它必然会闪
//! 一个控制台窗口。`ShellExecuteW` 是同一件事的正规入口：不经过 shell
//! 解析、不弹窗口、失败有返回值。

/// 打开 `target`。支持 http(s)、mailto、以及本地路径。
///
/// 返回 `Err` 时带一句能直接给用户看的中文原因 —— 调用方弹 toast 即可。
///
/// **不校验 scheme** 是有意的：用户可能想开 `#anchor`（本文件内跳转由
/// 上层处理，不会走到这里）、`obsidian://` 之类的自定义协议，或者一个
/// 相对路径的本地文件。这些都是合理的「交给系统试试」，硬拦反而碍事。
pub fn open_external(target: &str) -> Result<(), String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("链接是空的".into());
    }
    platform_open(target)
}

#[cfg(windows)]
fn platform_open(target: &str) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb = HSTRING::from("open");
    let file = HSTRING::from(target);
    // SAFETY: 两个 HSTRING 都活到调用结束；`SW_SHOWNORMAL` 是合法常量；
    // 返回值按文档是 `HINSTANCE`，> 32 表示成功。
    let rc = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = rc.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        // ShellExecuteW 的错误码是几个固定的小整数，不是 GetLastError
        Err(shell_error_text(code))
    }
}

#[cfg(windows)]
fn shell_error_text(code: isize) -> String {
    let why = match code {
        0 => "系统资源不足",
        2 => "找不到文件",
        3 => "找不到路径",
        5 => "访问被拒绝",
        8 => "内存不足",
        26 => "文件共享冲突",
        27 => "文件名不完整",
        28 => "操作超时",
        29 => "无法启动（文件关联可能没设）",
        30 => "无法运行（关联的程序有问题）",
        31 => "没有关联的程序",
        _ => "系统拒绝打开",
    };
    format!("无法打开链接：{why}")
}

#[cfg(target_os = "macos")]
fn platform_open(target: &str) -> Result<(), String> {
    run_opener("open", target)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_open(target: &str) -> Result<(), String> {
    run_opener("xdg-open", target)
}

#[cfg(not(windows))]
fn run_opener(cmd: &str, target: &str) -> Result<(), String> {
    // 直接 spawn 再 wait：用 `Command::new(cmd).arg(target)` 而不是拼字符串，
    // 参数里的空格/引号才不会被当成分隔符。
    match std::process::Command::new(cmd).arg(target).status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("{cmd} 返回 {}", s.code().unwrap_or(-1))),
        Err(err) => Err(format!("无法运行 {cmd}：{err}")),
    }
}

/// 在系统文件管理器里显示 `path`（Windows 选中该文件，macOS 同理，
/// 其它平台打开所在目录）。
pub fn reveal_in_file_manager(path: &std::path::Path) -> Result<(), String> {
    platform_reveal(path)
}

#[cfg(windows)]
fn platform_reveal(path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    // explorer 自己解析 `/select,"路径"`：整体加引号它反而不认，只能 raw_arg。
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("无法打开资源管理器：{err}"))
}

#[cfg(target_os = "macos")]
fn platform_reveal(path: &std::path::Path) -> Result<(), String> {
    std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .status()
        .map(|_| ())
        .map_err(|err| format!("无法打开访达：{err}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_reveal(path: &std::path::Path) -> Result<(), String> {
    let dir = path.parent().unwrap_or(path);
    run_opener("xdg-open", &dir.to_string_lossy())
}

/// 删除文件：Windows 进回收站（`SHFileOperationW` + `FOF_ALLOWUNDO`），
/// 其它平台直接删除。调用方在删之前已留好字节快照，「撤销」靠它写回。
pub fn trash_file(path: &std::path::Path) -> std::io::Result<()> {
    platform_trash(path)
}

#[cfg(windows)]
fn platform_trash(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        SHFILEOPSTRUCTW, SHFileOperationW,
    };
    use windows::core::PCWSTR;
    // 回收站要绝对路径；pFrom 是以两个 NUL 结尾的多串列表。
    let abs = std::path::absolute(path)?;
    let mut from: Vec<u16> = abs.as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let flags = FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0;
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: flags as u16,
        ..Default::default()
    };
    // SAFETY: `from` 活到调用结束，结构体其余字段为零值（无窗口、无进度标题）。
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted.as_bool() {
        return Err(std::io::Error::other(format!("移到回收站失败（代码 {rc}）")));
    }
    Ok(())
}

#[cfg(not(windows))]
fn platform_trash(path: &std::path::Path) -> std::io::Result<()> {
    antheia_io::delete_file(path)
}

#[cfg(test)]
mod opener_tests {
    use super::open_external;

    /// 空链接不该真的去调系统 —— 直接报错回去。
    #[test]
    fn an_empty_target_is_rejected_without_touching_the_os() {
        assert!(open_external("").is_err());
        assert!(open_external("   ").is_err());
    }
}
