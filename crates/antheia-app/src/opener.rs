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
