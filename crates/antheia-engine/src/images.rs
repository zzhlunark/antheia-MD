//! 图片地址解析：相对路径相对文档目录；远程图片由媒体层另行处理。

use std::path::{Path, PathBuf};

/// 文档 `doc` 中图片地址 `url` 对应的键：本地文件路径，或远程地址原样；无法解析时返回 `None`。
pub fn image_path(doc: Option<&Path>, url: &str) -> Option<PathBuf> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        // 远程图片以地址本身为键，媒体层按前缀识别并下载。
        return Some(PathBuf::from(url));
    }
    let url = match url.strip_prefix("file://") {
        Some(rest) => &rest[rest.find('/')?..],
        None if url.is_empty() || url.contains("://") || url.starts_with("mailto:") => return None,
        None => url,
    };
    let path = url.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() {
        return None;
    }
    let path = percent_decode(path);
    let path = Path::new(&path);
    Some(if path.is_absolute() { path.to_path_buf() } else { doc?.parent()?.join(path) })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
