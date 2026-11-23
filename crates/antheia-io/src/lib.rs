//! 文件读写：编码侦测、原子写、目录列举。
//!
//! 铁律：文件 IO 只在这里。下层 crate 保持纯内存，才能单测。
//!
//! 中文优先：Windows 上用记事本存 UTF-8 常带 BOM，老编辑器存 UTF-16，
//! 中文 Windows 的 ANSI 代码页是 GBK/GB18030。认错编码会直接显示成乱码，
//! 而用户看不出「是编码错了」还是「程序坏了」。

use std::borrow::Cow;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

pub mod watch;
pub use watch::{ExternalChange, FileWatcher};

/// 认出来的编码。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
    /// 繁体中文（台湾 / 香港）
    Big5,
    /// 日文
    ShiftJis,
    /// 韩文
    EucKr,
    /// 什么都没匹配上，按 UTF-8 解（可能含替换字符，但不会崩）
    Unknown,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 (BOM)",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Gb18030 => "GB18030",
            Encoding::Big5 => "Big5",
            Encoding::ShiftJis => "Shift_JIS",
            Encoding::EucKr => "EUC-KR",
            Encoding::Unknown => "未知",
        }
    }

    /// 用**这个**编码把字节解开。
    ///
    /// `TextEncoding`（`encoding_rs` 的单一编码）覆盖不到 UTF-16 ——
    /// 它只有 `decode_without_bom_handling`，而我们要的正是「不加 BOM、
    /// 用指定编码」这一件事。所以 UTF-16 单独走自己的路径。
    pub fn decode_with(self, bytes: &[u8]) -> (String, Self, bool) {
        match self {
            Encoding::Utf16Le => (decode_utf16(bytes, true), self, false),
            Encoding::Utf16Be => (decode_utf16(bytes, false), self, false),
            Encoding::Utf8 | Encoding::Utf8Bom => {
                (String::from_utf8_lossy(bytes).into_owned(), self, false)
            }
            Encoding::Unknown => (String::from_utf8_lossy(bytes).into_owned(), self, true),
            Encoding::Gb18030 => {
                let (cow, _, had) = encoding_rs::GB18030.decode(bytes);
                (cow.into_owned(), self, had)
            }
            Encoding::Big5 => {
                let (cow, _, had) = encoding_rs::BIG5.decode(bytes);
                (cow.into_owned(), self, had)
            }
            Encoding::ShiftJis => {
                let (cow, _, had) = encoding_rs::SHIFT_JIS.decode(bytes);
                (cow.into_owned(), self, had)
            }
            Encoding::EucKr => {
                let (cow, _, had) = encoding_rs::EUC_KR.decode(bytes);
                (cow.into_owned(), self, had)
            }
        }
    }
}

/// 行尾约定：**内存里永远只有 `\n`**，`\r` 只在读写盘的边界上出现。
///
/// Windows 的文本文件主流是 CRLF，而 `\r` 混进排版层会被当控制字形排进去
/// （BACKLOG P3）。与「沿用文件原有编码」是同一个思路：读入时归一化，
/// 保存时按打开时检测到的行尾还原。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Eol {
    #[default]
    Lf,
    Crlf,
}

impl Eol {
    /// 出现任何 `\r\n` 就按 CRLF 处理。混合行尾不去数多数派 —— 保存时
    /// 整份统一成 CRLF，与「有 CRLF 就是 Windows 文件」的直觉一致。
    pub fn detect(text: &str) -> Eol {
        if text.contains("\r\n") {
            Eol::Crlf
        } else {
            Eol::Lf
        }
    }

    /// `\r\n` → `\n`，孤立的 `\r`（老 Mac 行尾、剪贴板残留）也换成 `\n`。
    /// 纯 LF 文件只做一次 String 复制，不额外分配替换缓冲。
    pub fn normalize(text: &str) -> String {
        if !text.contains('\r') {
            return text.to_string();
        }
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// 保存前还原行尾。入参必须是已归一化的文本（只含 `\n`）。
    /// LF 走借用，只有 CRLF 文件才新建缓冲 —— 大文档自动保存是高频路径，
    /// 不能让 LF 文件也全文复制一遍。
    pub fn apply(self, text: &str) -> Cow<'_, str> {
        match self {
            Eol::Lf => Cow::Borrowed(text),
            Eol::Crlf => Cow::Owned(text.replace('\n', "\r\n")),
        }
    }
}

/// 读一个文本文件，自动侦测编码与行尾。
///
/// 返回 `(归一化后的文本, 编码, 行尾)`。BOM 会被剥掉 —— 否则文档开头
/// 会多一个不可见的字符，光标位置与用户预期差 1。文本统一为 LF，
/// 保存时用 `Eol::apply` 还原行尾；排版层、IME、查找替换、三路合并
/// 都不必再防 `\r`。
pub fn read_text(path: &Path) -> std::io::Result<(String, Encoding, Eol)> {
    let bytes = fs::read(path)?;
    let (text, enc) = decode(&bytes);
    let eol = Eol::detect(&text);
    Ok((Eol::normalize(&text), enc, eol))
}

pub fn read_asset(path: &Path, max_bytes: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Image file is too large",
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(std::io::Error::other("Image file is too large"));
    }
    Ok(bytes)
}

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
fn decode_legacy(bytes: &[u8]) -> (String, Encoding) {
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
/// 真要处理，把评分表加进来即可（`docs/PLAN.md` 记着这条）。
fn sniff_utf16(bytes: &[u8], little: bool) -> Option<Encoding> {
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

fn decode_utf16(bytes: &[u8], little: bool) -> String {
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

/// 原子写：先写临时文件再改名。
///
/// 直接覆盖原文件的话，中途崩溃/断电会留下**半截**文件 —— 对一个编辑器
/// 来说这是不可接受的（用户一天的稿子没了）。
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    write_atomic_encoded(path, text, Encoding::Utf8)
}

/// 保存沿用打开时的编码；不能把 UTF-16/GB18030 文件静默改成 UTF-8。
pub fn write_atomic_encoded(path: &Path, text: &str, encoding: Encoding) -> std::io::Result<()> {
    let bytes = match encoding {
        Encoding::Utf8 | Encoding::Unknown => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let little = encoding == Encoding::Utf16Le;
            let mut bytes = if little {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            bytes
        }
        Encoding::Gb18030 => {
            let (bytes, _, errors) = encoding_rs::GB18030.encode(text);
            if errors {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Text cannot be represented in GB18030",
                ));
            }
            bytes.into_owned()
        }
        // 用打开时检测到的编码写回去。**不能静默改成 UTF-8** ——
        // 用户拿到的是「文件好好的，但别的工具打不开了」。
        Encoding::Big5 | Encoding::ShiftJis | Encoding::EucKr => {
            let te = match encoding {
                Encoding::Big5 => encoding_rs::BIG5,
                Encoding::ShiftJis => encoding_rs::SHIFT_JIS,
                _ => encoding_rs::EUC_KR,
            };
            let (bytes, _, errors) = te.encode(text);
            if errors {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Text cannot be represented in {}", encoding.name()),
                ));
            }
            bytes.into_owned()
        }
    };
    write_bytes_atomic(path, &bytes)
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "untitled.md".to_string());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = dir.join(format!(
        ".{file_name}.{}.{}.{}.antheia-tmp",
        std::process::id(),
        stamp,
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        if let Ok(metadata) = fs::metadata(path) {
            f.set_permissions(metadata.permissions())?;
        }
        f.sync_all()?;
        drop(f);
        // rename 失败时原文件必须保留；删掉原文件再试会造成不可恢复的数据丢失。
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 目录下一层的 Markdown 文件（只这一层，用于平铺列表）。
pub fn list_markdown_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            continue;
        }
        if is_markdown_path(&p) {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// 这个路径是不是 Markdown 文档（按扩展名）。
pub fn is_markdown_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let e = e.to_ascii_lowercase();
            e == "md" || e == "markdown" || e == "mdown" || e == "mkd"
        })
        .unwrap_or(false)
}

/// 递归遍历时**一律不进**的目录名。
///
/// 这些目录里几乎不可能有用户想看的 Markdown，但会有几万个文件：
/// 一个前端项目的 `node_modules` 就能让「打开文件夹」卡十几秒，
/// 而且搜索结果全是许可证和 README 噪声。
///
/// 判据是「**工具生成的、用户不会手写笔记的地方**」，不是「看起来像
/// 无关内容」。所以 `docs/`、`notes/` 这类常见笔记目录不在名单里 ——
/// 那恰恰是用户要搜的。
const SKIP_DIR_NAMES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".idea",
    ".vscode",
    ".next",
    ".cache",
];

/// 递归遍历的深度上限。
///
/// 防的是**符号链接成环**（`a/b -> a`）：`read_dir` 会跟着链接一路走下去，
/// 没有上限就是无限循环 + 无限内存。深度 24 远超正常笔记的嵌套。
const MAX_DEPTH: usize = 24;

/// 递归遍历时默认最多收集多少个文件。
///
/// 「打开文件夹」是给普通用户用的，不是给巨型仓库用的。超过就截断 ——
/// 界面上有自己的提示，比卡死强。
pub const MAX_RECURSIVE_FILES: usize = 5000;

/// 遍历过程中是否该跳过这个目录。
fn should_skip_dir(name: &str) -> bool {
    // 以 `.` 开头的一律跳过：`.git`、`.obsidian`、`.trash` …… 都是工具的
    // 私有目录。用户的笔记不会叫 `.xxx`。
    name.starts_with('.') || SKIP_DIR_NAMES.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// 递归收集 `dir` 下所有 Markdown 文件，返回**相对 `dir` 的路径**。
///
/// 返回相对路径而不是绝对路径：树形展示、搜索结果标题都只需要相对的
/// 那一段，而绝对路径前缀在这里是纯噪声（还很长）。
///
/// 目录按名字排序、文件排在目录之后 —— 和文件管理器的习惯一致。
pub fn list_markdown_files_recursive(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_recursive(dir, Path::new(""), 0, &mut out);
    out
}

fn collect_recursive(dir: &Path, rel: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_RECURSIVE_FILES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    // `read_dir` 顺序由文件系统给，不稳定 —— 先收集再排序，否则同样的
    // 目录两次打开顺序可能不同
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if out.len() >= MAX_RECURSIVE_FILES {
            return;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // `is_dir()` 会跟随符号链接；链接成环由 `depth` 兜住
        if p.is_dir() {
            if should_skip_dir(name) {
                continue;
            }
            collect_recursive(&p, &rel.join(name), depth + 1, out);
        } else if is_markdown_path(&p) {
            out.push(rel.join(name));
        }
    }
}

/// 重命名 / 移动一个文件。**另一个目标已存在时直接报错**，绝不覆盖 ——
/// 覆盖写丢的是别人的文档，这种错误不可恢复；同一文件仅改大小写不在此列。
///
/// Windows 上目标被杀软 / 别的编辑器占用时，`fs::rename` 会失败；
/// 错误原样上抛，由调用方展示成可读的提示。
pub fn rename_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        // Windows 上仅改大小写时，`to` 与 `from` 指向同一个现有文件；
        // 只有这种情况可以继续改名，另一个真实目标仍绝不能覆盖。
        let same_file = fs::canonicalize(from)
            .ok()
            .zip(fs::canonicalize(to).ok())
            .is_some_and(|(from, to)| from == to);
        if !same_file {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("目标已存在：{}", to.display()),
            ));
        }
    }
    fs::rename(from, to)
}

/// 删除一个文件。失败时（最常见的是 Windows 文件占用）错误原样上抛。
pub fn delete_file(path: &Path) -> std::io::Result<()> {
    fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── 编码检测：非 UTF-8 的几种语言 ─────────────────
    //
    // 这些测试的价值在于**它们以前全都会失败**：旧实现把任何
    // 非 UTF-8 的字节流一律当 GB18030 解，于是 Big5 / Shift_JIS
    // 都变成乱码，而且编码名还被记成 GB18030 —— 保存回去就写坏了。

    #[test]
    fn big5_traditional_chinese_is_detected() {
        // 「繁體中文測試」在 Big5 里的字节
        let text = "繁體中文測試這是一段夠長的文字用來讓檢測器有足夠樣本";
        let (bytes, _, _) = encoding_rs::BIG5.encode(text);
        let (got, enc) = decode(&bytes);
        assert_eq!(enc, Encoding::Big5, "应当识别成 Big5，实际 {}", enc.name());
        assert_eq!(got, text, "解码内容必须正确");
    }

    #[test]
    fn shift_jis_japanese_is_detected() {
        let text = "これは日本語のテストです。十分な長さの文章を用意します。";
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(text);
        let (got, enc) = decode(&bytes);
        assert_eq!(
            enc,
            Encoding::ShiftJis,
            "应当识别成 Shift_JIS，实际 {}",
            enc.name()
        );
        assert_eq!(got, text);
    }

    #[test]
    fn gbk_simplified_chinese_still_works() {
        // 回归：中文用户最常见的场景不能因为引入检测器而变差
        let text = "这是简体中文的一段测试文字，应该被识别成 GB18030 或其兼容编码。";
        let (bytes, _, _) = encoding_rs::GB18030.encode(text);
        let (got, enc) = decode(&bytes);
        assert_eq!(enc, Encoding::Gb18030, "应当识别成 GB18030");
        assert_eq!(got, text);
    }

    #[test]
    fn encoding_round_trips_through_write() {
        // 检测出来的编码要能原样写回去 —— 否则「另存为」会悄悄换编码
        for (text, want) in [
            ("繁體中文測試這是一段夠長的文字", Encoding::Big5),
            ("これは日本語のテストです。十分な長さ", Encoding::ShiftJis),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "antheia-enc-{}-{:?}",
                std::process::id(),
                want
            ));
            let _ = fs::create_dir_all(&dir);
            let p = dir.join("t.md");
            write_atomic_encoded(&p, text, want).expect("写入应当成功");
            let (back, read_enc, _) = read_text(&p).expect("读回应当成功");
            assert_eq!(read_enc, want, "编码必须原样保留");
            assert_eq!(back, text, "内容必须原样保留");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn plain_utf8_is_detected() {
        let (s, e) = decode("hello 世界".as_bytes());
        assert_eq!(s, "hello 世界");
        assert_eq!(e, Encoding::Utf8);
    }

    #[test]
    fn utf8_bom_is_stripped() {
        // BOM 必须剥掉：留在文本里会让第 0 个字节变成不可见字符，
        // 光标位置与用户预期差 1，而且保存时会把这个垃圾写回去。
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("# 标题".as_bytes());
        let (s, e) = decode(&bytes);
        assert_eq!(s, "# 标题");
        assert_eq!(e, Encoding::Utf8Bom);
        assert!(!s.starts_with('\u{feff}'));
    }

    #[test]
    fn utf16le_with_bom_is_detected() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "# 标题".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let (s, e) = decode(&bytes);
        assert_eq!(s, "# 标题");
        assert_eq!(e, Encoding::Utf16Le);
    }

    #[test]
    fn utf16be_with_bom_is_detected() {
        let mut bytes = vec![0xFE, 0xFF];
        for u in "# 标题".encode_utf16() {
            bytes.extend_from_slice(&u.to_be_bytes());
        }
        let (s, e) = decode(&bytes);
        assert_eq!(s, "# 标题");
        assert_eq!(e, Encoding::Utf16Be);
    }

    #[test]
    fn bomless_utf16le_of_ascii_is_sniffed_by_the_nul_pattern() {
        // 靠奇数位上的成片 0x00 判定。ASCII 为主的 UTF-16 一定长这样。
        let mut bytes = Vec::new();
        for u in "# A heading\nsome english text".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let (s, e) = decode(&bytes);
        assert_eq!(e, Encoding::Utf16Le, "got {:?} -> {:?}", e, s);
        assert_eq!(s, "# A heading\nsome english text");
    }

    #[test]
    fn bomless_utf16be_of_ascii_is_sniffed() {
        let mut bytes = Vec::new();
        for u in "hello".encode_utf16() {
            bytes.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode(&bytes).1, Encoding::Utf16Be);
    }

    #[test]
    fn bomless_cjk_utf16_is_known_to_be_unsupported() {
        // **记录一个已知的取舍**，不是期望正确行为。
        //
        // 以汉字为主的 UTF-16（无 BOM）我们认不出，会落到 GB18030 分支。
        // 曾经试过用「高位字节落在 U+4E00..U+9FFF 对应的 0x4E..0x9F」
        // 来判定，但那个区间把大部分小写 ASCII 字母也包住了，
        // 会把纯 UTF-8 文件误判成 UTF-16 —— 那是更常见的情况。
        // 宁可认不出，也不猜错：现实里 UTF-16 文件几乎都带 BOM。
        let mut bytes = Vec::new();
        for u in "中文内容测试".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let (_, e) = decode(&bytes);
        assert_eq!(e, Encoding::Gb18030, "已知限制：汉字为主的 UTF-16 认不出");
    }

    #[test]
    fn ascii_is_not_mistaken_for_utf16() {
        // 纯 ASCII 的高位字节全是 0，绝不能被判成 UTF-16
        let (s, e) = decode(b"plain ascii text");
        assert_eq!(e, Encoding::Utf8);
        assert_eq!(s, "plain ascii text");
    }

    #[test]
    fn invalid_utf8_falls_back_to_gb18030() {
        // GBK 的「中文」= 0xD6 0xD0 0xCE 0xC4，这不是合法 UTF-8
        let (s, e) = decode(&[0xD6, 0xD0, 0xCE, 0xC4]);
        assert_eq!(e, Encoding::Gb18030);
        assert_eq!(s, "中文");
    }

    #[test]
    fn empty_input_does_not_panic() {
        let (s, e) = decode(&[]);
        assert!(s.is_empty());
        assert_eq!(e, Encoding::Utf8);
    }

    #[test]
    fn lone_bom_does_not_panic() {
        for b in [&[0xEFu8, 0xBB, 0xBF][..], &[0xFF, 0xFE], &[0xFE, 0xFF]] {
            let (s, _) = decode(b);
            assert!(s.is_empty() || !s.contains('\u{0}'));
        }
    }

    #[test]
    fn odd_length_utf16_does_not_panic() {
        let _ = decode(&[0x41, 0x00, 0x42]);
    }

    #[test]
    fn list_markdown_files_on_a_temp_dir() {
        let dir = std::env::temp_dir().join("antheia-io-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("b.md"), "# b").unwrap();
        fs::write(dir.join("a.md"), "# a").unwrap();
        fs::write(dir.join("c.txt"), "nope").unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/d.md"), "# d").unwrap();

        let files = list_markdown_files(&dir);
        let names: Vec<_> = files.iter().filter_map(|p| p.file_name()).collect();
        assert_eq!(names.len(), 2, "got {:?}", names);
        // 按名字排序，文件树才有稳定顺序
        assert!(files[0].ends_with("a.md"));
        assert!(files[1].ends_with("b.md"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_on_a_missing_dir_is_empty_not_a_panic() {
        assert!(list_markdown_files(Path::new("/definitely/not/here")).is_empty());
    }

    #[test]
    fn write_atomic_roundtrips() {
        let dir = std::env::temp_dir().join("antheia-io-write-test");
        let _ = fs::remove_dir_all(&dir);
        let p = dir.join("note.md");
        write_atomic(&p, "# 标题\n\n内容").unwrap();
        assert_eq!(read_text(&p).unwrap().0, "# 标题\n\n内容");
        // 覆盖写也要成功（Windows 上 rename 到已存在文件会失败）
        write_atomic(&p, "改了").unwrap();
        assert_eq!(read_text(&p).unwrap().0, "改了");
        // 不该留下临时文件
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("antheia-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "临时文件没清掉");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_encoding_roundtrips_with_bom_and_unicode() {
        let dir = std::env::temp_dir().join(format!("antheia-encoding-{}", std::process::id()));
        let path = dir.join("note.md");
        for enc in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
            Encoding::Gb18030,
        ] {
            // 混合行尾（第一行 LF、第二行 CRLF）也按 CRLF 文件处理，
            // 读回归一化为 LF，行尾另报。
            write_atomic_encoded(&path, "# 中文\n正文 😀\r\n", enc).unwrap();
            let (text, got_enc, eol) = read_text(&path).unwrap();
            assert_eq!(got_enc, enc);
            assert_eq!(eol, Eol::Crlf);
            assert_eq!(text, "# 中文\n正文 😀\n");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn case_only_rename_is_not_mistaken_for_an_existing_target() {
        let dir = std::env::temp_dir().join(format!(
            "antheia-case-rename-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let from = dir.join("Note.md");
        let to = dir.join("NOTE.md");
        fs::write(&from, "content").unwrap();

        rename_file(&from, &to).unwrap();

        assert_eq!(fs::read_to_string(&to).unwrap(), "content");
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from("NOTE.md")]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn failed_rename_preserves_original_file_and_cleans_temporary_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("antheia-locked-save-{}", std::process::id()));
        let path = dir.join("note.md");
        write_atomic(&path, "original").unwrap();
        // 禁止共享删除，稳定模拟 rename 遭其他程序占用的情况。
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(write_atomic(&path, "replacement").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        drop(locked);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod recursive_listing_tests {
    use super::*;

    /// 在临时目录里搭一棵小树，跑完自动清掉。
    struct Tree(std::path::PathBuf);

    impl Tree {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "antheia-tree-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Tree(dir)
        }

        fn file(&self, rel: &str) {
            let p = self.0.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&p, "# x\n").unwrap();
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// 递归要能看到子目录里的文档 —— 这正是 S6 要修的东西。
    #[test]
    fn nested_markdown_is_found() {
        let t = Tree::new("nested");
        t.file("a.md");
        t.file("sub/b.md");
        t.file("sub/deep/c.md");
        let got = list_markdown_files_recursive(&t.0);
        let mut got: Vec<String> = got
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        got.sort();
        assert_eq!(got, vec!["a.md", "sub/b.md", "sub/deep/c.md"]);
    }

    /// 返回的是**相对路径**：绝对路径前缀对树形展示是纯噪声。
    #[test]
    fn paths_are_relative_to_the_root() {
        let t = Tree::new("rel");
        t.file("sub/b.md");
        let got = list_markdown_files_recursive(&t.0);
        assert_eq!(got.len(), 1);
        assert!(!got[0].is_absolute(), "应是相对路径：{:?}", got[0]);
        assert_eq!(got[0], std::path::Path::new("sub").join("b.md"));
    }

    /// `.git` / `node_modules` 这类目录一律不进。
    ///
    /// 这一条是性能与噪声的双重护栏：一个前端项目的 `node_modules`
    /// 有几万个文件，进去就卡死，搜出来还全是许可证。
    #[test]
    fn noise_directories_are_skipped() {
        let t = Tree::new("skip");
        t.file("keep.md");
        for noisy in ["node_modules", "target", ".git", ".obsidian"] {
            t.file(&format!("{noisy}/README.md"));
        }
        let got = list_markdown_files_recursive(&t.0);
        assert_eq!(got, vec![std::path::PathBuf::from("keep.md")]);
    }

    /// 非 Markdown 文件不收。
    #[test]
    fn non_markdown_files_are_ignored() {
        let t = Tree::new("ext");
        t.file("a.md");
        t.file("b.txt");
        t.file("c.png");
        let got = list_markdown_files_recursive(&t.0);
        assert_eq!(got, vec![std::path::PathBuf::from("a.md")]);
    }

    /// 扩展名大小写不敏感 —— `.MD` 也是 Markdown。
    #[test]
    fn extension_case_does_not_matter() {
        let t = Tree::new("case");
        t.file("UPPER.MD");
        t.file("mixed.Markdown");
        assert_eq!(list_markdown_files_recursive(&t.0).len(), 2);
    }

    /// CRLF：读入归一化成 LF，保存按检测到的行尾还原 —— 字节级往返。
    /// 这是 P3「CRLF 被当控制字形排进去」的根治：`\r` 根本不进内存。
    #[test]
    fn eol_detect_normalize_apply_round_trip() {
        let original = "第一行\r\n第二行\r\n";
        assert_eq!(Eol::detect(original), Eol::Crlf);
        let normalized = Eol::normalize(original);
        assert_eq!(normalized, "第一行\n第二行\n");
        assert_eq!(Eol::Crlf.apply(&normalized), original);

        // LF 文件零变化
        let lf = "a\nb\n";
        assert_eq!(Eol::detect(lf), Eol::Lf);
        assert_eq!(Eol::normalize(lf), lf);
        assert_eq!(Eol::Lf.apply(lf), lf);

        // 孤立 \r（剪贴板 / 老 Mac 残留）也归一化，不留行中 \r
        assert_eq!(Eol::normalize("a\rb\nc\r\n"), "a\nb\nc\n");

        // 编码×行尾的组合往返：UTF-16LE 的 CRLF 文件也要原样写回
        let mut bytes = vec![0xFF, 0xFE];
        for u in "# 标题\r\n\r\n正文\r\n".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let (text, enc) = decode(&bytes);
        assert_eq!(enc, Encoding::Utf16Le);
        let eol = Eol::detect(&text);
        assert_eq!(eol, Eol::Crlf);
        let normalized = Eol::normalize(&text);
        let restored = Eol::Crlf.apply(&normalized);
        let mut rewritten = vec![0xFF, 0xFE];
        for u in restored.encode_utf16() {
            rewritten.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(rewritten, bytes);
    }

    /// read_text 的归一化对真实文件生效：文本不含 \r，行尾单独报告。
    #[test]
    fn read_text_normalizes_crlf_and_reports_eol() {
        let dir = std::env::temp_dir().join("antheia-io-eol-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crlf.md");
        std::fs::write(&path, "# 标题\r\n正文\r\n").unwrap();
        let (text, enc, eol) = read_text(&path).unwrap();
        assert_eq!(enc, Encoding::Utf8);
        assert_eq!(eol, Eol::Crlf);
        assert!(!text.contains('\r'));
        assert_eq!(text, "# 标题\n正文\n");
        std::fs::remove_file(&path).ok();
    }
}
