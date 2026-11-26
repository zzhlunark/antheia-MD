//! 内容寻址的 `BlockId`：块指纹哈希与排版单元 id。

use super::*;

/// 快速 64 位哈希（FxHash 风格）：**每 8 字节一次乘法**，不是逐字节。
///
/// 这里踩过一个坑：最初用逐字节的 FNV-1a，在 20000 行的文档上光哈希就
/// 吃掉 **4ms** —— 每次按键要哈希全部单元的文本与结构指纹（约 700KB），
/// 而 FNV 每字节一次乘法、乘法延迟 3 周期，字节一多就比排版本身还贵。
/// 换成每 8 字节一次乘法后这一段降到 0.3ms 量级。
///
/// **刻意不用 `std::collections::hash_map::DefaultHasher`**：它的输出不保证
/// 跨 Rust 版本/平台稳定，而 `BlockId` 是「内容的函数」，用固定算法才好推理，
/// 将来想落盘复用也不会因为换编译器而全量失效。
#[derive(Clone, Copy)]
pub(crate) struct Fx(u64);

impl Fx {
    const K: u64 = 0x517c_c1b7_2722_0a95;

    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(Self::K);
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes([
                c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7],
            ]));
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.add(u64::from_le_bytes(buf));
        }
    }
}

/// 同时喂两个不同种子的哈希器，产出 128 位身份。
pub(crate) struct IdBuilder {
    a: Fx,
    b: Fx,
}

impl IdBuilder {
    fn new() -> Self {
        Self {
            a: Fx(0x9e37_79b9_7f4a_7c15),
            b: Fx(0xcbf2_9ce4_8422_2325),
        }
    }

    fn bytes(&mut self, s: &[u8]) {
        self.a.write(s);
        self.b.write(s);
    }
    fn u8(&mut self, v: u8) {
        self.a.add(v as u64);
        self.b.add(v as u64);
    }
    /// 16 位版。`InlineStyle::key()` 从 u8 涨到 u16 时要有对应入口，
    /// 否则调用方只能强转 —— 强转会丢掉高位，两种样式撞同一个指纹。
    fn u16(&mut self, v: u16) {
        self.a.add(v as u64);
        self.b.add(v as u64);
    }
    fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    fn usize(&mut self, v: usize) {
        self.a.add(v as u64);
        self.b.add(v as u64);
    }
    /// 带长度的字符串：避免 `"ab"+"c"` 与 `"a"+"bc"` 撞在一起。
    fn str(&mut self, s: &str) {
        self.usize(s.len());
        self.bytes(s.as_bytes());
    }
    /// f32 按**位**哈希：绕开 NaN / -0.0 的比较陷阱，且可复现。
    fn f32(&mut self, v: f32) {
        self.a.add(v.to_bits() as u64);
        self.b.add(v.to_bits() as u64);
    }
    fn finish(self) -> BlockId {
        BlockId(self.a.0, self.b.0)
    }
}

pub(crate) fn hash_kind(h: &mut IdBuilder, k: &BlockKind) {
    match k {
        BlockKind::Heading { level } => {
            h.u8(1);
            h.u8(*level);
        }
        BlockKind::Paragraph => h.u8(2),
        BlockKind::ListItem {
            depth,
            ordered,
            marker,
            checked,
        } => {
            h.u8(3);
            h.u8(*depth);
            h.bool(*ordered);
            h.str(marker);
            match checked {
                None => h.u8(0),
                Some(v) => {
                    h.u8(1);
                    h.bool(*v);
                }
            }
        }
        BlockKind::Footnote { id } => {
            h.u8(9);
            // id 要进哈希：换一个脚注 id 就得换一行，否则编辑
            // `[^1]` → `[^2]` 时命中旧缓存，画出来的还是旧内容
            h.str(id);
        }
        BlockKind::Quote => h.u8(4),
        // 目录块的**内容**由本文所有标题决定，而标题一变哈希就得变 ——
        // 否则改一个标题名，目录条目还是旧的（`h.epoch` 兜住了这件事，
        // 这里只负责把类型本身区分开）。
        BlockKind::Toc => h.u8(13),
        BlockKind::CodeBlock {
            lang,
            fence,
            fence_len,
            closed,
            // chash 不进结构指纹：它由源码决定，源码已在指纹里
            ..
        } => {
            h.u8(5);
            match lang {
                None => h.u8(0),
                Some(l) => {
                    h.u8(1);
                    h.str(l);
                }
            }
            h.u8(*fence as u8);
            h.usize(*fence_len);
            h.bool(*closed);
        }
        BlockKind::Table { align, has_header } => {
            h.u8(6);
            h.bool(*has_header);
            h.usize(align.len());
            for a in align {
                h.u8(match a {
                    Align::None => 0,
                    Align::Left => 1,
                    Align::Center => 2,
                    Align::Right => 3,
                });
            }
        }
        BlockKind::MathBlock => h.u8(7),
        BlockKind::Mermaid => h.u8(8),
        BlockKind::ThematicBreak => h.u8(9),
        BlockKind::Html => h.u8(10),
        BlockKind::FrontMatter => h.u8(12),
        BlockKind::Blank => h.u8(11),
    }
}

/// 把**解析结果**（不是源码文本）喂进哈希器。
///
/// 这是「上下文相关解析」的安全网：源码一字未改但解析变了（例如别处新增
/// 一条链接引用定义），指纹就变，于是这个单元按 miss 处理、老老实实重排。
pub(crate) fn fingerprint(block: &Block, h: &mut IdBuilder) {
    hash_kind(h, &block.kind);
    h.u8(block.callout.map_or(0, |kind| kind as u8 + 1));
    h.usize(block.src.end.saturating_sub(block.src.start));
    h.usize(block.inlines.len());
    for sp in &block.inlines {
        h.usize(sp.src.end.saturating_sub(sp.src.start));
        h.u16(sp.style.key());
    }
    h.usize(block.rows.len());
    for row in &block.rows {
        h.bool(row.header);
        h.usize(row.cells.len());
        for cell in &row.cells {
            h.usize(cell.len());
            for sp in cell {
                h.usize(sp.src.end.saturating_sub(sp.src.start));
                h.u16(sp.style.key());
            }
        }
    }
    h.usize(block.children.len());
    for ch in &block.children {
        fingerprint(ch, h);
    }
}

/// 排版参数的指纹。**只算一次**，所有单元共用。
///
/// 15 个 `f32` 字段逐个哈希是 30 次混合运算；放到每个单元里算，
/// 20000 行的文档要白做四十多万次 —— 提到循环外是白捡的。
pub(crate) fn params_id(params: &LayoutParams) -> (u64, u64) {
    let mut h = IdBuilder::new();
    h.f32(params.content_width);
    h.f32(params.body_size);
    h.f32(params.line_height);
    h.f32(params.ascent_ratio);
    h.f32(params.descent_ratio);
    for s in params.heading_scale {
        h.f32(s);
    }
    h.f32(params.code_scale);
    h.f32(params.inline_code_scale);
    h.f32(params.list_indent);
    h.f32(params.quote_indent);
    h.f32(params.radius);
    (h.a.0, h.b.0)
}

/// 单元的**内容身份**（见 [`UnitSpan::content_id`]）：与 `unit_id` 同一套
/// 指纹，可见性固定按 `Hidden`、不带光标分量。全量与增量路径必须都走这里，
/// 否则同一内容会算出两个 content_id。
pub(crate) fn unit_content_id(block: Option<&Block>, text: &str, params_id: (u64, u64)) -> BlockId {
    unit_id(block, text, MarkerMode::Hidden, params_id, None)
}

/// 一个单元的完整身份。
pub(crate) fn unit_id(
    block: Option<&Block>,
    text: &str,
    mode: MarkerMode,
    params_id: (u64, u64),
    caret_in_unit: Option<(usize, u32)>,
) -> BlockId {
    let mut h = IdBuilder::new();
    h.u8(match mode {
        MarkerMode::Hidden => 0,
        MarkerMode::Visible => 1,
        MarkerMode::All => 2,
    });
    // **光标落在本单元的第几行**（不在本单元则 None）。
    //
    // 必须进 id，否则 `try_update_in_place` 会按 id 相等直接复用旧行 ——
    // 而“单元级 mode 没变、每行可见性变了”这种情况（多行块内移动光标）
    // 正好 id 相等，于是复用了光标移动前的行，标记停在原处。
    // 不进 id 的话这条路径永远修不好：`plan_slice` 根本不会被调用。
    //
    // ⚠️ 这里存的是**光标落在哪个行内片段上**（片段序号），不是行号、
    // 也不是原始字节偏移。两个极端都不能用：
    //
    // - 只记「第几行」：同一行内左右移动光标算不出 id 变化，`**` 的
    //   可见性不更新，星号不跟着走。
    // - 记「原始字节偏移」：每打一个字 id 都变，于是 app 层按 id 存的
    //   **实测行高**每次按键都被丢掉、退回基线再顶回来 —— 用户看到
    //   「打字时光标附近轻微上下晃」。这是 `wrap_height_tests` 抓到的。
    //
    // 所以存 `(单元内第几行, 片段序号)`：只在光标跨行、或跨行内片段时
    // 改变。前者本来就要重排，后者本来就要改可见性；其余情况（在一段里
    // 顺次打字 / 左右移动）id 稳定，实测行高得以过继。早先只存片段序号：
    // 多行单元（代码块、软换行段落）里换到另一行、两行都不在任何片段上，
    // id 不变，围栏 / 行首标记停在旧行（随机编辑回归测出来的）。
    match caret_in_unit {
        Some((line, seg)) => {
            h.u8(1);
            h.usize(line);
            h.usize(seg as usize);
        }
        None => h.u8(0),
    }
    match block {
        Some(b) => {
            h.u8(1);
            fingerprint(b, &mut h);
        }
        // 不属于任何块的合成空行单元
        None => h.u8(0),
    }
    h.str(text);
    h.usize(params_id.0 as usize);
    h.usize(params_id.1 as usize);
    h.finish()
}
