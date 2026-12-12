//! 文件读写：编码侦测、原子写、目录列举。
//!
//! 文档文件的编码、原子写入和监视在此实现；纯内存 crate 的 IO 边界由
//! `scripts/check-boundaries.sh` 检查。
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
mod dir_watch;
pub use dir_watch::DirWatcher;

mod decode;
mod files;
mod write;
mod paths;
pub use paths::{canonical, display as display_path, plain as plain_path};
pub mod index;
mod trash;
pub mod history;
pub use trash::trash;
pub use decode::*;
pub use files::*;
pub use write::*;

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

    /// 用这个编码把字节解开。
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

/// 行尾约定：内存里永远只有 `\n`，`\r` 只在读写盘的边界上出现。
///
/// Windows 的文本文件主流是 CRLF，而 `\r` 混进排版层会被当控制字形排进去
/// 。与「沿用文件原有编码」是同一个思路：读入时归一化，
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

#[cfg(test)]
mod tests;
