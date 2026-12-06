//! 自动更新检查 v1（RELEASE.md §四）：**检查 + 引导**，不做文件替换。
//!
//! 启动 30 秒后后台 GET GitHub Releases 的 latest，比对 `tag_name` 与
//! 内嵌版本号，有新版弹一条带「前往下载」动作的 toast，点击交给系统
//! 浏览器打开 release 页。失败**一律静默** —— 离线、限流、响应字段变了
//! 都不该打扰用户；想主动查的人走命令面板「检查更新」，那条有回声。
//!
//! 为什么不引更新框架：单文件场景「下载 + 校验 + 换名替换」总共百来行
//! （v2 再做），框架的维护成本大于收益。

use std::sync::OnceLock;
use std::time::Duration;

use gpui::Context;

use crate::editor::Editor;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const RELEASES_API: &str = "https://api.github.com/repos/zzhzhouzhou/antheia-MD/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/zzhzhouzhou/antheia-MD/releases/latest";

/// 启动后的自动检查**整个进程只做一次**（多窗口不重复）。
/// 手动「检查更新」不受此限 —— 用户点了就该有回应。
static AUTO_CHECKED: OnceLock<()> = OnceLock::new();

/// 启动 30 秒后自动检查一次。30 秒是刻意的：别跟窗口首帧抢资源，
/// 也别在用户还没坐稳时弹提示。
pub fn schedule_on_startup(cx: &mut Context<Editor>) {
    if AUTO_CHECKED.set(()).is_err() {
        return;
    }
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_secs(30))
            .await;
        let result = cx
            .background_executor()
            .spawn(async move { check() })
            .await;
        this.update(cx, |e, cx| {
            // 开关在**交付时**判定：等这 30 秒里用户把它关了，就别弹。
            if e.settings.check_updates
                && let Ok(Some(version)) = result
            {
                e.show_update_toast(&version, cx);
            }
        })
        .ok();
    })
    .detach();
}

/// 查一次最新版本。返回 `Some(新版本号)` = 有更新可下。
///
/// 无头测试不装 HTTP 客户端（见 `http.rs` 头注释），这里返回 Err，
/// 调用方静默 —— 测试永远不会真的发请求。
pub(crate) fn check() -> Result<Option<String>, String> {
    let body = crate::http::get_text(RELEASES_API)?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("解析失败：{e}"))?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or("响应缺 tag_name")?;
    Ok(newer(tag, CURRENT_VERSION))
}

/// 远端 tag（`v0.2.0` / `0.2.0`）比当前版本新吗？
/// 解析不出数字的段按 0 处理；整体解析不出来或相等 → None（不更新）。
fn newer(tag: &str, current: &str) -> Option<String> {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches('v')
            .split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    let (remote, cur) = (parse(tag), parse(current));
    for i in 0..remote.len().max(cur.len()) {
        let r = remote.get(i).copied().unwrap_or(0);
        let c = cur.get(i).copied().unwrap_or(0);
        if r != c {
            return (r > c).then(|| tag.trim_start_matches('v').to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn newer_version_is_detected_with_or_without_v_prefix() {
        assert_eq!(newer("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(newer("0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(newer("v0.10.0", "v0.9.9").as_deref(), Some("0.10.0"));
    }

    #[test]
    fn same_or_older_or_garbage_is_not_newer() {
        assert_eq!(newer("v0.1.0", "0.1.0"), None);
        assert_eq!(newer("v0.0.9", "0.1.0"), None);
        // 解析不出数字的 tag（`nightly`、`test`）不报告更新
        assert_eq!(newer("nightly", "0.1.0"), None);
    }
}
