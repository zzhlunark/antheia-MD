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
/// 响应体上限：GitHub 的 latest 通常几十 KiB，超出即视为异常。
const MAX_RESPONSE: usize = 256 * 1024;
/// 整个 JSON 响应的最大容器嵌套层数。
const MAX_JSON_DEPTH: usize = 128;

/// 查一次最新版本。返回 `Some(新版本号)` = 有更新可下。
/// 网络不通时返回 `Err`，调用方静默。
pub(crate) fn check() -> Result<Option<String>, String> {
    let body = antheia_media::get_text(RELEASES_API, MAX_RESPONSE as u64)?;
    latest_tag(&body).map(|tag| newer(&tag, CURRENT_VERSION))
}

/// 从响应体取 `tag_name`。先查大小和整份响应的嵌套深度，再按原有结构解析。
fn latest_tag(body: &str) -> Result<String, String> {
    if body.len() > MAX_RESPONSE {
        return Err("响应过大".into());
    }
    check_json_depth(body)?;
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
    }
    serde_json::from_str::<Release>(body)
        .map(|r| r.tag_name)
        .map_err(|e| format!("解析失败：{e}"))
}

/// serde_json 会迭代跳过结构体未知字段，因此不对其内容应用递归层数限制。
/// 在反序列化前扫描 JSON 字符串之外的括号，统一限制整份响应的嵌套深度。
fn check_json_depth(body: &str) -> Result<(), String> {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for byte in body.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else {
                match byte {
                    b'\\' => escaped = true,
                    b'"' => in_string = false,
                    _ => {}
                }
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > MAX_JSON_DEPTH {
                    return Err("JSON 嵌套过深".into());
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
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
    use super::{MAX_JSON_DEPTH, MAX_RESPONSE, latest_tag, newer};

    #[test]
    fn latest_tag_reads_tag_name_and_ignores_other_fields() {
        let body = r#"{"tag_name":"v0.3.0","assets":[{"name":"a.exe","size":1}],"body":"说明"}"#;
        assert_eq!(latest_tag(body).as_deref(), Ok("v0.3.0"));
    }

    #[test]
    fn malformed_oversized_or_deep_json_is_an_error_not_a_panic() {
        for bad in [
            "",
            "{",
            "null",
            "[]",
            r#"{"tag_name":1}"#,
            r#"{"name":"x"}"#,
            r#"{"tag_name":"v1","tag_name":"v2"}"#,
            "\u{0}",
        ] {
            assert!(latest_tag(bad).is_err(), "{bad:?}");
        }
        let brackets_in_string = format!(
            r#"{{"tag_name":"v1","body":"{}"}}"#,
            "[".repeat(MAX_JSON_DEPTH + 1),
        );
        assert_eq!(latest_tag(&brackets_in_string).as_deref(), Ok("v1"));
        // 超过上限：即使内容合法也拒绝
        let big = format!(
            r#"{{"tag_name":"v1.0.0","body":"{}"}}"#,
            "x".repeat(MAX_RESPONSE)
        );
        assert_eq!(latest_tag(&big), Err("响应过大".into()));
        // 合法的未知字段也必须执行深度限制，数组与对象分别覆盖。
        let shallow_unknown = format!(
            r#"{{"tag_name":"v1","x":{}{}}}"#,
            "[".repeat(MAX_JSON_DEPTH - 1),
            format!("0{}", "]".repeat(MAX_JSON_DEPTH - 1)),
        );
        assert!(shallow_unknown.len() <= MAX_RESPONSE);
        assert_eq!(latest_tag(&shallow_unknown).as_deref(), Ok("v1"));

        let deep_array = format!(
            r#"{{"tag_name":"v1","x":{}{}}}"#,
            "[".repeat(MAX_JSON_DEPTH),
            format!("0{}", "]".repeat(MAX_JSON_DEPTH)),
        );
        assert!(deep_array.len() <= MAX_RESPONSE);
        assert!(latest_tag(&deep_array).is_err());

        let deep_object = format!(
            r#"{{"tag_name":"v1","x":{}{}}}"#,
            r#"{"a":"#.repeat(MAX_JSON_DEPTH),
            format!("0{}", "}".repeat(MAX_JSON_DEPTH)),
        );
        assert!(deep_object.len() <= MAX_RESPONSE);
        assert!(latest_tag(&deep_object).is_err());
    }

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
