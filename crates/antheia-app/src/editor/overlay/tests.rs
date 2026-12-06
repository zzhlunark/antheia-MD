//! 链接气泡辅助函数的单元测试（右括号配对、草稿拆分）。

use super::*;

#[cfg(test)]
mod closing_paren_tests {
    use super::super::link::closing_paren;

    #[test]
    fn a_plain_url_ends_at_the_first_close() {
        let t = "[a](http://x/y) 后续";
        // `(` 在 3，从 4 开始找
        assert_eq!(closing_paren(t, 4), Some(14));
    }

    /// `\)` 是 url 里的字面右括号，不能当结尾。
    #[test]
    fn an_escaped_paren_is_part_of_the_url() {
        let t = r"[a](a\(b\).png)";
        assert_eq!(closing_paren(t, 4), Some(t.len() - 1));
    }

    /// `<...>` 里的括号也不结束链接。
    #[test]
    fn parens_inside_angle_brackets_are_ignored() {
        let t = "[a](<x(1).png>)";
        assert_eq!(closing_paren(t, 4), Some(t.len() - 1));
    }

    /// 没有闭合就是 `None`，不能裁到行尾去。
    #[test]
    fn an_unclosed_link_has_no_end() {
        assert_eq!(closing_paren("[a](http://x", 4), None);
    }
}

/// 草稿的 url / 标题拆分与包裹（BACKLOG P3：带标题的链接编辑）。
///
/// 用户报的现象：`[x](url "T")` 进浮层改一下、回车，源码变成
/// `[x](<url "T">)` —— 链接直接坏掉。根因是提交时把**整段草稿**
/// 判「含空格就包裹」，而带标题的草稿天生含空格。
#[cfg(test)]
mod draft_split_tests {
    use super::{split_draft_url_title, wrap_url_if_spaced};

    /// `open_link_popup` 生成的标准草稿：拆回 url 与原标题。
    #[test]
    fn a_titled_draft_splits_back_into_url_and_title() {
        assert_eq!(
            split_draft_url_title("https://x.com/a \"我的笔记\""),
            ("https://x.com/a", Some("我的笔记"))
        );
    }

    /// 无标题草稿整段是 url。
    #[test]
    fn a_plain_draft_has_no_title() {
        assert_eq!(split_draft_url_title("https://x.com/a"), ("https://x.com/a", None));
    }

    /// 标题里带引号：普通 url 以**第一个** ` "` 为界，拆得对。
    #[test]
    fn a_title_containing_quotes_uses_the_first_delimiter() {
        assert_eq!(
            split_draft_url_title("url \"a \"b\""),
            ("url", Some("a \"b"))
        );
    }

    /// 尖括号 url 里可以有空格和引号：按配对的 `>` 截。
    #[test]
    fn an_angle_wrapped_url_is_split_at_the_close_bracket() {
        assert_eq!(
            split_draft_url_title("<my \"file\".png> \"T\""),
            ("<my \"file\".png>", Some("T"))
        );
        // 尖括号后没有标题
        assert_eq!(
            split_draft_url_title("<my file.png>"),
            ("<my file.png>", None)
        );
    }

    /// 空标题原样保真（用户可能就是想留着 `""` 以后填）。
    #[test]
    fn an_empty_title_is_preserved() {
        assert_eq!(split_draft_url_title("url \"\""), ("url", Some("")));
    }

    /// 结尾是引号但没有 ` "` 分隔 → 整段当 url（奇怪的输入不猜测）。
    #[test]
    fn a_trailing_quote_without_a_delimiter_is_part_of_the_url() {
        assert_eq!(split_draft_url_title("url\""), ("url\"", None));
    }

    /// 包裹只看 url 本身。
    #[test]
    fn wrapping_applies_only_to_spaced_urls() {
        assert_eq!(wrap_url_if_spaced("https://x.com/a"), "https://x.com/a");
        assert_eq!(wrap_url_if_spaced("my file.png"), "<my file.png>");
        // 已是尖括号形式的不重复包
        assert_eq!(wrap_url_if_spaced("<my file.png>"), "<my file.png>");
    }
}
