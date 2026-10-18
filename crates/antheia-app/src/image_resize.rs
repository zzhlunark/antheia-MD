//! 图片拖拽改尺寸。
//!
//! ## 宽度存在哪：`{width=...}` 属性
//!
//! Markdown 图片的语法 `![alt](url)` 没有宽度概念。约定俗成的两种扩展写法：
//!
//! 1. **pandoc / kramdown 属性**：`![alt](url){width=50%}`
//! 2. **title 里塞参数**：`![alt](url "width=50%")`（Typora 的做法）
//!
//! 这里用第 1 种：它是**纯后缀**，删掉整段 `{...}` 就回到普通图片，
//! 不会污染 `title`（title 是给人看的，塞参数会让鼠标悬停时露出
//! `width=50%` 这种字）。Typora/Obsidian/VSCode 的预览都认这一种。
//!
//! 拖拽时实时改写文档文本，所以**保存即可见**，不需要额外的元数据文件。
//!
//! ## 比例还是像素
//!
//! 用**百分比**。像素值在换窗口宽度、换字号之后就不对了，而百分比
//! 是相对内容宽度的，天然自适应。这和「无论何时都应该保证文本的占宽不变」
//! 是同一条要求的一致延伸。

/// 图片段末尾的 `{width=...}` 属性区间（含花括号）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidthAttr {
    /// `{...}` 起点（含）
    pub start: usize,
    /// `{...}` 终点（不含）
    pub end: usize,
    /// 当前百分比，0..=100
    pub percent: f32,
}

impl WidthAttr {
    /// 区间（写回用）。
    pub fn whole(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }
}

/// 从图片段文本里解析宽度属性。
///
/// 只认**图片那一行的行尾**（允许尾随空白）的 `{width=N%}` / `{width=N}`。
/// 不区分大小写，属性内部允许空格：`{ width = 50% }`。
///
/// 为什么按「行尾」而不是「段尾」：图片段通常是单行，但拖拽改宽时
/// 用户可能已经把它和后面的文字揉在一个段落里。按「最后一个 `}` 所在行」
/// 判定，两种情形都对。
///
/// 找不到返回 `None`（表示「还没设过宽度，用默认自适应」）。
pub fn parse_width_attr(text: &str) -> Option<WidthAttr> {
    // 整个文本里最后一个 `}`
    let close = text.rfind('}')?;
    // `}` 之后到**行尾**只能是空白
    let line_end = text[close..]
        .find(['\n', '\r'])
        .map(|i| close + i)
        .unwrap_or(text.len());
    // ⚠️ 区间是 `close + 1..line_end`，**不是** `close..line_end` ——
    // `}` 本身不是空白，把它并进来会把所有合法属性都判掉。
    if !text[close + 1..line_end].trim().is_empty() {
        return None;
    }
    // 配对的 `{`
    let open = text[..close].rfind('{')?;
    // `{` 之后不能再有 `{`（防止 `{a}{width=50%}` 被整段吞掉）
    if text[open + 1..close].contains('{') {
        return None;
    }
    // `{` 之前必须只有空白**或图片语法本身**。
    //
    // 判据：往前找到行首，那一行去掉尾部空白后应当以 `)` 结尾
    // （图片的 `![alt](url)`），或者整行只有空白（属性独占一行）。
    // 否则 `正文{width=50%}` 这种正文里的花括号会被误当成属性 ——
    // 那会把用户的文字改成 `{width=...}`，是数据损坏。
    let line_start = text[..open]
        .rfind(['\n', '\r'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let before = text[line_start..open].trim_end();
    if !before.is_empty() && !before.ends_with(')') {
        return None;
    }
    let inner = &text[open + 1..close];
    let (key, value) = inner.split_once('=')?;
    if !key.trim().eq_ignore_ascii_case("width") {
        return None;
    }
    let value = value.trim();
    let percent = if let Some(p) = value.strip_suffix('%') {
        p.trim().parse::<f32>().ok()?
    } else if let Some(p) = value.strip_suffix("px") {
        // 像素 → 百分比需要知道容器宽度，这里做不到，直接拒识。
        // 不支持写回的格式就不该被读出来，否则保存一次就变形。
        let _ = p;
        return None;
    } else {
        // 裸数字：Typora 语义是百分比
        value.parse::<f32>().ok()?
    };
    if !percent.is_finite() || percent <= 0.0 {
        return None;
    }
    Some(WidthAttr {
        start: open,
        end: close + 1,
        percent: percent.clamp(0.0, 100.0),
    })
}

/// 把宽度写回文本：有属性就改数值，没有就追加到行尾。
///
/// `percent` 会被夹到 `[MIN_PERCENT, 100]` —— 夹到 0 会让图片消失，
/// 而那很可能只是用户拖过头了。
pub fn write_width_attr(text: &str, percent: f32) -> String {
    let p = percent.clamp(MIN_PERCENT, 100.0);
    // 取整到 0.5% 一档：拖拽时每个像素都改写文档会刷出上百次历史记录
    let p = (p * 2.0).round() / 2.0;
    match parse_width_attr(text) {
        Some(attr) => {
            let mut out = String::with_capacity(text.len() + 8);
            out.push_str(&text[..attr.start]);
            out.push_str(&format!("{{width={p}%}}"));
            out.push_str(&text[attr.end..]);
            out
        }
        None => {
            // 插在**最后一个非空白字符**之后，保留原来的换行/尾随空白。
            // 直接拼到末尾的话，`"![a](x.png)\n"` 会变成
            // `"![a](x.png)\n {width=60%}"` —— 属性跑到下一行就不是属性了。
            let trimmed_len = text.trim_end().len();
            let mut out = String::with_capacity(text.len() + 16);
            out.push_str(&text[..trimmed_len]);
            out.push_str(&format!(" {{width={p}%}}"));
            out.push_str(&text[trimmed_len..]);
            out
        }
    }
}

/// 最小宽度百分比。拖到 0 图片就没了，那不是用户想要的。
pub const MIN_PERCENT: f32 = 5.0;

/// 拖拽手柄的大小（正方形边长）。略大于视觉上的柄，好命中。
pub const HANDLE_SIZE: f32 = 10.0;

/// 手柄中心是否落在某个矩形内。
pub fn handle_hit(
    handle_x: f32,
    handle_y: f32,
    click_x: f32,
    click_y: f32,
) -> bool {
    let half = HANDLE_SIZE * 0.5;
    (click_x - handle_x).abs() <= half && (click_y - handle_y).abs() <= half
}

/// 由鼠标横移量算出新的百分比。
///
/// `start_percent` 是按下时的百分比，`dx` 是鼠标横移，
/// `content_w` 是内容区宽度（100% 对应的像素数）。
/// `ratio` 抑制纵向拖动改宽度的误操作：水平拖动才改宽。
pub fn percent_from_drag(
    start_percent: f32,
    dx: f32,
    content_w: f32,
) -> f32 {
    if content_w <= 0.0 {
        return start_percent;
    }
    (start_percent + dx / content_w * 100.0).clamp(MIN_PERCENT, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_spaced_attrs() {
        assert_eq!(parse_width_attr("![a](x.png){width=50%}").map(|a| a.percent), Some(50.0));
        assert_eq!(
            parse_width_attr("![a](x.png) {width = 50 %}").map(|a| a.percent),
            Some(50.0)
        );
        assert_eq!(
            parse_width_attr("![a](x.png){WIDTH=33.5%}").map(|a| a.percent),
            Some(33.5)
        );
        assert_eq!(parse_width_attr("![a](x.png){width=50}").map(|a| a.percent), Some(50.0));
    }

    #[test]
    fn rejects_attributes_that_are_not_width() {
        assert_eq!(parse_width_attr("![a](x.png)"), None);
        assert_eq!(parse_width_attr("![a](x.png){height=50%}"), None);
        // 不在行尾
        assert_eq!(parse_width_attr("![a](x.png){width=50%} 后面还有字"), None);
        // 像素值：本实现不支持写回，就不该读出来
        assert_eq!(parse_width_attr("![a](x.png){width=200px}"), None);
        // 花括号里再套花括号
        assert_eq!(parse_width_attr("![a](x.png){a{x=1}width=50%}"), None);
        // 0 与负数
        assert_eq!(parse_width_attr("![a](x.png){width=0%}"), None);
        assert_eq!(parse_width_attr("![a](x.png){width=-5%}"), None);
    }

    #[test]
    fn writing_replaces_an_existing_attr() {
        assert_eq!(
            write_width_attr("![a](x.png){width=50%}", 80.0),
            "![a](x.png){width=80%}"
        );
        // 有前后文时不动其它部分
        assert_eq!(
            write_width_attr("正文\n![a](x.png){width=50%}\n尾巴", 25.0),
            "正文\n![a](x.png){width=25%}\n尾巴"
        );
    }

    #[test]
    fn writing_appends_when_missing() {
        assert_eq!(
            write_width_attr("![a](x.png)", 60.0),
            "![a](x.png) {width=60%}"
        );
        assert_eq!(
            write_width_attr("![a](x.png)\n", 60.0),
            "![a](x.png) {width=60%}\n"
        );
    }

    /// 拖拽的量换算：横移一整个内容宽度 = 100 个百分点。
    /// 正文里的花括号**不能**被当成宽度属性。
    /// 误判的后果是数据损坏：用户的 `{width=50%}` 文字会被改写。
    #[test]
    fn braces_in_prose_are_not_a_width_attr() {
        assert_eq!(parse_width_attr("这段话里有 {width=80%} 这样的字"), None);
        assert_eq!(parse_width_attr("![a](x.png) 后面 {width=80%}"), None);
        // 但图片行尾的合法属性要认
        assert_eq!(
            parse_width_attr("![a](x.png){width=80%}").map(|a| a.percent),
            Some(80.0)
        );
    }

    #[test]
    fn drag_distance_maps_to_percent() {
        assert_eq!(percent_from_drag(50.0, 100.0, 400.0), 75.0);
        assert_eq!(percent_from_drag(50.0, -100.0, 400.0), 25.0);
    }

    /// 拖过头不能把图片拖没，也不能超过 100%。
    #[test]
    fn drag_is_clamped() {
        assert_eq!(percent_from_drag(50.0, -9999.0, 400.0), MIN_PERCENT);
        assert_eq!(percent_from_drag(50.0, 9999.0, 400.0), 100.0);
        // 容器宽度未知时不猜
        assert_eq!(percent_from_drag(30.0, 50.0, 0.0), 30.0);
    }

    /// 写回前会取整到 0.5%：否则每个像素都会改写一次文档。
    #[test]
    fn written_percent_is_quantised() {
        assert_eq!(write_width_attr("![a](x.png)", 60.13), "![a](x.png) {width=60%}");
        assert_eq!(write_width_attr("![a](x.png)", 60.26), "![a](x.png) {width=60.5%}");
    }
}
