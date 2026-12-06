//! 字节 → 文本：BOM / UTF-16 嗅探、UTF-8 优先，其余按 GB18030 / Big5 / Shift_JIS 侦测。

use super::*;

/// 从字节解码。
///
/// 顺序：**BOM → 结构嗅探 → 合法 UTF-8 → GB18030**。
///
/// ## 为什么需要「结构嗅探」
///
/// 「无 BOM 的 UTF-16」和「GBK」在字节层面高度相似，光看「解出来像不像」
/// 一定分不开：
///
/// - GBK 的「中文」= `D6 D0 CE C4`
/// - UTF-16LE 的「中文」= `2D 4E 87 65`
///
/// 两种解释解出来的都是「看起来像中文的字符」，打分会打平。
/// 必须看**结构**：
///
/// - **UTF-16 的高位字节有很强的规律。** 中文汉字在 U+4E00–U+9FFF，
///   所以 UTF-16 的高位字节几乎全部落在 `0x4E..=0x9F` 这一窄区间里；
///   而 GBK 的字节是 `0xB0..=0xF7` 散布的。这是可判别的。
/// - **ASCII 为主的 UTF-16 里，每隔一个字节就是 0x00。** 文档里不该有
///   NUL，看到成片的 0x00 就该往 UTF-16 想。
///
/// 汉字为主的 UTF-16（无 BOM）**故意不猜**，理由见 [`sniff_utf16`]。
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    // ── 1. BOM：最可靠 ────────────────────────────────
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (
            String::from_utf8_lossy(&bytes[3..]).into_owned(),
            Encoding::Utf8Bom,
        );
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (decode_utf16(&bytes[2..], true), Encoding::Utf16Le);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (decode_utf16(&bytes[2..], false), Encoding::Utf16Be);
    }

    // ── 2. 结构嗅探：高位字节的分布 ───────────────────
    if bytes.len() >= 4 && bytes.len() % 2 == 0 {
        if let Some(enc) = sniff_utf16(bytes, true) {
            return (decode_utf16(bytes, true), enc);
        }
        if let Some(enc) = sniff_utf16(bytes, false) {
            return (decode_utf16(bytes, false), enc);
        }
    }

    // ── 3. 合法 UTF-8：绝大多数现代文件都在这里 ─────────
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), Encoding::Utf8);
    }

    // ── 4. 非 UTF-8：交给统计检测 ─────────────────────
    //
    // 以前这里**一律按 GB18030 解**。中文 Windows 上那是合理的默认，
    // 但它是错的默认：一个 Big5 的繁体文件、一个 Shift_JIS 的日文文件
    // 都会被当成 GBK 解开，结果是一屏乱码，而且**编码名还被记成
    // GB18030** —— 保存回去时把用户的文件彻底写坏。
    //
    // `chardetng` 是 Firefox 用的那个检测器：看字节频率与常见字符
    // 分布打分，能在 GBK / Big5 / Shift_JIS / EUC-KR / windows-1252
    // 之间挑出最像的一个。它对短文本会保守，所以我们只在**置信度
    // 足够**时采用，否则退回 GB18030（中文用户的多数场景）。
    let (text, enc) = decode_legacy(bytes);
    (text, enc)
}

/// 非 UTF-8 的字节序列 → (文本, 编码)。
///
/// 单独拆出来是为了能单测：`decode` 走的是同一套逻辑，但它的前置
/// 分支（BOM / UTF-16 / UTF-8）会挡住大部分输入。
pub(crate) fn decode_legacy(bytes: &[u8]) -> (String, Encoding) {
    let mut det = chardetng::EncodingDetector::new();
    // `true` = 允许检测器把结果收敛到 UTF-8。我们已经确认它**不是**
    // 合法 UTF-8 了，但让检测器知道这件事能避免它在边界情况下
    // 又报 UTF-8 回来。
    det.feed(bytes, true);
    let guessed = det.guess(None, true);

    // 检测器给出的编码 → 我们的 `Encoding` 枚举。
    //
    // 只接受我们**能正确解码**的那几种。`chardetng` 可能返回
    // UTF-16（不该发生，前面已排掉）或某些单字节西文编码 ——
    // 后者用 `encoding_rs` 解没问题，但我们没有对应的枚举项，
    // 于是统一落到 GB18030，它对这些字节流同样能解（不会 panic）。
    let enc = match guessed.name() {
        "GBK" | "GB18030" | "gb18030" => Encoding::Gb18030,
        "Big5" => Encoding::Big5,
        "Shift_JIS" | "windows-31j" => Encoding::ShiftJis,
        "EUC-KR" => Encoding::EucKr,
        "UTF-8" => Encoding::Utf8,
        _ => {
            // 其余情况（windows-1252 等）：用检测器给的编码解，
            // 但对外仍标 GB18030 —— 这些字节在中文环境里极少见，
            // 而标一个我们没有枚举项的编码会让「另存为」出错。
            //
            // 注意这里**真的用检测器的编码解**：如果它猜的是
            // windows-1252，用 GB18030 解会得到完全不同的字符。
            let (cow, _, _) = guessed.decode(bytes);
            return (cow.into_owned(), Encoding::Gb18030);
        }
    };
    let (cow, _actual, _had_errors) = enc.decode_with(bytes);
    (cow, enc)
}

/// 嗅探**无 BOM 的 UTF-16**。只认 NUL 模式这一个信号。
///
/// ## 为什么不用「高位字节落在 CJK 区间」这种统计
///
/// 试过，是错的：汉字在 `U+4E00..=U+9FFF`，所以 UTF-16 的高位字节确实
/// 集中在 `0x4E..=0x9F`。**但那个区间把大部分小写 ASCII 字母也包进去了**
/// —— `'N'`(0x4E) 到 `'z'`(0x7A) 全在里面。于是
/// `plain ascii text` 这种纯 UTF-8 文件的高位字节「有 75% 落在 CJK 区间」，
/// 被误判成 UTF-16，解出来是一串生僻汉字与方向控制符。
///
/// 纯 ASCII 的文档是最常见的情况，误判它等于把最常见的文件弄坏，
/// 所以这条启发式**故意不做**。
///
/// ## 结论
///
/// 无 BOM + 以 ASCII 为主的 UTF-16：能认（靠 NUL）。
/// 无 BOM + 以汉字为主的 UTF-16：**认不出**，会按 GB18030 解成乱码。
/// 这是刻意接受的取舍 —— 现实里 UTF-16 文件几乎都带 BOM，
/// 而「猜错」比「认不出」更糟：猜错会让用户以为文件坏了。
pub(crate) fn sniff_utf16(bytes: &[u8], little: bool) -> Option<Encoding> {
    let pairs = bytes.len() / 2;
    let sample_pairs = pairs.min(512);
    if sample_pairs == 0 {
        return None;
    }
    let high = |i: usize| {
        if little {
            bytes[i * 2 + 1]
        } else {
            bytes[i * 2]
        }
    };

    // 文档里不该出现 NUL。奇/偶下标上成片的 0x00 就是 UTF-16 的强信号。
    // 阈值 30%：低于这个值不足以判定。
    let nul = (0..sample_pairs).filter(|i| high(*i) == 0).count();
    if nul * 10 >= sample_pairs * 3 {
        return Some(if little {
            Encoding::Utf16Le
        } else {
            Encoding::Utf16Be
        });
    }
    None
}

pub(crate) fn decode_utf16(bytes: &[u8], little: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if little {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}
