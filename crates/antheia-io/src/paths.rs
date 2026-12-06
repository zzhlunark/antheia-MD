//! 路径的写法。Windows 上 `canonicalize` 返回 `\\?\E:\desktop` 这类带前缀的长路径，
//! 给人看、存进最近文件和作比较时都去掉前缀，写回普通的 `E:\desktop`。

use std::path::{Path, PathBuf};

/// 规范化路径（解开 `..` 和符号链接），不带 `\\?\` 前缀；失败时原样返回。
pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).map_or_else(|_| path.to_path_buf(), |p| plain(&p))
}

/// 去掉 `\\?\` 前缀：`\\?\C:\a` 写成 `C:\a`，`\\?\UNC\srv\share` 写成 `\\srv\share`。
/// 去掉后会变成另一条路径的（太长、带保留名、以点或空格结尾）保留原样。
pub fn plain(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else { return path.to_path_buf() };
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        let drive = rest.as_bytes();
        if drive.len() < 2 || !drive[0].is_ascii_alphabetic() || drive[1] != b':' {
            return path.to_path_buf();
        }
        rest.to_owned()
    } else {
        return path.to_path_buf();
    };
    let safe = stripped.len() < 260
        && stripped.split(['\\', '/']).skip(1).all(|part| {
            let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
            !reserved && !part.ends_with(['.', ' '])
        });
    if safe { PathBuf::from(stripped) } else { path.to_path_buf() }
}

/// 给人看的路径。
pub fn display(path: &Path) -> String {
    plain(path).display().to_string()
}
