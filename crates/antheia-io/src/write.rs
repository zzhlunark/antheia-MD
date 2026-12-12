//! 原子写盘：临时文件 + 重命名，写失败保留原文件；按记住的编码还原字节。

use super::*;

/// 原子写：先写临时文件再改名。
///
/// 直接覆盖原文件的话，中途崩溃/断电会留下半截文件 —— 对一个编辑器
/// 来说这是不可接受的（用户一天的稿子没了）。
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    write_atomic_encoded(path, text, Encoding::Utf8)
}

/// 保存沿用打开时的编码；不能把 UTF-16/GB18030 文件静默改成 UTF-8。
pub fn write_atomic_encoded(path: &Path, text: &str, encoding: Encoding) -> std::io::Result<()> {
    let bytes = encode_text(text, encoding)?;
    write_bytes_atomic(path, &bytes)
}

/// 只有磁盘文本仍与 `expected` 一致时才原子替换。
///
/// 外部编辑器不参与协作锁，因此比较放在临时文件写完后、替换前，尽量缩短检查与写入的间隔。
pub fn write_atomic_encoded_if_unchanged(
    path: &Path,
    text: &str,
    encoding: Encoding,
    expected_text: &str,
    expected_eol: Eol,
) -> Result<(), AtomicWriteError> {
    let bytes = encode_text(text, encoding).map_err(AtomicWriteError::Io)?;
    write_bytes_atomic_checked(path, &bytes, expected_text, encoding, expected_eol, || {})
}

#[derive(Debug)]
pub enum AtomicWriteError {
    Io(std::io::Error),
    Conflict { actual: Option<DiskVersion> },
}

/// 当前磁盘内容与打开时版本不同。
#[derive(Debug, PartialEq, Eq)]
pub struct DiskVersion {
    pub text: String,
    pub encoding: Encoding,
    pub eol: Eol,
}

impl std::fmt::Display for AtomicWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Conflict { actual: Some(_) } => f.write_str("磁盘内容已变化"),
            Self::Conflict { actual: None } => f.write_str("文件已从磁盘删除"),
        }
    }
}

impl std::error::Error for AtomicWriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Conflict { .. } => None,
        }
    }
}

fn encode_text(text: &str, encoding: Encoding) -> std::io::Result<Vec<u8>> {
    let bytes = match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Unknown => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Cannot save text with an unknown source encoding",
            ));
        }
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
        Encoding::Big5 | Encoding::ShiftJis | Encoding::EucKr => {
            let selected = encoding;
            let encoding = match selected {
                Encoding::Big5 => encoding_rs::BIG5,
                Encoding::ShiftJis => encoding_rs::SHIFT_JIS,
                _ => encoding_rs::EUC_KR,
            };
            let (bytes, _, errors) = encoding.encode(text);
            if errors {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Text cannot be represented in {}", selected.name()),
                ));
            }
            bytes.into_owned()
        }
    };
    Ok(bytes)
}

/// 原子替换任意字节，替换前同步文件内容。
pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_bytes_atomic_with_sync(path, bytes, true)
}

/// 原子替换缓存状态，沿用操作系统缓冲写入，避免界面线程等待持久化。
pub fn write_bytes_atomic_buffered(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_bytes_atomic_with_sync(path, bytes, false)
}

fn write_bytes_atomic_with_sync(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    match write_bytes_atomic_inner(path, bytes, None, sync, || {}) {
        Ok(()) => Ok(()),
        Err(AtomicWriteError::Io(error)) => Err(error),
        Err(AtomicWriteError::Conflict { .. }) => unreachable!(),
    }
}

pub(super) fn write_bytes_atomic_checked(
    path: &Path,
    bytes: &[u8],
    expected_text: &str,
    expected_encoding: Encoding,
    expected_eol: Eol,
    after_sync: impl FnOnce(),
) -> Result<(), AtomicWriteError> {
    write_bytes_atomic_inner(
        path,
        bytes,
        Some((expected_text, expected_encoding, expected_eol)),
        true,
        after_sync,
    )
}

fn write_bytes_atomic_inner(
    path: &Path,
    bytes: &[u8],
    expected: Option<(&str, Encoding, Eol)>,
    sync: bool,
    after_sync: impl FnOnce(),
) -> Result<(), AtomicWriteError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(AtomicWriteError::Io)?;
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
    let result = (|| -> Result<(), AtomicWriteError> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(AtomicWriteError::Io)?;
        f.write_all(bytes).map_err(AtomicWriteError::Io)?;
        if let Ok(metadata) = fs::metadata(path) {
            f.set_permissions(metadata.permissions())
                .map_err(AtomicWriteError::Io)?;
        }
        if sync {
            f.sync_all().map_err(AtomicWriteError::Io)?;
        }
        drop(f);
        after_sync();
        if let Some((expected_text, expected_encoding, expected_eol)) = expected {
            match read_text(path) {
                Ok((text, encoding, eol))
                    if text == expected_text
                        && encoding == expected_encoding
                        && eol == expected_eol => {}
                Ok((text, encoding, eol)) => {
                    return Err(AtomicWriteError::Conflict {
                        actual: Some(DiskVersion {
                            text,
                            encoding,
                            eol,
                        }),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(AtomicWriteError::Conflict { actual: None });
                }
                Err(error) => return Err(AtomicWriteError::Io(error)),
            }
        }
        // rename 失败时原文件必须保留；删掉原文件再试会造成不可恢复的数据丢失。
        fs::rename(&tmp, path).map_err(AtomicWriteError::Io)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
