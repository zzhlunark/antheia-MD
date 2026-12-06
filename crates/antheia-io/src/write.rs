//! 原子写盘：临时文件 + 重命名，写失败保留原文件；按记住的编码还原字节。

use super::*;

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

pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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
