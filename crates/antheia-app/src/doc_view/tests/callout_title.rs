//! 提示块自定义标题提取。
//!
//! 自定义类型提示块（`> [!FOO]`）的标题提取。名字不进枚举（保持
//! `CalloutKind: Copy`），全靠这里从源码第一行拿 —— `]-` 的折叠标志
//! 不能被当成标题开头，这条最值得钉住。

use super::callout_title_from_source;
use antheia_markdown::CalloutKind;

#[test]
fn custom_title_extraction() {
    let k = CalloutKind::Custom;
    // 类型名本身当默认标题
    assert_eq!(callout_title_from_source("> [!FOO]", k), "FOO");
    // 显式标题覆盖类型名
    assert_eq!(callout_title_from_source("> [!FOO] 部署记录", k), "部署记录");
    // 折叠标志 `]-` 不是标题的一部分
    assert_eq!(callout_title_from_source("> [!FOO]- 部署记录", k), "部署记录");
    assert_eq!(callout_title_from_source("> [!FOO]-", k), "FOO");
    // 小写照原样显示
    assert_eq!(callout_title_from_source("> [!info]", k), "info");
    // 内置类型行为不变
    assert_eq!(
        callout_title_from_source("> [!NOTE] 自定义", CalloutKind::Note),
        "自定义"
    );
    assert_eq!(callout_title_from_source("> [!NOTE]", CalloutKind::Note), "备注");
}
