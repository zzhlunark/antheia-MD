//! PDF 排版构件：CJK 字体查找、`PdfLine` / `PdfItem` / `PdfBuilder` 与配色。

use super::*;

/// 按平台顺序找第一个可用的 TrueType 中文字体。
///
/// 只认 `.ttf`（glyf 轮廓）：CIDFontType2 的 FontFile2 要求 TrueType 字体程序，
/// CFF 轮廓（.otf、Noto CJK）走的是另一条 CIDFontType0 路线，这里不做。
/// 找不到 `.ttf` 时才退而求其次读 `.ttc`（第一层面）—— 主流阅读器对
/// FontFile2 里的 TTC 容忍度不一，但比导不出强。
pub(crate) fn find_cjk_font() -> Option<Vec<u8>> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if cfg!(windows) {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let fonts = std::path::Path::new(&windir).join("Fonts");
        for name in ["simhei.ttf", "Deng.ttf", "simkai.ttf", "simfang.ttf", "msyh.ttf"] {
            candidates.push(fonts.join(name));
        }
    } else if cfg!(target_os = "macos") {
        for p in [
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }
    } else {
        for p in [
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/arphic/uming.ttc",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }
    }
    let read_ttf = |p: &std::path::Path| {
        let is_ttf = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ttf"));
        if is_ttf {
            std::fs::read(p).ok().map(|b| (true, b))
        } else {
            std::fs::read(p).ok().map(|b| (false, b))
        }
    };
    // 先找 .ttf（规范内嵌），找不到再拿 .ttc 兜底
    let mut fallback = None;
    for p in candidates {
        if let Some((is_ttf, bytes)) = read_ttf(&p) {
            if is_ttf {
                return Some(bytes);
            }
            fallback = fallback.or(Some(bytes));
        }
    }
    fallback
}

/// 一条已断好行的文字。
pub(crate) struct PdfLine {
    pub(crate) text: String,
    pub(crate) size: f32,
    pub(crate) color: [u8; 3],
    /// 相对内容区左缘的缩进
    pub(crate) indent: f32,
    /// 行底色（代码块浅灰）
    pub(crate) bg: Option<[u8; 3]>,
    /// 这是第几级标题（1..6）；`None` = 普通行。
    /// 用来在组页时记录书签的落点。
    pub(crate) heading: Option<u8>,
    /// **段前不换页**标记：这一行不许落在页底成为最后一行。
    ///
    /// 用在标题上 —— 「标题孤零零留在页底、正文翻到下一页」是排版里
    /// 最刺眼的一种难看。做法是组页时预判：如果这一行之后**紧跟着**
    /// 的行放不下，就整块（标题 + 接下来几行）一起换页。
    pub(crate) keep_with_next: bool,
}

pub(crate) enum PdfItem {
    Line(PdfLine),
    /// 段前/段后空白（pt）
    Gap(f32),
    /// 水平分隔线。带自己的宽度/粗细/颜色，因为一级标题上方那条
    /// 主色短线与 `---` 分隔线用的是同一种绘制、参数完全不同。
    Rule {
        /// 线宽（pt）。0 表示铺满内容宽。
        width: f32,
        thickness: f32,
        color: [u8; 3],
    },
    /// 一张位图。`image` 是它在 `PdfBuilder::images` 里的下标。
    Image {
        index: usize,
    },
}

pub(crate) struct PdfBuilder {
    pub(crate) items: Vec<PdfItem>,
    /// 字宽表：char → PDF 单位（size=1 时）的 advance
    pub(crate) widths: std::collections::HashMap<char, f32>,
    /// 要嵌进 PDF 的位图。**去重**：同一张图在文档里出现多次
    /// （很常见，比如一个 logo）只该写一份 XObject。
    pub(crate) images: Vec<PdfImage>,
    /// 去重用的键：源路径。同一路径只解一次、只嵌一次。
    pub(crate) image_dedup: std::collections::HashMap<String, usize>,
    /// 图片路径的解析基准（文档所在目录）。
    pub(crate) base_dir: std::path::PathBuf,
}

impl PdfBuilder {
    /// 只为**排版**用的构造（不含图片上下文）。
    ///
    /// 测试里量断行时用得上：不需要真实目录，也不会去读文件。
    #[cfg(test)]
    pub(crate) fn for_wrapping(widths: std::collections::HashMap<char, f32>) -> Self {
        Self {
            items: Vec::new(),
            widths,
            images: Vec::new(),
            image_dedup: std::collections::HashMap::new(),
            base_dir: std::path::PathBuf::new(),
        }
    }

    /// 取一张图在 `images` 里的下标；同路径复用。
    ///
    /// 返回 `None` 表示这张图读不出来（文件不存在 / 格式不支持）——
    /// 调用方据此退回文字占位，**不静默丢掉**。
    pub(crate) fn image_index(&mut self, src: &str) -> Option<usize> {
        if let Some(&i) = self.image_dedup.get(src) {
            return Some(i);
        }
        let path = resolve_image_path(&self.base_dir, src)?;
        let img = match load_pdf_image(&path) {
            Some(i) if i.width > 0 && i.height > 0 => i,
            _ => return None,
        };
        let index = self.images.len();
        self.images.push(img);
        // 键用 `src` 而不是路径：Markdown 里写同一个地址的两种形式
        // （`a.png` 与 `./a.png`）会各自解一次，代价可接受；
        // 按路径去重要处理规范化，反而容易出错。
        self.image_dedup.insert(src.to_string(), index);
        Some(index)
    }
}

impl PdfBuilder {
    fn char_w(&self, c: char) -> f32 {
        self.widths.get(&c).copied().unwrap_or(0.5)
    }

    pub(crate) fn text_width(&self, s: &str) -> f32 {
        s.chars().map(|c| self.char_w(c)).sum()
    }

    /// 按宽度断行。CJK 处随时可断；拉丁词尽量不断
    /// （回退到本行最后一个空白/CJK 边界）。
    pub(crate) fn wrap(&self, text: &str, size: f32, max_w: f32) -> Vec<String> {
        let limit = max_w / size; // 归一到 size=1
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let mut cur = String::new();
            let mut cur_w = 0.0f32;
            let mut last_break: Option<usize> = None;
            let mut it = para.char_indices();
            let mut consumed_up_to = 0usize;
            while let Some((i, c)) = it.next() {
                let w = self.char_w(c);
                if cur_w + w > limit && !cur.is_empty() {
                    let cut = match last_break {
                        // 断点太靠前就宁可硬拆：一行全是拉丁字母时不能死循环
                        Some(b) if b > cur.len() / 4 => b,
                        _ => cur.len(),
                    };
                    let rest_start = if cut == cur.len() { i } else { cut };
                    lines.push(cur[..cut].trim_end().to_string());
                    let rest = &para[rest_start..];
                    cur.clear();
                    cur_w = 0.0;
                    last_break = None;
                    consumed_up_to = rest_start;
                    for rc in rest.chars() {
                        cur.push(rc);
                        cur_w += self.char_w(rc);
                    }
                    if cur_w <= limit {
                        break; // 剩余部分整体放得下（rest 前缀就是整段剩余）
                    }
                    continue;
                }
                cur.push(c);
                cur_w += w;
                consumed_up_to = i + c.len_utf8();
                let breakable = c.is_whitespace() || !c.is_ascii();
                if breakable {
                    last_break = Some(cur.len());
                }
            }
            if consumed_up_to < para.len() && cur.is_empty() {
                cur.push_str(&para[consumed_up_to..]);
            }
            lines.push(cur);
        }
        lines
    }
}

/// 给列表选一个**字体里真的有**的项目符号。
///
/// 中文黑体（simhei）**没有 `•`(U+2022)** —— 直接写 `•` 会落到
/// notdef（gid 0），画出来是个位置不对的小方块或空白。
/// 这里按优先级退让，最后兜底 `-`（ASCII 连字符，几乎所有字体都有）。
pub(crate) fn bullet_for(face: &ttf_parser::Face) -> String {
    for c in ['•', '·', '∙', '・', '-'] {
        if face.glyph_index(c).is_some_and(|g| g.0 != 0) {
            return format!("{c} ");
        }
    }
    "- ".to_string()
}

pub(crate) fn pdf_color(c: Rgb) -> [u8; 3] {
    [c.r, c.g, c.b]
}

pub(crate) fn callout_pdf_color(kind: CalloutKind) -> [u8; 3] {
    match kind {
        CalloutKind::Note => [0x3d, 0x6d, 0xb0],
        CalloutKind::Tip => [0x33, 0x86, 0x5a],
        CalloutKind::Important => [0x74, 0x53, 0xb2],
        CalloutKind::Warning => [0xa6, 0x74, 0x1f],
        CalloutKind::Caution => [0xb2, 0x4d, 0x4d],
        // 未收录类型：中性灰，与屏幕端的中性档同一观感
        CalloutKind::Custom => [0x6e, 0x6e, 0x73],
    }
}

/// 块文本：行内片段在源码里的原样拼接。
pub(crate) fn block_text(block: &Block, source: &str) -> String {
    block
        .inlines
        .iter()
        .filter_map(|s| source.get(s.src.clone()))
        .collect::<String>()
}
