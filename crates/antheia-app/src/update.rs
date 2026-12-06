//! 自动更新检查 v1（RELEASE.md §四）：检查 + 引导，不做文件替换。
//!
//! 后台 GET GitHub Releases 的 latest，比对 `tag_name` 与内嵌版本号，有新版时提示并可打开
//! 下载页。自动检查失败一律静默；命令面板「检查更新」会给回应。
//!
//! 为什么不引更新框架：单文件场景「下载 + 校验 + 换名替换」总共百来行
//! （v2 再做），框架的维护成本大于收益。

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const RELEASES_API: &str = "https://api.github.com/repos/zzhlunark/antheia-MD/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/zzhlunark/antheia-MD/releases/latest";

/// 查一次最新版本。返回 `Some(新版本号)` = 有更新可下。
/// 网络不通时返回 `Err`，调用方静默。
pub(crate) fn check() -> Result<Option<String>, String> {
    let body = antheia_media::get_text(RELEASES_API)?;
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
