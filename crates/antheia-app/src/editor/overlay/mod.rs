//! 行内「可点部件」的命中测试：图片缩放柄、任务勾选框、链接气泡。
//!
//! ## 共同点
//!
//! 这三样都是**画在文字旁边、可以点的小东西**，而它们的坐标不能从
//! 源码推出来 —— 必须读上一帧绘制留下的 `rows`（`RowBox` 里有文字
//! 左边界、行顶、行高）。所以这一组全部是「给定屏幕坐标，反查它落在
//! 哪个部件上」。
//!
//! ## 为什么要留余量
//!
//! 视觉尺寸和可点区域**故意不同**：缩放柄画 10px 但可点区域更大，
//! 勾选框画 13px 但加了 `CHECKBOX_HIT_PAD`。小部件精确命中极难用，
//! 而这三样周围都是空白，放宽不会误触别的东西。

use super::*;
use crate::link::LinkTarget;

mod image_crop;
mod image_hit;
mod link;

#[cfg(test)]
mod tests;

/// 把草稿拆成 `(url, 可选标题)`。
///
/// 草稿的生成格式见 `open_link_popup`：`url` 或 `url "标题"`。两种形态：
///
/// * **尖括号 url**（`<url with space> "标题"`）：尖括号里可以有空格
///   甚至引号，先按配对的 `>` 截出 url，剩余部分是 ` "标题"`；
/// * **普通 url**：url 不含裸空格，所以**第一个** ` "`（空格 + 引号）
///   就是 url/标题的分界 —— 用「第一个」而不是「最后一个」，标题里
///   再出现引号也不会拆错（`url "a "b"` → 标题是 `a "b`）。
///
/// 两种形态都对不上就整段当 url（用户手打的未加引号标题我们无法
/// 区分，按原文交给 CommonMark 处理）。
fn split_draft_url_title(text: &str) -> (&str, Option<&str>) {
    if let Some(rest) = text.strip_prefix('<')
        && let Some(gt) = rest.find('>')
    {
        let url = &text[..gt + 2];
        let after = &text[gt + 2..];
        // 尖括号后面只认「空格 + 引号标题 + 收尾引号」
        if after.starts_with(" \"") && after.ends_with('"') && after.len() >= 3 {
            return (url, Some(&after[2..after.len() - 1]));
        }
        return (url, None);
    }
    if text.ends_with('"')
        && let Some(i) = text.find(" \"")
    {
        return (&text[..i], Some(&text[i + 2..text.len() - 1]));
    }
    (text, None)
}

/// url 含裸空格时包进 `<>`（CommonMark 的转义形式）；已经是尖括号
/// 形式的原样保留。
fn wrap_url_if_spaced(url: &str) -> String {
    if url.contains(char::is_whitespace) && !url.starts_with('<') {
        format!("<{url}>")
    } else {
        url.to_string()
    }
}

impl Editor {
    /// 给选区套 / 去掉一对行内标记（`**` 加粗、`*` 斜体、`` ` `` 代码）。
    ///
    /// 工具栏按钮和 Ctrl+B / Ctrl+I / Ctrl+K 走同一个入口 —— 早先这段
    /// 逻辑内联在按键分支里，加按钮时若照抄一遍就会有两份实现。
    pub(crate) fn toggle_inline_marker(&mut self, marker: &str, cx: &mut Context<Self>) {
        // 先吸出隐藏标记：选区端点落在 `**` 里时，套标记会把标记劈开
        self.snap_selection();
        if self.doc.toggle_inline(marker) {
            self.after_edit(cx);
        }
    }
}

/// 链接悬停判定的横向容差（px）：大约一个字宽。
const LINK_HOVER_SLOP: f32 = 14.0;

/// 点击时按住这些键 = 打开链接而不是定位光标：Alt（本应用的约定，悬停
/// 提示写的就是它）、Ctrl（Typora 习惯）、macOS 的 Cmd。
pub(crate) fn opens_links(m: &gpui::Modifiers) -> bool {
    m.alt || m.control || m.platform
}
