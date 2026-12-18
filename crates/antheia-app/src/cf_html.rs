//! 富文本剪贴板读取：Windows CF_HTML、macOS public.html 与 Linux text/html。
//!
//! ## 为什么需要它
//!
//! 系统剪贴板接口通常只读 `CF_UNICODETEXT`。从浏览器 / Word / 邮件
//! 复制富文本时，剪贴板里同时有 HTML 版和纯文本版 —— 我们拿到的是
//! 纯文本版，格式全丢；`html_paste` 的 HTML→Markdown 转换只有
//! 在纯文本「看起来像 HTML 源码」时才会触发，实际很少满足。
//! 这里直接把 CF_HTML 读出来，让富文本粘贴真正可达。
//!
//! ## CF_HTML 的格式
//!
//! 头部是一串文本行（`Version:` / `StartHTML:` / `EndHTML:` /
//! `StartFragment:` / `EndFragment:`），后面跟 HTML 字节流。偏移是
//! 整个载荷的字节偏移，`StartFragment..EndFragment` 圈出用户实际
//! 选中的部分（外面的 `<html><body>` 是包装）。解析失败返回 `None`
//! —— 宁可退化到纯文本粘贴，也不能粘出乱码。
//!
//! 线程：必须在主线程调用（剪贴板是线程亲和的，粘贴
//! action 就在主线程）。

/// 从 CF_HTML 载荷里解析出片段 HTML。
///
/// 纯函数：输入是原始字节（剪贴板里拿到的），输出是用户选中的 HTML。
/// 头部字段容错：值可能有前导零也可能没有、行序不保证、`\r\n` 结尾。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_cf_html(raw: &[u8]) -> Option<String> {
    // 头部是 ASCII 文本，按行扫到第一个空行（或直接扫到 html 开始）。
    let header_end = find_header_end(raw);
    let header = &raw[..header_end];
    let text = String::from_utf8_lossy(header);
    let mut start_fragment: Option<usize> = None;
    let mut end_fragment: Option<usize> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("StartFragment:") {
            start_fragment = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("EndFragment:") {
            end_fragment = v.trim().parse().ok();
        }
    }
    let (lo, hi) = (start_fragment?, end_fragment?);
    // 偏移合法性：必须落在载荷内且成对
    if lo >= hi || hi > raw.len() {
        return None;
    }
    let mut fragment = String::from_utf8_lossy(&raw[lo..hi]).to_string();
    // 有的来源把 <!--StartFragment--> 注释留在片段里，剥掉
    fragment = fragment
        .replace("<!--StartFragment-->", "")
        .replace("<!--EndFragment-->", "");
    if fragment.trim().is_empty() {
        return None;
    }
    Some(fragment)
}

/// 找头部结束位置：第一个空行或以 `<` 开头的行的行首（字节偏移）。
///
/// 必须按字节扫描：行终止符可能是 CR-LF 也可能是 LF，按「每行 +1」
/// 累计会把头部截短 —— 末尾字段少一位数字、解析出错误偏移，
/// EndFragment 越界判定误杀，整体返回 None（测试抓住过）。
#[cfg_attr(not(windows), allow(dead_code))]
fn find_header_end(raw: &[u8]) -> usize {
    let mut pos = 0usize;
    while pos < raw.len() {
        let line_end = raw[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| pos + i + 1)
            .unwrap_or(raw.len());
        let t = String::from_utf8_lossy(&raw[pos..line_end]);
        let t = t.trim();
        if t.is_empty() || t.starts_with('<') {
            return pos;
        }
        pos = line_end;
    }
    raw.len()
}

#[cfg(windows)]
pub fn read_clipboard_html() -> Option<String> {
    use windows::core::w;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    unsafe {
        let format = RegisterClipboardFormatW(w!("HTML Format"));
        if format == 0 {
            return None;
        }
        if IsClipboardFormatAvailable(format).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(format).ok()?;
            // GetClipboardData 给 HANDLE，Global 系列要 HGLOBAL ——
            // 同一个裸指针，包一层就是（windows crate 的两类型定义）。
            let handle = HGLOBAL(handle.0 as *mut core::ffi::c_void);
            let ptr = GlobalLock(handle) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let size = GlobalSize(handle);
            let bytes = std::slice::from_raw_parts(ptr, size);
            // CF_HTML 的实际内容可能在 GlobalSize 内提前结束（尾部补零），
            // 先按 0 截一刀再解析
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(size);
            let parsed = parse_cf_html(&bytes[..end]);
            let _ = GlobalUnlock(handle);
            parsed
        })();
        let _ = CloseClipboard();
        result
    }
}

/// 片段里有没有值得转 Markdown 的富文本结构。
///
/// 这是富文本粘贴的门槛：从 VS Code 复制代码也带
/// CF_HTML —— 那是语法高亮的 span 壳，转成 Markdown 只会把代码改坏。
/// 只有大字标题 / 段落 / 加粗斜体 / 列表 / 表格 / 链接这些
/// 「纯文本版表达不了」的结构出现时才值得转；span / pre / code 壳
/// 一律不算 —— 粘代码走纯文本，一个字节都不动。
///
/// `<p>` 必须带结束尖括号：裸 `<p` 会把 `<pre>` 也匹配上，
/// 「代码壳不转」的门槛就漏了（测试 rich_structure_gate 抓住）。
pub fn has_rich_structure(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    const RICH: &[&str] = &[
        "<p>", "<p ", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<b>", "<strong", "<i>", "<em>",
        "<ul", "<ol", "<table", "<a ", "<blockquote", "<o:p>",
    ];
    RICH.iter().any(|tag| lower.contains(tag))
}

#[cfg(target_os = "macos")]
pub fn read_clipboard_html() -> Option<String> {
    crate::platform::macos::clipboard_html()
}

#[cfg(target_os = "linux")]
pub fn read_clipboard_html() -> Option<String> {
    cpui::clipboard::html()
}

/// 其余平台沿用纯文本粘贴。
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn read_clipboard_html() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 标准 Word / 浏览器来源：头部字段 + 包装标签 + 片段。
    ///
    /// 构造要点：StartFragment/EndFragment 是载荷的绝对字节偏移，
    /// 头部行长度固定后 = 头部总长 + 片段在 HTML 里的偏移。
    #[test]
    fn parses_the_fragment_out_of_a_standard_payload() {
        let html = "<html><body><!--StartFragment--><p>你好 **世界**</p><!--EndFragment--></body></html>";
        let head = format!(
            "Version:0.9\r\nStartHTML:{:09}\r\nEndHTML:{:09}\r\nStartFragment:{:09}\r\nEndFragment:{:09}\r\n",
            0, 0, 0, 0
        );
        let frag_start = head.len() + "<html><body><!--StartFragment-->".len();
        let frag_end = frag_start + "<p>你好 **世界**</p>".len();
        let payload = format!(
            "Version:0.9\r\nStartHTML:{:09}\r\nEndHTML:{:09}\r\nStartFragment:{:09}\r\nEndFragment:{:09}\r\n{html}",
            head.len(),
            head.len() + html.len(),
            frag_start,
            frag_end
        );
        let got = parse_cf_html(payload.as_bytes()).unwrap();
        assert_eq!(got, "<p>你好 **世界**</p>");
    }

    /// 缺字段 / 偏移越界 / 空片段 → `None`，不 panic。
    #[test]
    fn malformed_payloads_return_none() {
        assert_eq!(parse_cf_html(b"Version:0.9\r\nno fields here"), None);
        assert_eq!(
            parse_cf_html(b"StartFragment:0005\r\nEndFragment:0002\r\nhtml"),
            None,
            "lo >= hi 要拒绝"
        );
        assert_eq!(
            parse_cf_html(b"StartFragment:0001\r\nEndFragment:9999\r\nshort"),
            None,
            "越界要拒绝"
        );
        // 全空片段
        let p = b"StartFragment:0003\r\nEndFragment:0003\r\nabc";
        assert_eq!(parse_cf_html(p), None);
    }

    /// 富文本结构门槛：VS Code 的 span 壳不算，真正的段落/强调算。
    #[test]
    fn rich_structure_gate() {
        // VS Code 复制代码的典型壳：只有 span —— 不该转
        assert!(!has_rich_structure(
            r#"<span style="color:#c678dd">fn</span> <span>main()</span>"#
        ));
        // 纯 pre/code 壳 —— 不该转
        assert!(!has_rich_structure("<pre><code>let x = 1;</code></pre>"));
        // Word / 网页的段落与强调 —— 该转
        assert!(has_rich_structure("<p>你好 <b>世界</b></p>"));
        assert!(has_rich_structure("<h1>标题</h1>"));
        assert!(has_rich_structure(r#"<a href="https://x.com">链接</a>"#));
        // Word 的命名空间标签也算（<o:p> 是 Word 段落的标志）
        assert!(has_rich_structure("<o:p>段落</o:p>"));
    }

    /// 片段里的 StartFragment 注释被剥掉。
    ///
    /// 构造要点：量头部长度用的占位值与实值的位数必须一致
    /// （都是 `{:09}`）。早先用 8 位占位量长度、9 位实值格式化，
    /// 偏移整体差 2，片段切错位置 —— 解析器无辜，测试构造错了。
    #[test]
    fn fragment_comments_are_stripped() {
        let html = "<!--StartFragment-->正文<!--EndFragment-->";
        let head_zeroed = format!(
            "Version:0.9\r\nStartFragment:{:09}\r\nEndFragment:{:09}\r\n",
            0, 0
        );
        let fs = head_zeroed.len() + "<!--StartFragment-->".len();
        let fe = fs + "正文".len();
        let payload = format!(
            "Version:0.9\r\nStartFragment:{:09}\r\nEndFragment:{:09}\r\n{html}",
            fs, fe
        );
        assert_eq!(
            payload.len(),
            head_zeroed.len() + html.len(),
            "占位与实值位数不一致，量出的偏移全是错的"
        );
        let got = parse_cf_html(payload.as_bytes()).unwrap();
        assert_eq!(got, "正文");
    }
}
